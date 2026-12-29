//! Installation-bound cache cleanup. No uninstall or global specialty grant
//! participates. Only opaque IDs from a single native snapshot cross back in.
use super::{BackupReceipt, FilesystemDeleteError};
use crate::{
    apps::{self, InstalledApp},
    backup,
    executor::{self, cleanup_request},
    fsutil, ignore, inventory, policy,
    protection::{
        self,
        tree::{Budget, Tree},
        LiveOwnership, RemovalOwner,
    },
    scan_task,
    scanner::CleanupItem,
    toolcache::{self, RuleMode},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU8, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

mod profile;
mod run;
use profile::{Context, Proof};
use run::{execute, Report, Task};
#[cfg(test)]
mod tests;

const STALE: &str = "cache:stale";
const READ: &str = "cache:unknown";
const BUSY: &str = "cache:busy";
const TTL: Duration = Duration::from_secs(300);

pub(crate) struct OwnedCache {
    app: InstalledApp,
    item: CleanupItem,
}
impl OwnedCache {
    pub(crate) fn parts(&self) -> (&InstalledApp, &CleanupItem) {
        (&self.app, &self.item)
    }
}

#[derive(Debug, Clone, Serialize)]
struct Row {
    id: String,
    path: PathBuf,
    kind: &'static str,
    bytes: String,
    reason: Option<&'static str>,
}

struct Plan {
    scope: String,
    created: Instant,
    app: InstalledApp,
    context: Context,
    proof: Proof,
    rows: Vec<Row>,
    trees: protection::Trees,
}

struct Decision {
    token: String,
    ids: Vec<String>,
    backup: bool,
    rows: Vec<Row>,
    plan: Plan,
}

impl Decision {
    fn matches(&self, token: &str, ids: &[String], backup: bool) -> bool {
        self.token == token
            && self.ids == ids
            && self.backup == backup
            && self.plan.created.elapsed() < TTL
    }
}

impl Plan {
    fn decide(mut self, ids: Vec<String>, backup: bool) -> Result<Decision, String> {
        if ids.is_empty() || ids.len() > self.rows.len() || self.created.elapsed() >= TTL {
            return Err(STALE.into());
        }
        let mut rows = vec![];
        let mut unique = HashSet::new();
        for id in &ids {
            if !unique.insert(id) {
                return Err(STALE.into());
            }
            let row = self
                .rows
                .iter()
                .find(|r| &r.id == id && r.reason.is_none())
                .ok_or(STALE)?;
            rows.push(row.clone());
        }
        self.trees
            .retain(|name, _| rows.iter().any(|r| r.path == Path::new(name)));
        Ok(Decision {
            token: inventory::token()?,
            ids,
            backup,
            rows,
            plan: self,
        })
    }
}

fn approved(
    app: &InstalledApp,
    path: &Path,
    rules: &ignore::IgnoreList,
) -> Result<CleanupItem, &'static str> {
    let item = toolcache::app_cache_item(path, RuleMode::Delete).ok_or("unknown")?;
    let owned = OwnedCache {
        app: app.clone(),
        item,
    };
    if !policy::gate_owned_cache(&owned, rules).is_allow() {
        return Err("protected");
    }
    Ok(owned.item)
}

fn collect(app: &InstalledApp, ctx: &Context) -> Result<Plan, String> {
    let created = Instant::now();
    let (proof, owners) = Proof::read(app, ctx)?;
    let mut rows = vec![];
    let mut trees = protection::Trees::new();
    let mut budget = Budget::new();
    let mut memory = 0usize;
    let deadline = created + Duration::from_secs(12);
    for (kind, path) in proof.candidates() {
        let path = PathBuf::from(fsutil::path_utf8(&path).ok_or(READ)?);
        if scan_task::cancelled() {
            return Err(STALE.into());
        }
        if matches!(fsutil::local_scan_exists(&path), Ok(false)) {
            continue;
        }
        let name = path.to_str().ok_or(READ)?;
        let mut bytes = 0u128;
        let check = (|| {
            if proof.shared(kind) {
                return Err("shared");
            }
            if ignore::should_skip_leftover_path(&proof.rules, name) {
                return Err("protected");
            }
            owners.verify(name).map_err(|_| "shared")?;
            crate::safe_copy::private_directory(&path, &ctx.sid).map_err(|_| "unknown")?;
            approved(app, &path, &proof.rules)?;
            budget.next_root(deadline);
            let tree = Tree::exclusive_cache(&path, &mut budget);
            if let Some(block) = tree.blocked() {
                return Err(if block == protection::tree::SHARED {
                    "shared"
                } else if block == protection::tree::PROTECTED {
                    "personal"
                } else {
                    "unknown"
                });
            }
            let mut objects = HashSet::new();
            for (file, mark) in &tree.members {
                memory = memory.saturating_add(file.as_os_str().len());
                if memory > 16 * 1024 * 1024 || Instant::now() >= deadline {
                    return Err("limit");
                }
                let relative = file.strip_prefix(&path).map_err(|_| "unknown")?;
                if !profile::cache_member(kind, relative, mark.logical_file().is_some()) {
                    return Err("personal");
                }
                if let Some((id, len)) = mark.logical_file() {
                    if !objects.insert(id) {
                        return Err("shared");
                    }
                    bytes += u128::from(len)
                }
            }
            trees.insert(name.into(), tree);
            Ok(())
        })();
        rows.push(Row {
            id: inventory::token()?,
            path,
            kind,
            bytes: bytes.to_string(),
            reason: check.err(),
        });
    }
    Ok(Plan {
        scope: inventory::token()?,
        created,
        context: ctx.clone(),
        app: app.clone(),
        proof,
        rows,
        trees,
    })
}

