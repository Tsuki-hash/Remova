//! Server-side cleanup authorization from the latest scans.

use crate::protection::{
    tree::{Budget, Tree},
    Observation,
};
use crate::scanner::{CleanupItem, ItemKind};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AllowScope {
    Installer,
    ToolCache,
    Monitor,
}

#[derive(Clone)]
struct ScopedItem {
    item: CleanupItem,
    file_id: Option<(u32, u64)>,
    observed: Option<Observation>,
    registry: Option<registration::Mark>,
}

type ScopedItems = HashMap<String, ScopedItem>;
type ScopedMaps = Mutex<HashMap<AllowScope, (u64, ScopedItems)>>;
static MAPS: OnceLock<ScopedMaps> = OnceLock::new();
static SCOPED_GENERATION: AtomicU64 = AtomicU64::new(0);

fn maps() -> &'static ScopedMaps {
    MAPS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Per-app cleanup authorization from the latest analysis, bounded so a long
/// session cannot retain every app's paths forever.
type FileId = (u32, u64);
#[derive(Clone)]
struct Object {
    id: FileId,
    observed: Observation,
}
#[derive(Clone)]
struct Registration {
    app: crate::apps::InstalledApp,
    stamp: Option<u64>,
}
mod registration;
type Registry = HashMap<String, registration::Mark>;
struct Analysis {
    registry: Registry,
    revision: u64,
    items: HashMap<String, Option<Object>>,
    registration: Option<Registration>,
}
type AppPaths = HashMap<String, Analysis>;
type AppMaps = Mutex<AppPaths>;
static APP_MAPS: OnceLock<AppMaps> = OnceLock::new();
static APP_GENERATION: AtomicU64 = AtomicU64::new(0);
const MAX_ANALYZED_APPS: usize = 64;
pub(crate) const ORPHAN_SCAN_KEY: &str = "orphan-scan";
pub(crate) const APP_OBJECT_CHANGED: &str = "cleanup object no longer matches the scan; scan again";

/// Selected objects from a single server-side analysis. Hold it through the
/// operation so another scan cannot replace the identities mid-cleanup.
pub(crate) struct AppFileSnapshot(HashMap<String, Object>, Option<Registration>, Registry);

impl AppFileSnapshot {
    pub(crate) fn retained_stamp(&self, item: &CleanupItem) -> Option<&str> {
        self.0
            .get(&authorized_item_key(item)?)?
            .observed
            .retained_stamp()
    }

    pub(crate) fn verify_registration(&self) -> Result<(), String> {
        if let Some(original) = &self.1 {
            if original.stamp.is_none()
                || crate::apps::registration_stamp(&original.app) != original.stamp
            {
                return Err(APP_OBJECT_CHANGED.into());
            }
        }
        Ok(())
    }

    pub(crate) fn verify_registry_target(&self, path: &str) -> Result<bool, String> {
        if self
            .1
            .as_ref()
            .is_some_and(|r| r.app.registry_key.eq_ignore_ascii_case(path))
        {
            self.verify_registration()?;
            return Ok(true);
        }
        self.2.get(path).ok_or(APP_OBJECT_CHANGED)?.verify(path)
    }

    pub(crate) fn check_registry(&self, items: &[CleanupItem]) -> Result<(), String> {
        for it in items.iter().filter(|it| it.kind == ItemKind::Registry) {
            if !self.verify_registry_target(&it.path)? {
                return Err("registry entry missing".into());
            }
        }
        Ok(())
    }

    pub(crate) fn expected(&self, item: &CleanupItem) -> Option<FileId> {
        authorized_item_key(item).and_then(|key| self.0.get(&key).map(|item| item.id))
    }

    pub(crate) fn check_tree(&self, item: &CleanupItem, tree: &Tree) -> Result<(), &'static str> {
        let key = authorized_item_key(item).ok_or(APP_OBJECT_CHANGED)?;
        self.0
            .get(&key)
            .ok_or(APP_OBJECT_CHANGED)?
            .observed
            .check(tree)
    }

    pub(crate) fn matches(&self, item: &CleanupItem) -> bool {
        !matches!(item.kind, ItemKind::File | ItemKind::Dir)
            || self
                .expected(item)
                .is_some_and(|id| file_identity(item).ok() == Some(id))
    }
}

fn app_maps() -> &'static AppMaps {
    APP_MAPS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn item_kind_tag(kind: &crate::scanner::ItemKind) -> &'static str {
    match kind {
        crate::scanner::ItemKind::File => "file",
        crate::scanner::ItemKind::Dir => "dir",
        crate::scanner::ItemKind::Registry => "registry",
        crate::scanner::ItemKind::Path => "path",
    }
}

