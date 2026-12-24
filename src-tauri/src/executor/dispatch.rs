//! Per-process observations. A lost IPC response never becomes permission to run
//! the same operation a second time. No command lines or row data are persisted.
use super::{FullCleanupReport, OfficialUninstallResult};
use crate::{apps::InstalledApp, protection::same_registration};
use std::{
    cell::Cell,
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};

struct Record {
    target: InstalledApp,
    report: Option<FullCleanupReport>,
    late: Option<OfficialUninstallResult>,
}
static ENTRIES: Mutex<BTreeMap<u32, Record>> = Mutex::new(BTreeMap::new());
static WAITING: AtomicBool = AtomicBool::new(false);
thread_local! { static CURRENT: Cell<Option<u32>> = const { Cell::new(None) }; }

pub(crate) fn start(id: u32, target: &InstalledApp) -> Result<(), String> {
    let mut entries = ENTRIES.lock().map_err(|_| "batch:state")?;
    while entries.len() >= 512 {
        let Some(key) = entries
            .iter()
            .find(|(_, entry)| entry.report.is_some())
            .map(|(&key, _)| key)
        else {
            return Err("batch:state".into());
        };
        entries.remove(&key);
    }
    entries.insert(
        id,
        Record {
            target: target.clone(),
            report: None,
            late: None,
        },
    );
    CURRENT.set(Some(id));
    Ok(())
}

pub(crate) fn finish(id: u32, report: &FullCleanupReport) {
    CURRENT.set(None);
    if let Ok(mut entries) = ENTRIES.lock() {
        if let Some(entry) = entries.get_mut(&id) {
            entry.report = Some(report.clone());
        }
    }
}
pub(super) fn begin_wait() -> Option<u32> {
    WAITING.store(true, Ordering::Release);
    CURRENT.get()
}

pub(super) fn observed(id: Option<u32>, app: &InstalledApp, outcome: OfficialUninstallResult) {
    if let (Some(id), Ok(mut entries)) = (id, ENTRIES.lock()) {
        if let Some(entry) = entries
            .get_mut(&id)
            .filter(|entry| same_registration(app, &entry.target))
        {
            entry.late = Some(outcome);
        }
    }
    WAITING.store(false, Ordering::Release);
}

pub(crate) fn waiting() -> bool {
    WAITING.load(Ordering::Acquire)
}

#[derive(serde::Serialize)]
pub(crate) struct Observation {
    operation_id: u32,
    report: Option<FullCleanupReport>,
    late: Option<OfficialUninstallResult>,
}

#[tauri::command]
pub(crate) fn inspect_cleanup_request(
    operation_id: u32,
    app: InstalledApp,
) -> Result<Observation, String> {
    let entries = ENTRIES.lock().map_err(|_| "batch:state")?;
    let entry = entries
        .get(&operation_id)
        .filter(|entry| same_registration(&entry.target, &app))
        .ok_or("batch:expired")?;
    Ok(Observation {
        operation_id,
        report: entry.report.clone(),
        late: entry.late.clone(),
    })
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Target {
    app: InstalledApp,
    receipt: Option<u64>,
}

#[derive(serde::Serialize)]
pub(crate) struct Preflight {
    account: String,
    rules: String,
    states: Vec<&'static str>,
}

fn guard() -> Result<(), String> {
    if waiting() || super::cleanup_request::active() || super::CLEANUP_LOCK.try_lock().is_err() {
        return Err("batch:running".into());
    }
    if !matches!(
        super::reboot::gate_status(),
        super::reboot::GateStatus::Clear
    ) {
        return Err(super::reboot::PENDING_MESSAGE.into());
    }
    Ok(())
}

fn prepare(targets: Vec<Target>) -> Result<Preflight, String> {
    guard()?;
    let (ignore, rules) = crate::inventory::visibility()?;
    let sid = crate::sysops::current_user_sid().ok_or("batch:state")?;
    let account = crate::path_seal::map_digest(sid.as_bytes());
    if account.is_empty() {
        return Err("batch:state".into());
    }
    let (raw, completeness) = crate::apps::scan_install_registrations();
    if completeness.status != crate::scan_contract::ScanStatus::Complete
        || !completeness.failed_roots.is_empty()
    {
        return Err("batch:partial".into());
    }
    let mut index: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for app in &raw {
        index
            .entry((&app.source, app.registry_key.to_lowercase()))
            .or_default()
            .push(app);
    }
    let states = targets
        .iter()
        .map(|target| {
            let app = &target.app;
            if crate::ignore::require_visible_app(&ignore, app).is_err() {
                return "ignored";
            }
            if let Some(receipt) = target.receipt {
                return if super::uninstall_review::verify(app, receipt)
                    .is_ok_and(|live| same_registration(app, &live))
                {
                    "ready"
                } else {
                    "expired"
                };
            }
            if super::uninstall_review::has_review(app) {
                return "reviewed";
            }
            match index
                .get(&(&app.source, app.registry_key.to_lowercase()))
                .map(Vec::as_slice)
            {
                Some([live]) if same_registration(live, app) => "ready",
                _ => "changed",
            }
        })
        .collect();
    guard()?;
    if crate::inventory::visibility()?.1 != rules {
        return Err("batch:state".into());
    }
    Ok(Preflight {
        account,
        rules,
        states,
    })
}

#[tauri::command]
pub(crate) async fn prepare_batch(targets: Vec<Target>) -> Result<Preflight, String> {
    tauri::async_runtime::spawn_blocking(move || prepare(targets))
        .await
        .map_err(|_| "batch:state")?
}
