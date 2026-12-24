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
            .find(|(_, entry)| entry.report.is_some() || entry.late.is_some())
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
/// A separate review has no cleanup report. Keep its actual outcome for
/// read-only inspection, including when the renderer lost the reply.
pub(crate) fn single(
    id: u32,
    app: &InstalledApp,
    run: impl FnOnce() -> Result<OfficialUninstallResult, String>,
) -> Result<OfficialUninstallResult, String> {
    start(id, app)?;
    let result = run();
    CURRENT.set(None);
    let outcome = match &result {
        Ok(r) if r.message.starts_with("vendor:") => return result,
        Ok(r) => r.clone(),
        Err(message) => OfficialUninstallResult {
            ok: false,
            had_command: false,
            message: message.clone(),
            uninstall_review: None,
            reboot_initiated: false,
            reboot_gate_persisted: true,
            review_record_failed: false,
        },
    };
    if let Ok(mut entries) = ENTRIES.lock() {
        if let Some(entry) = entries.get_mut(&id) {
            entry.late.get_or_insert(outcome);
        }
    }
    result
}
pub(super) fn begin_wait() -> Option<u32> {
    WAITING.store(true, Ordering::Release);
    CURRENT.get()
}

pub(super) fn observed(id: Option<u32>, app: &InstalledApp, outcome: OfficialUninstallResult) {
    record_observation(id, app, outcome);
    WAITING.store(false, Ordering::Release);
}

fn record_observation(id: Option<u32>, app: &InstalledApp, outcome: OfficialUninstallResult) {
    if let (Some(id), Ok(mut entries)) = (id, ENTRIES.lock()) {
        if let Some(entry) = entries
            .get_mut(&id)
            .filter(|entry| same_registration(app, &entry.target))
        {
            entry.late = Some(outcome);
        }
    }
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
    let states = preflight_states(&targets, &ignore)?;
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

fn preflight_states(
    targets: &[Target],
    ignore: &crate::ignore::IgnoreList,
) -> Result<Vec<&'static str>, String> {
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
            if crate::ignore::require_visible_app(ignore, app).is_err() {
                return "ignored";
            }
            if let Some(receipt) = target.receipt {
                return if super::uninstall_review::verify_with_inventory(app, receipt, Some(&raw))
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
    Ok(states)
}

#[tauri::command]
pub(crate) async fn prepare_batch(targets: Vec<Target>) -> Result<Preflight, String> {
    tauri::async_runtime::spawn_blocking(move || prepare(targets))
        .await
        .map_err(|_| "batch:state")?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::{inventory_test_support, ScannedApp};
    use crate::scan_contract::ScanCompleteness;
    use std::sync::{atomic::AtomicUsize, Arc};

    fn sample_app() -> InstalledApp {
        InstalledApp {
            name: "Preflight Sample".into(),
            source: "HKCU".into(),
            registry_key: r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\RemovaPreflightFixtureNeverInstalled".into(),
            version: "1".into(),
            publisher: "Fixture".into(),
            install_location: r"C:\PreflightFixture".into(),
            uninstall_string: "unused.exe".into(),
            quiet_uninstall_string: String::new(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        }
    }

    #[test]
    fn single_attempts_are_bound_to_the_request_and_registration() {
        use super::super::cleanup_request::{begin, CleanupRequest};
        let app = sample_app();
        let id = begin().unwrap();
        let outcome = |message: &str| OfficialUninstallResult {
            ok: message == "done",
            message: message.into(),
            had_command: true,
            uninstall_review: None,
            reboot_initiated: false,
            reboot_gate_persisted: true,
            review_record_failed: false,
        };
        CleanupRequest::claim(id)
            .unwrap()
            .run(|| {
                single(id, &app, || {
                    assert_eq!(CURRENT.get(), Some(id));
                    Ok(outcome("vendor:timeout"))
                })
            })
            .unwrap();
        assert!(CURRENT.get().is_none());
        let mut other = app.clone();
        other.version.push('2');
        assert!(inspect_cleanup_request(id, other).is_err());
        assert!(inspect_cleanup_request(id, app.clone())
            .unwrap()
            .late
            .is_none());
        record_observation(Some(id), &app, outcome("done"));
        let next = begin().unwrap();
        CleanupRequest::claim(next)
            .unwrap()
            .run(|| single(next, &app, || Ok(outcome("failed"))))
            .unwrap();
        assert_eq!(
            inspect_cleanup_request(next, app.clone())
                .unwrap()
                .late
                .unwrap()
                .message,
            "failed"
        );
        assert!(inspect_cleanup_request(id, app).unwrap().late.unwrap().ok);
    }

    #[test]
    fn residual_receipts_share_only_the_current_preflight() {
        let app = sample_app();
        let ticket = super::super::uninstall_review::issue(
            ScannedApp {
                app: app.clone(),
                registration_aliases: vec![],
            },
            vec![],
        )
        .unwrap();
        let reads = Arc::new(AtomicUsize::new(0));
        let seen = reads.clone();
        let installed = app.clone();
        let _fixture = inventory_test_support::use_source(move || {
            let n = seen.fetch_add(1, Ordering::SeqCst);
            (
                if n == 4 {
                    vec![installed.clone()]
                } else {
                    vec![]
                },
                ScanCompleteness::complete(),
            )
        });
        let rules = Default::default();
        for (i, n) in [1, 5, 12, 64, 1].into_iter().enumerate() {
            let targets: Vec<_> = (0..n)
                .map(|_| Target {
                    app: app.clone(),
                    receipt: Some(ticket),
                })
                .collect();
            assert_eq!(
                preflight_states(&targets, &rules).unwrap(),
                vec![if i == 4 { "expired" } else { "ready" }; n]
            );
            assert_eq!(reads.load(Ordering::SeqCst), i + 1);
        }
    }
}