pub(crate) fn authorized_item_key(item: &crate::scanner::CleanupItem) -> Option<String> {
    normalize(&item.path).map(|key| item_key(&key, item))
}

fn item_key(path: &str, item: &CleanupItem) -> String {
    // Security-relevant classification is part of the authorization
    // snapshot. A renderer may not clear shared/service/user-data flags
    // while keeping the same path and kind.
    format!(
        "{path}\0{}\0{}\0{}\0{}\0{}\0{:?}\0{:?}",
        crate::scanner::path_scope(item).unwrap_or_else(|| item_kind_tag(&item.kind)),
        item.shared,
        item.service_bound,
        item.user_data,
        item.user_library,
        item.risk,
        item.confidence
    )
}

/// Publish the cleanup items of one successful analysis as the only actions a
/// later uninstall cleanup may perform for that app. The scan identity, the
/// item kind and the service-bound flag all come from the backend, not from the
/// cleanup request.
#[cfg(test)]
pub fn remember_uninstall_items(app_key: &str, items: &[CleanupItem]) -> Option<u64> {
    observe(app_key, &mut items.to_vec(), false, None, None).unwrap()
}

#[cfg(test)]
pub(crate) fn remember_for_display(app_key: &str, items: &mut [CleanupItem]) -> Option<u64> {
    observe(app_key, items, true, None, None).unwrap()
}

#[cfg(test)]
pub(crate) fn remember_app(
    app: &crate::apps::InstalledApp,
    items: &mut [CleanupItem],
) -> Option<u64> {
    observe(
        &crate::apps::app_key(app),
        items,
        true,
        Some(registration(app)),
        None,
    )
    .unwrap()
}

fn registration(app: &crate::apps::InstalledApp) -> Registration {
    Registration {
        app: app.clone(),
        stamp: crate::apps::registration_stamp(app),
    }
}

/// A late rejection must never revoke a newer scan's grant.
pub(crate) fn retire_revision(key: &str, revision: u64) {
    if let Ok(mut maps) = app_maps().lock() {
        if maps.get(key).is_some_and(|scan| scan.revision == revision) {
            maps.remove(key);
        }
    }
}

pub(crate) fn retire_scan(key: &str) {
    crate::scan_task::publish(|| {
        if let Ok(mut maps) = app_maps().lock() {
            maps.remove(key);
        }
    });
}

/// Orphan, ordinary and post-uninstall results share one publication boundary.
/// An unavailable or revised policy retires the old scope without granting a new one.
pub(crate) fn remember_checked(
    key: &str,
    app: Option<&crate::apps::InstalledApp>,
    items: &mut [CleanupItem],
    rules: &crate::ignore::IgnoreList,
) -> Result<Option<u64>, String> {
    if crate::scan_task::cancelled() {
        return Err("scan:cancelled".into());
    }
    observe(key, items, true, app.map(registration), Some(rules))
}

fn observe(
    app_key: &str,
    items: &mut [CleanupItem],
    display: bool,
    registration: Option<Registration>,
    expected: Option<&crate::ignore::IgnoreList>,
) -> Result<Option<u64>, String> {
    let mut budget = Budget::new();
    let mut registry = Registry::new();
    let normalized = items
        .iter_mut()
        .take_while(|_| !crate::scan_task::cancelled())
        .filter_map(|item| {
            let identity = match item.kind {
                ItemKind::File | ItemKind::Dir => {
                    let object = file_identity(item).ok().map(|id| Object {
                        id,
                        observed: Observation::read(&item.path, &mut budget),
                    });
                    if display {
                        let reason = match &object {
                            None => Some(crate::protection::tree::UNKNOWN),
                            Some(value) => value.observed.refusal(),
                        };
                        if let Some(block) = reason {
                            item.user_data = true;
                            item.risk = crate::scanner::RiskLevel::High;
                            item.reason = block.into();
                        }
                    }
                    object
                }
                ItemKind::Registry => {
                    if !registration
                        .as_ref()
                        .is_some_and(|x| x.app.registry_key.eq_ignore_ascii_case(&item.path))
                    {
                        registry.insert(item.path.clone(), registration::Mark::capture(item));
                    }
                    None
                }
                ItemKind::Path => None,
            };
            Some((authorized_item_key(item)?, identity))
        })
        .collect();
    // Cancellation can arrive while observing a tree. Leave the prior
    // scope alone and avoid another lock and parse after cancellation.
    if crate::scan_task::cancelled() {
        return Ok(None);
    }
    let _rules = expected
        .map(crate::ignore::hold_scan_rules)
        .transpose()
        .inspect_err(|_| retire_scan(app_key))?;
    let mut revision = None;
    crate::scan_task::publish(|| {
        let generation = APP_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
        if let Ok(mut g) = app_maps().lock() {
            g.insert(
                app_key.to_string(),
                Analysis {
                    revision: generation,
                    items: normalized,
                    registry,
                    registration,
                },
            );
            revision = Some(generation);
            if g.len() > MAX_ANALYZED_APPS {
                let mut keys: Vec<(u64, String)> = g
                    .iter()
                    .map(|(k, scan)| (scan.revision, k.clone()))
                    .collect();
                keys.sort_unstable();
                for (_, k) in keys.into_iter().take(g.len() - MAX_ANALYZED_APPS) {
                    g.remove(&k);
                }
            }
        }
    });
    Ok(revision)
}