#[derive(Default)]
struct Slots {
    scan: u32,
    plan: Option<Plan>,
    decision: Option<Decision>,
    running: Option<(String, Arc<Task>)>,
}
static SLOTS: std::sync::LazyLock<Mutex<Slots>> = std::sync::LazyLock::new(Default::default);
fn slots() -> Result<std::sync::MutexGuard<'static, Slots>, String> {
    SLOTS.lock().map_err(|_| BUSY.into())
}

#[derive(Serialize)]
pub(crate) struct Preview {
    backup_requires_admin: bool,
    scope: String,
    rows: Vec<Row>,
    profile: PathBuf,
}
#[tauri::command]
pub(crate) async fn scan_app_caches(app: InstalledApp, scan_id: u32) -> Result<Preview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        scan_task::run_scoped(scan_id, "app-cache", || {
            {
                let mut s = slots()?;
                if s.running.is_some() || s.scan > scan_id {
                    return Err(BUSY.into());
                }
                s.scan = scan_id;
                s.plan = None;
                s.decision = None;
            }
            let current = apps::trusted_app(&app)
                .filter(|a| protection::same_registration(a, &app))
                .ok_or(STALE)?;
            let plan = collect(&current, &Context::current()?)?;
            let preview = Preview {
                backup_requires_admin: !plan.context.elevated,
                scope: plan.scope.clone(),
                rows: plan.rows.clone(),
                profile: plan.proof.profile.clone(),
            };
            let mut stored = false;
            scan_task::publish(|| {
                if let Ok(mut s) = slots() {
                    if s.scan == scan_id && s.running.is_none() {
                        s.plan = Some(plan);
                        stored = true;
                    }
                }
            });
            if !stored {
                return Err(STALE.into());
            }
            Ok(preview)
        })?
    })
    .await
    .map_err(|_| READ.to_string())?
}

#[tauri::command]
pub(crate) fn prepare_app_cache(
    scope: String,
    selected: Vec<String>,
    backup: bool,
) -> Result<String, String> {
    let mut s = slots()?;
    if s.plan.as_ref().is_none_or(|p| p.scope != scope) {
        return Err(STALE.into());
    }
    let decision = s.plan.take().ok_or(STALE)?.decide(selected, backup)?;
    let token = decision.token.clone();
    s.decision = Some(decision);
    Ok(token)
}
#[tauri::command]
pub(crate) fn close_app_cache(scope: String) {
    if let Ok(mut s) = slots() {
        if s.plan.as_ref().is_some_and(|p| p.scope == scope) {
            s.plan = None
        }
        if s.decision.as_ref().is_some_and(|d| d.plan.scope == scope) {
            s.decision = None
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    token: String,
    selected: Vec<String>,
    backup: bool,
}

struct Running;
impl Drop for Running {
    fn drop(&mut self) {
        if let Ok(mut s) = slots() {
            s.running = None;
        }
    }
}

impl Slots {
    fn claim(&mut self, request: &Request, task: &Arc<Task>) -> Result<Decision, String> {
        if self.running.is_some() {
            return Err(BUSY.into());
        }
        let d = self
            .decision
            .take()
            .filter(|d| d.matches(&request.token, &request.selected, request.backup))
            .ok_or(STALE)?;
        self.running = Some((d.token.clone(), task.clone()));
        Ok(d)
    }
}

#[tauri::command]
pub(crate) async fn clean_app_cache(request: Request) -> Result<Report, String> {
    let task = Arc::new(Task::default());
    let decision = slots()?.claim(&request, &task)?;
    let running = Running;
    tauri::async_runtime::spawn_blocking(move || {
        let _running = running;
        execute(decision, &task, Context::current)
    })
    .await
    .map_err(|_| READ.to_string())?
}
#[tauri::command]
pub(crate) fn stop_app_cache(token: String) -> bool {
    slots().is_ok_and(|s| {
        s.running
            .as_ref()
            .is_some_and(|(id, task)| *id == token && task.stop())
    })
}