#[cfg(test)]
#[test]
fn publication_refuses_an_old_policy_for_an_app_or_receipt() {
    let _guard = test_lock();
    let tmp = crate::test_support::TempDir::new("policy-observed");
    let path = tmp.join("rules.json");
    crate::ignore::with_test_ignore_path(path.clone(), || {
        for key in ["app-with-rules", "review:4242"] {
            let original = crate::ignore::IgnoreList::default();
            crate::ignore::save(&original).unwrap();
            let ok = remember_checked(key, None, &mut [], &original)
                .unwrap()
                .unwrap();
            assert_eq!(app_revision(key), Some(ok));
            crate::ignore::add_name("Now hidden").unwrap();
            assert!(remember_checked(key, None, &mut [], &original).is_err());
            assert_eq!(app_revision(key), None);
            let current = crate::ignore::load_checked().unwrap();
            assert!(remember_checked(key, None, &mut [], &current)
                .unwrap()
                .is_some());
            std::fs::write(&path, b"{").unwrap();
            assert!(remember_checked(key, None, &mut [], &current).is_err());
            assert_eq!(app_revision(key), None);
            let result = crate::scanner::analyze_associations("Now hidden", "", "", "", "test");
            assert_eq!(result.degraded, ["inventory:rules"]);
            assert!(result.items.is_empty());
        }
    });
}

#[cfg(test)]
pub fn uninstall_scan_recorded(app_key: &str) -> bool {
    app_maps()
        .lock()
        .map(|g| g.contains_key(app_key))
        .unwrap_or(false)
}

#[cfg(test)]
pub fn was_recent_uninstall_item(app_key: &str, item: &crate::scanner::CleanupItem) -> bool {
    resolve_app_files(app_key, app_revision(app_key), std::slice::from_ref(item)).is_ok()
}

pub(crate) fn app_item_was_reported(app_key: &str, item: &CleanupItem) -> bool {
    authorized_item_key(item).is_some_and(|key| {
        app_maps().lock().is_ok_and(|maps| {
            maps.get(app_key)
                .is_some_and(|scan| scan.items.contains_key(&key))
        })
    })
}

#[cfg(test)]
pub(crate) fn app_path_was_reported(app_key: &str, path: &str) -> bool {
    normalize(path).is_some_and(|path| {
        let prefix = format!("{path}\0");
        app_maps().lock().is_ok_and(|maps| {
            maps.get(app_key)
                .is_some_and(|scan| scan.items.keys().any(|key| key.starts_with(&prefix)))
        })
    })
}

#[cfg(test)]
pub(crate) fn app_revision(app_key: &str) -> Option<u64> {
    app_maps()
        .lock()
        .ok()?
        .get(app_key)
        .map(|scan| scan.revision)
}

pub(crate) fn resolve_app_files(
    app_key: &str,
    revision: Option<u64>,
    items: &[CleanupItem],
) -> Result<AppFileSnapshot, String> {
    let maps = app_maps().lock().map_err(|_| "scan:state")?;
    let analysis = maps
        .get(app_key)
        .filter(|scan| Some(scan.revision) == revision)
        .ok_or("analysis must run before cleanup")?;
    let mut selected = HashMap::new();
    for item in items.iter().filter(|item| !item.path.trim().is_empty()) {
        let Some((key, identity)) = authorized_item_key(item).and_then(|key| {
            analysis
                .items
                .get(&key)
                .map(|identity| (key, identity.clone()))
        }) else {
            return Err(format!(
                "cleanup item not from the latest analysis: {}",
                item.path
            ));
        };
        if let Some(id) = identity {
            selected.insert(key, id);
        }
    }
    let registry = items
        .iter()
        .filter_map(|it| {
            analysis
                .registry
                .get(&it.path)
                .map(|m| (it.path.clone(), m.clone()))
        })
        .collect();
    Ok(AppFileSnapshot(
        selected,
        analysis.registration.clone(),
        registry,
    ))
}

/// Comparison key for an allow-list entry.
///
/// Delegates to `fsutil::path_key`, the single definition of path identity. This
/// module used to carry its own copy, which was byte-identical to
/// `orphans::normalize_orphan_key` and — unlike `safety::path_utf8_lower` — did
/// not strip Win32's per-segment trailing dots and spaces. The result was
/// fail-closed by luck: a scan reporting `C:\Foo\Bar.` authorized the key
/// `c:\foo\bar.`, so the delete request for `C:\Foo\Bar` was refused and the user
/// was shown an item they could not remove. The red-line checks disagreed about
/// what the path even was. One implementation makes the agreement deliberate.
///
/// `None` for a path that cannot be named (non-UTF-8, or nothing left after
/// trimming) — such a path must not become an allow-list key.
/// A save destination cannot share a tree with an outstanding cleanup scope.
/// Return only file-system names here. No scan capability crosses this boundary.
pub(crate) fn pending_paths() -> Result<Vec<std::path::PathBuf>, String> {
    let mut paths = Vec::new();
    for scan in app_maps().lock().map_err(|_| "copy:scope")?.values() {
        for key in scan.items.keys() {
            if let Some((path, rest)) = key.split_once('\0') {
                if matches!(rest.split('\0').next(), Some("file" | "dir")) {
                    paths.push(path.into());
                }
            }
        }
    }
    for (_, scope) in maps().lock().map_err(|_| "copy:scope")?.values() {
        for item in scope
            .values()
            .filter(|row| crate::protection::is_fs(&row.item))
        {
            paths.push((&item.item.path).into());
        }
    }
    Ok(paths)
}

fn normalize(path: &str) -> Option<String> {
    crate::fsutil::path_key(std::path::Path::new(path))
}

fn file_identity(item: &CleanupItem) -> std::io::Result<(u32, u64)> {
    #[cfg(windows)]
    {
        let pins = crate::fsutil::pin_local_scan_path(Path::new(&item.path))?;
        let object = pins
            .last()
            .ok_or_else(|| std::io::Error::other("empty path"))?;
        let metadata = crate::fsutil::pin_metadata(object)?;
        if !(metadata.is_file() && item.kind == ItemKind::File
            || metadata.is_dir() && item.kind == ItemKind::Dir)
        {
            return Err(std::io::Error::other("cleanup object type changed"));
        }
        object.file_identity()
    }
    #[cfg(not(windows))]
    {
        let _ = item;
        Err(std::io::Error::other(
            "cleanup object identity requires Windows",
        ))
    }
}

fn scope_items(items: &[CleanupItem]) -> ScopedItems {
    capture_scope(items, false)
}

fn capture_scope(items: &[CleanupItem], independent_roots: bool) -> ScopedItems {
    // Independent cleanup roots must not consume another root's member
    // allowance. Keep the scan bounded even on very slow volumes.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
    let mut budget = Budget::new();
    items
        .iter()
        .take_while(|_| !crate::scan_task::cancelled())
        .filter_map(|item| {
            normalize(&item.path)?;
            let file_id = match item.kind {
                ItemKind::File | ItemKind::Dir => Some(file_identity(item).ok()?),
                ItemKind::Registry => None,
                ItemKind::Path => return None, // These scanners never authorize a PATH edit.
            };
            let observed = file_id.map(|_| {
                if independent_roots {
                    budget.next_root(deadline);
                }
                Observation::read(&item.path, &mut budget)
            });
            Some((
                item_key(&item.path, item),
                ScopedItem {
                    item: item.clone(),
                    registry: if item.kind == ItemKind::Registry {
                        let mark = registration::Mark::capture(item);
                        if matches!(
                            mark,
                            registration::Mark::Missing | registration::Mark::Unverified
                        ) {
                            return None;
                        }
                        Some(mark)
                    } else {
                        None
                    },
                    observed,
                    file_id,
                },
            ))
        })
        .collect()
}

pub fn remember(scope: AllowScope, items: &mut Vec<CleanupItem>) -> Option<u64> {
    const BLOCK: &str = "scope_blocked";
    let scoped = scope != AllowScope::Monitor;
    if scoped {
        for item in &mut *items {
            item.evidence.retain(|e| e.code != BLOCK);
        }
    }
    let originals = capture_scope(items, scoped);
    items.retain_mut(|item| {
        let Some(original) = originals.get(&item_key(&item.path, item)) else {
            return false;
        };
        // This observation belongs only to this scan. It must never overwrite
        // the scanner's classification or serve as authorization for a write.
        if scoped {
            if let Some(reason) = original.observed.as_ref().and_then(Observation::refusal) {
                item.evidence.push(crate::scanner::Evidence {
                    code: BLOCK.into(),
                    label: reason.into(),
                    detail: String::new(),
                    weight: 0,
                });
            }
        }
        true
    });
    let mut generation = None;
    crate::scan_task::publish(|| {
        if let Ok(mut g) = maps().lock() {
            let revision = SCOPED_GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
            g.insert(scope, (revision, originals));
            generation = Some(revision);
        }
    });
    generation
}

/// Publish the monitor authorization only after the matching snapshot update.
pub(crate) fn commit_monitor_items(
    _permit: &crate::scan_task::CommitPermit,
    items: &[CleanupItem],
    update_snapshot: impl FnOnce() -> Result<(), String>,
) -> Result<u64, String> {
    let items = scope_items(items);
    update_snapshot()?;
    // The caller owns its session and commit permit through persistence. No
    // global authorization lock is held during serialization or disk I/O.
    let mut g = maps().lock().unwrap_or_else(|error| error.into_inner());
    let revision = SCOPED_GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
    g.insert(AllowScope::Monitor, (revision, items));
    Ok(revision)
}

pub(crate) fn scoped_item_was_reported(scope: AllowScope, item: &CleanupItem) -> bool {
    let key = item_key(&item.path, item);
    maps()
        .lock()
        .ok()
        .and_then(|g| g.get(&scope).map(|(_, items)| items.contains_key(&key)))
        .unwrap_or(false)
}

/// Use only native evidence from the active monitor run. Explanation does
/// not need a fresh write authorization or a new walk of the filesystem.
pub(crate) fn monitor_candidates<'a>(
    revision: Option<u64>,
    inputs: impl Iterator<Item = (&'a str, &'a str)>,
) -> Result<Vec<CleanupItem>, String> {
    let scopes = maps().lock().map_err(|_| "scan:state")?;
    let (_, rows) = scopes
        .get(&AllowScope::Monitor)
        .filter(|(generation, _)| Some(*generation) == revision)
        .ok_or("ai:target_changed")?;
    let mut index: HashMap<_, _> = rows
        .values()
        .map(|row| {
            (
                (item_kind_tag(&row.item.kind), row.item.path.as_str()),
                &row.item,
            )
        })
        .collect();
    inputs
        .map(|key| {
            index
                .remove(&key)
                .cloned()
                .ok_or_else(|| "ai:target_changed".to_string())
        })
        .collect()
}

pub(crate) fn resolve_scoped_items(
    scope: AllowScope,
    revision: Option<u64>,
    items: &[CleanupItem],
) -> Result<Vec<CleanupItem>, String> {
    resolve_scoped_snapshot(scope, revision, items).map(|(items, _)| items)
}

pub(crate) fn resolve_scoped_snapshot(
    scope: AllowScope,
    revision: Option<u64>,
    items: &[CleanupItem],
) -> Result<(Vec<CleanupItem>, AppFileSnapshot), String> {
    let entries = {
        let g = maps().lock().map_err(|_| "scan:state")?;
        let (_, originals) = g
            .get(&scope)
            .filter(|(current, _)| Some(*current) == revision)
            .ok_or("specialty cleanup scan expired; scan again")?;
        items
            .iter()
            .map(|item| {
                originals
                    .get(&item_key(&item.path, item))
                    .cloned()
                    .ok_or_else(|| format!("specialty cleanup item not authorized: {}", item.path))
            })
            .collect::<Result<Vec<_>, _>>()?
    };
    let mut snapshot = AppFileSnapshot(HashMap::new(), None, Registry::new());
    let selected = entries
        .into_iter()
        .map(|entry| -> Result<_, String> {
            if entry.file_id.is_some() && file_identity(&entry.item).ok() != entry.file_id {
                return Err(format!(
                    "specialty cleanup object changed: {}",
                    entry.item.path
                ));
            }
            if let Some(observed) = entry.observed.as_ref() {
                observed.check(&Tree::inspect(
                    Path::new(&entry.item.path),
                    &mut Budget::new(),
                ))?;
            }
            if let Some(mark) = entry.registry {
                if !mark.verify(&entry.item.path)? {
                    return Err("registry entry missing".into());
                }
                snapshot.2.insert(entry.item.path.clone(), mark);
            }
            if let (Some(id), Some(observed)) = (entry.file_id, entry.observed) {
                snapshot.0.insert(
                    authorized_item_key(&entry.item).ok_or(APP_OBJECT_CHANGED)?,
                    Object { id, observed },
                );
            }
            Ok(entry.item)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok((selected, snapshot))
}

pub(crate) fn scoped_file_id(
    scope: AllowScope,
    revision: Option<u64>,
    path: &Path,
) -> Result<(u32, u64), String> {
    let g = maps().lock().map_err(|_| "scan:state")?;
    let (_, items) = g
        .get(&scope)
        .filter(|(current, _)| Some(*current) == revision)
        .ok_or("specialty cleanup scan expired; scan again")?;
    items
        .values()
        .find(|entry| Path::new(&entry.item.path) == path)
        .and_then(|entry| entry.file_id)
        .ok_or_else(|| format!("specialty cleanup object changed: {}", path.display()))
}

#[cfg(test)]
pub(crate) struct TestSession {
    _lock: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
impl Drop for TestSession {
    fn drop(&mut self) {
        // Both tables feed pending_paths(). End the fixture's session while
        // still holding the lock, including on panic. Keep revision IDs monotonic.
        maps().lock().unwrap_or_else(|e| e.into_inner()).clear();
        app_maps().lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

#[cfg(test)]
pub(crate) fn test_lock() -> TestSession {
    static TEST_LOCK: Mutex<()> = Mutex::new(());
    TestSession {
        _lock: TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner()),
    }
}

#[cfg(test)]
pub(crate) use tests::cleanup_item as test_item;

#[cfg(test)]
pub(crate) fn remember_for_test(scope: AllowScope, items: &[CleanupItem]) {
    let originals = items
        .iter()
        .map(|item| {
            (
                item_key(&item.path, item),
                ScopedItem {
                    item: item.clone(),
                    file_id: None,
                    observed: None,
                    registry: None,
                },
            )
        })
        .collect();
    let revision = SCOPED_GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
    maps().lock().unwrap().insert(scope, (revision, originals));
}

#[cfg(test)]
pub(crate) fn was_recent(scope: AllowScope, path: &str) -> bool {
    maps()
        .lock()
        .unwrap()
        .get(&scope)
        .is_some_and(|(_, items)| items.values().any(|entry| entry.item.path == path))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    #[ignore = "read-only diagnostic for a locally selected tool cache"]
    fn inspect_reported_cache_without_cleaning() {
        let _guard = test_lock();
        let selected = std::env::var("REMOVA_INSPECT_CACHE").unwrap();
        let report = crate::toolcache::scan_tool_caches().unwrap();
        let item = report
            .items
            .iter()
            .find(|item| item.path.eq_ignore_ascii_case(&selected))
            .unwrap();
        let original =
            maps().lock().unwrap()[&AllowScope::ToolCache].1[&item_key(&item.path, item)].clone();
        let start = std::time::Instant::now();
        let fresh = Tree::inspect(Path::new(&item.path), &mut Budget::new());
        eprintln!("found={} previously_blocked={:?} selected_members={} selected_reasons={:?} elapsed={:?}",
            report.items.len(), original.observed.as_ref().unwrap().refusal(),
            fresh.members.len(), fresh.reasons, start.elapsed());
        let check = resolve_scoped_snapshot(
            AllowScope::ToolCache,
            report.scope_revision,
            std::slice::from_ref(item),
        );
        eprintln!("preflight={:?}", check.as_ref().err());
        let (items, snapshot) = check.expect("the selected test cache must be verifiable");
        let target = crate::apps::InstalledApp {
            name: "Tool cache".into(),
            version: String::new(),
            publisher: String::new(),
            install_location: String::new(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            source: "ToolCache".into(),
            registry_key: String::new(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        let preview = crate::executor::run_cleanup_dry_for_app_snapshot(
            &target,
            &items,
            crate::policy::CleanupSource::ToolCache,
            Some(&snapshot),
        );
        eprintln!(
            "preview planned={} skipped={} reason={:?}",
            preview.deleted_planned,
            preview.skipped,
            preview.item_details.first().map(|d| d.message.as_str())
        );
        assert_eq!((preview.deleted_planned, preview.skipped), (1, 0));
    }

    #[test]
    fn a_protected_cache_never_appears_as_a_safe_selection() {
        let _guard = test_lock();
        let dir = crate::test_support::TempDir::new("scoped-selection");
        let blocked = dir.subdir("Cache");
        let safe = dir.subdir("Separate");
        std::fs::write(blocked.join("private.key"), b"keep").unwrap();
        std::fs::write(safe.join("ordinary.bin"), b"cache").unwrap();
        let mut rows = vec![
            crate::scan_allow::test_item(blocked.to_str().unwrap()),
            crate::scan_allow::test_item(safe.to_str().unwrap()),
        ];
        let revision = remember(AllowScope::ToolCache, &mut rows);
        let blocked_in_scan =
            |item: &CleanupItem| item.evidence.iter().any(|e| e.code == "scope_blocked");
        assert!(blocked_in_scan(&rows[0]) && !blocked_in_scan(&rows[1]));
        assert!(!rows[0].user_data);
        let mut forged = rows[0].clone();
        forged.evidence.clear();
        assert!(resolve_scoped_items(AllowScope::ToolCache, revision, &[forged]).is_err());
        assert!(resolve_scoped_items(AllowScope::ToolCache, revision, &rows[..1]).is_err());
        assert!(resolve_scoped_items(AllowScope::ToolCache, revision, &rows[1..]).is_ok());
        assert_eq!(std::fs::read(blocked.join("private.key")).unwrap(), b"keep");
        std::fs::rename(blocked.join("private.key"), dir.join("saved.key")).unwrap();
        let next = remember(AllowScope::ToolCache, &mut rows);
        assert!(!blocked_in_scan(&rows[0]));
        assert!(resolve_scoped_items(AllowScope::ToolCache, next, &rows).is_ok());
        assert_eq!(std::fs::read(dir.join("saved.key")).unwrap(), b"keep");
    }

    #[test]
    fn failed_snapshot_consumption_cannot_publish_monitor_authorization() {
        let _g = test_lock();
        remember_for_test(
            AllowScope::Monitor,
            &[cleanup_item("previous-monitor-path")],
        );
        let result = crate::scan_task::commit(|permit| {
            commit_monitor_items(permit, &[cleanup_item("unpublished-monitor-path")], || {
                Err("fixture consume failed".into())
            })
        });
        assert_eq!(result, Err("fixture consume failed".into()));
        assert!(was_recent(AllowScope::Monitor, "previous-monitor-path"));
        assert!(!was_recent(AllowScope::Monitor, "unpublished-monitor-path"));
    }

    #[test]
    fn cancelled_specialty_scans_preserve_previous_authorization() {
        let _g = test_lock();
        for (scope, scan) in [
            (
                AllowScope::Installer,
                crate::installers::scan_installer_caches
                    as fn() -> Result<crate::scanner::ScopedScanResult, String>,
            ),
            (
                AllowScope::ToolCache,
                crate::toolcache::scan_tool_caches
                    as fn() -> Result<crate::scanner::ScopedScanResult, String>,
            ),
        ] {
            let path = "cancelled-scan-previous-path";
            remember_for_test(scope, &[cleanup_item(path)]);
            let id = crate::scan_task::begin().unwrap();
            assert_eq!(
                crate::scan_task::run(id, || {
                    crate::scan_task::cancel(id).unwrap();
                    let result = scan().expect("a cancelled scan still returns a result");
                    assert!(result.items.is_empty());
                    assert!(result.omitted == 0);
                }),
                Err("scan:cancelled".into())
            );
            assert!(was_recent(scope, path));
        }
    }

    pub(crate) fn cleanup_item(path: &str) -> crate::scanner::CleanupItem {
        crate::scanner::CleanupItem {
            path: path.into(),
            kind: crate::scanner::ItemKind::Dir,
            score: 90,
            confidence: crate::scanner::Confidence::Confirmed,
            risk: crate::scanner::RiskLevel::Low,
            reason: "fixture".into(),
            evidence: vec![],
            shared: false,
            service_bound: false,
            user_data: false,
            user_library: false,
            size_kb: None,
            size_capped: false,
            bucket: None,
        }
    }

    #[cfg(windows)]
    #[test]
    fn scoped_reporting_separates_identity_failures_from_limits() {
        let _guard = test_lock();
        let fixture = crate::test_support::TempDir::new("scoped-counts");
        let kept = fixture.subdir("ordinary");
        let wrong_kind = fixture.join("file");
        std::fs::write(&wrong_kind, b"untouched").unwrap();
        for scope in [AllowScope::ToolCache, AllowScope::Installer] {
            let valid = cleanup_item(kept.to_str().unwrap());
            let wrong = cleanup_item(wrong_kind.to_str().unwrap());
            let missing = cleanup_item(fixture.join("missing").to_str().unwrap());
            let mut gaps = crate::scanner::ScanGaps::default();
            gaps.omit(7);
            let report = gaps.finish(scope, vec![valid.clone(), wrong.clone(), missing.clone()]);
            assert_eq!(report.omitted, 7);
            assert_eq!(serde_json::to_value(&report).unwrap()["unverified"], 2);
            assert_eq!(report.items.len(), 1);
            assert_eq!(report.items[0].path, valid.path);
            assert!(resolve_scoped_items(scope, report.scope_revision, &[valid]).is_ok());
            for rejected in [wrong, missing] {
                assert!(resolve_scoped_items(scope, report.scope_revision, &[rejected]).is_err());
            }
            assert_eq!(std::fs::read(&wrong_kind).unwrap(), b"untouched");
        }
    }

    #[cfg(windows)]
    #[test]
    fn scoped_cleanup_requires_the_same_action_scope_revision_and_native_object() {
        let _guard = test_lock();
        let fixture = crate::test_support::TempDir::new("scope-identity");
        let original = fixture.subdir("fixture-cache");
        let mut item = cleanup_item(original.to_str().unwrap());
        item.user_library = true;
        let scope = AllowScope::Monitor;
        let revision = remember(scope, &mut vec![item.clone()]);
        assert!(revision.is_some());

        let check = |scope, revision, candidate: &CleanupItem| {
            resolve_scoped_items(scope, revision, std::slice::from_ref(candidate))
        };
        let mut edited = item.clone();
        edited.reason = "client reason".into();
        assert_eq!(
            check(scope, revision, &edited).unwrap()[0].reason,
            item.reason
        );
        assert!(check(AllowScope::ToolCache, revision, &item).is_err());
        assert!(check(scope, None, &item).is_err());
        edited.kind = ItemKind::Path;
        assert!(check(scope, revision, &edited).is_err());
        edited = item.clone();
        edited.user_library = false;
        assert!(check(scope, revision, &edited).is_err());
        edited = item.clone();
        edited.path.push('\\');
        assert!(check(scope, revision, &edited).is_err());

        let newer = remember(scope, &mut vec![item.clone()]);
        assert!(check(scope, revision, &item).is_err());
        let expected = scoped_file_id(scope, newer, &original).unwrap();
        std::fs::rename(&original, fixture.join("original")).unwrap();
        std::fs::create_dir(&original).unwrap();
        let marker = original.join("keep.txt");
        std::fs::write(&marker, b"keep").unwrap();
        assert!(check(scope, newer, &item).is_err());
        assert!(crate::fsutil::remove_scanned_tree(&original, expected).is_err());
        assert_eq!(std::fs::read(marker).unwrap(), b"keep");
    }

    #[test]
    fn uninstall_allow_list_is_per_app_and_normalized() {
        let _g = test_lock();
        let app = "HKLM64\0HKLM64\\SOFTWARE\\Demo\0Demo";
        remember_uninstall_items(app, &[cleanup_item(r"C:\Program Files\Demo")]);
        assert!(uninstall_scan_recorded(app));
        assert!(was_recent_uninstall_item(
            app,
            &cleanup_item(r"c:/program files/demo/")
        ));
        assert!(!was_recent_uninstall_item(
            app,
            &cleanup_item(r"C:\Program Files\Victim")
        ));
        assert!(!was_recent_uninstall_item(
            "HKCU\0HKCU\\SOFTWARE\\Demo\0Demo",
            &cleanup_item(r"C:\Program Files\Demo")
        ));
        assert!(!uninstall_scan_recorded("HKCU\0HKCU\\SOFTWARE\\Demo\0Demo"));
    }

    #[test]
    fn a_new_analysis_replaces_the_previous_app_allow_list() {
        let _g = test_lock();
        let app = "HKLM64\0HKLM64\\SOFTWARE\\Replace\0Replace";
        remember_uninstall_items(app, &[cleanup_item(r"C:\Old")]);
        remember_uninstall_items(app, &[cleanup_item(r"C:\New")]);
        assert!(!was_recent_uninstall_item(app, &cleanup_item(r"C:\Old")));
        assert!(was_recent_uninstall_item(app, &cleanup_item(r"C:\New")));
    }

    #[test]
    fn kind_and_service_bound_are_part_of_the_authorization() {
        let _g = test_lock();
        let app = "HKLM64\0HKLM64\\SOFTWARE\\Bound\0Bound";
        let mut item = cleanup_item(r"C:\Program Files\Bound");
        item.service_bound = true;
        remember_uninstall_items(app, &[item.clone()]);
        assert!(was_recent_uninstall_item(app, &item));
        let mut forged_kind = item.clone();
        forged_kind.kind = crate::scanner::ItemKind::Path;
        assert!(!was_recent_uninstall_item(app, &forged_kind));
        let mut forged_bound = item.clone();
        forged_bound.service_bound = false;
        assert!(!was_recent_uninstall_item(app, &forged_bound));
    }

    #[test]
    fn all_security_classification_flags_are_bound_to_the_scan() {
        let _g = test_lock();
        let app = "HKLM64\0HKLM64\\SOFTWARE\\Flags\0Flags";
        let mut item = cleanup_item(r"C:\Program Files\Flags");
        item.shared = true;
        item.user_data = true;
        item.user_library = true;
        remember_uninstall_items(app, &[item.clone()]);
        assert!(was_recent_uninstall_item(app, &item));
        for mutate in [
            |it: &mut crate::scanner::CleanupItem| it.shared = false,
            |it: &mut crate::scanner::CleanupItem| it.user_data = false,
            |it: &mut crate::scanner::CleanupItem| it.user_library = false,
        ] {
            let mut forged = item.clone();
            mutate(&mut forged);
            assert!(!was_recent_uninstall_item(app, &forged));
        }
    }
}
