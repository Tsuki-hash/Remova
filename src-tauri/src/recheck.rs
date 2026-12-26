//! Report-bound, read-only verification. A client supplies row numbers, never
//! paths. Receipts outlive a page but never a process or an account change.
use crate::{
    apps::InstalledApp,
    executor::{FullCleanupReport, ItemDetail},
};
use serde::Serialize;
use std::{
    collections::{BTreeSet, VecDeque},
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const EXPIRED: &str = "review:expired";
const INVALID: &str = "review:invalid";
struct Record {
    id: String,
    history: Option<crate::history::HistoryEntry>,
    sid: String,
    at: Instant,
    app: InstalledApp,
    rows: Vec<ItemDetail>,
    monitor_brief: Option<crate::ai::ReportBriefInput>,
}
static RECORDS: Mutex<VecDeque<Arc<Record>>> = Mutex::new(VecDeque::new());

pub(crate) fn register(
    app: &InstalledApp,
    report: &mut FullCleanupReport,
    history: Option<crate::history::HistoryEntry>,
) {
    if report.dry_run {
        return;
    }
    let (Ok(id), Some(sid), Ok(mut records)) = (
        crate::inventory::token(),
        crate::sysops::current_user_sid(),
        RECORDS.lock(),
    ) else {
        return;
    };
    records.retain(|r| r.at.elapsed() < Duration::from_secs(3600));
    while records.len() >= 512 {
        records.pop_front();
    }
    records.push_back(Arc::new(Record {
        id: id.clone(),
        history,
        sid,
        at: Instant::now(),
        app: app.clone(),
        rows: report.item_details.clone(),
        monitor_brief: (app.source == "Monitor").then(|| crate::ai::ReportBriefInput {
            app_name: app.name.clone(),
            deleted: report.deleted as usize,
            failed: report.failed as usize,
            skipped: report.skipped as usize,
            aborted: report.aborted,
            backup_dir: report.backup_dir.clone(),
            restore_point_ok: report.restore_point_ok,
            top_failed: vec![],
        }),
    }));
    report.report_id = Some(id);
}

// A saved row never contains a receipt. Only the live receipt can look up
// its own unchanged row, and it cannot create or renew a verification session.
fn linked_history(id: &str) -> Option<String> {
    let record = find(id).ok()?;
    let entry = record.history.as_ref()?;
    let rules = crate::ignore::load_checked().ok()?;
    crate::ignore::require_visible_app(&rules, &record.app).ok()?;
    if record
        .rows
        .iter()
        .any(|row| crate::ignore::is_path_ignored(&rules, &row.path))
    {
        return None;
    }
    let list = crate::history::load_checked(crate::history::HISTORY_MAX_ROWS).ok()?;
    let mut matching = list.iter().filter(|row| row.id == entry.id);
    (matching.next() == Some(entry) && matching.next().is_none()).then(|| entry.id.clone())
}

#[tauri::command]
pub(crate) async fn active_report_history_id(report_id: String) -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || linked_history(&report_id))
        .await
        .ok()
        .flatten()
}

pub(crate) fn monitor_brief(
    id: Option<&str>,
    name: &str,
    failed: &[String],
) -> Result<crate::ai::ReportBriefInput, String> {
    let record = find(id.ok_or(EXPIRED)?)?;
    let mut input = record
        .monitor_brief
        .clone()
        .filter(|b| record.app.source == "Monitor" && b.app_name == name)
        .ok_or(INVALID)?;
    input.top_failed = verified_failures(&record, failed);
    Ok(input)
}

fn verified_failures(record: &Record, requested: &[String]) -> Vec<String> {
    requested
        .iter()
        .take(5)
        .filter(|path| {
            let mut failed = false;
            for row in record
                .rows
                .iter()
                .filter(|row| row.path.eq_ignore_ascii_case(path))
            {
                // A shared path cannot borrow authorization from another row.
                if row.disposition.is_some() || row.kind == "path" && row.status == "failed" {
                    return false;
                }
                failed |= row.status == "failed" && row.path == **path;
            }
            failed
        })
        .cloned()
        .collect()
}

pub(crate) fn report_failures(
    id: Option<&str>,
    app: &InstalledApp,
    requested: &[String],
) -> Vec<String> {
    let Some(record) = id.and_then(|id| find(id).ok()) else {
        return Vec::new();
    };
    if !crate::protection::same_registration(&record.app, app) {
        return Vec::new();
    }
    verified_failures(&record, requested)
}

fn find(id: &str) -> Result<Arc<Record>, String> {
    let sid = crate::sysops::current_user_sid().ok_or(EXPIRED)?;
    RECORDS
        .lock()
        .map_err(|_| EXPIRED)?
        .iter()
        .find(|r| r.id == id && r.sid == sid && r.at.elapsed() < Duration::from_secs(3600))
        .cloned()
        .ok_or_else(|| EXPIRED.into())
}

#[derive(Serialize)]
pub(crate) struct Finding {
    row: usize,
    state: &'static str,
}
pub(crate) fn exists(row: &ItemDetail) -> Result<bool, String> {
    match row.kind.as_str() {
        "registry" => crate::regscan::target_exists(&row.path),
        "path" => {
            let scope = match row.scope.as_deref() {
                Some(s @ ("User" | "Machine")) => s,
                _ => return Err(INVALID.into()),
            };
            let value = crate::regops::read_path_scope_public(scope)?;
            Ok(crate::regops::path_contains_entry(&value, &row.path))
        }
        "file" | "dir" => {
            let path = Path::new(&row.path);
            if !crate::fsutil::is_local_drive_path(&row.path) {
                return Err(INVALID.into());
            }
            match crate::fsutil::scan_path_metadata(path) {
                Ok(metadata) if !crate::fsutil::is_reparse_metadata(&metadata) => Ok(true),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
                _ => Err(INVALID.into()),
            }
        }
        _ => Err(INVALID.into()),
    }
}
fn check_with(
    rows: &[ItemDetail],
    ids: &[usize],
    mut lookup: impl FnMut(&ItemDetail) -> Result<bool, String>,
) -> Result<Vec<Finding>, String> {
    let mut seen = BTreeSet::new();
    if ids.len() > 128
        || ids
            .iter()
            .any(|&id| !seen.insert(id) || !rows.get(id).is_some_and(|row| row.status == "deleted"))
    {
        return Err(INVALID.into());
    }
    let mut result = vec![];
    for &row in ids {
        if !crate::scan_task::checkpoint("verifying", result.len()) {
            return Err("scan:cancelled".into());
        }
        let state = match lookup(&rows[row]) {
            Ok(false) => "removed",
            Ok(true) => "present",
            Err(_) => "unknown",
        };
        result.push(Finding { row, state });
    }
    Ok(result)
}

#[tauri::command]
pub(crate) async fn verify_cleanup_report(
    report_id: String,
    rows: Vec<usize>,
    scan_id: u32,
) -> Result<Vec<Finding>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::scan_task::run(scan_id, || {
            let record = find(&report_id)?;
            check_with(&record.rows, &rows, exists)
        })
    })
    .await
    .map_err(|_| EXPIRED)??
}

#[tauri::command]
pub(crate) async fn review_registry_sources(
    report_id: String,
    sources: Vec<String>,
    scan_id: u32,
) -> Result<crate::deep_reg::RegistryCheckResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::scan_task::run(scan_id, || {
            let record = find(&report_id)?;
            let rules = crate::ignore::load_checked()?;
            crate::ignore::require_visible_app(&rules, &record.app)?;
            crate::deep_reg::check_sources(&record.app.name, &sources)
        })
    })
    .await
    .map_err(|_| EXPIRED)??
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_link_requires_live_receipt_visible_app_and_intact_row() {
        let tmp = crate::test_support::TempDir::new("report-link");
        tmp.subdir("Remova");
        let _guard = crate::history::use_history_dir(tmp.path());
        let rules = tmp.join("rules.json");
        crate::ignore::with_test_ignore_path(rules.clone(), || {
            let app = InstalledApp {
                name: "Twins".into(),
                source: "HKCU".into(),
                version: String::new(),
                publisher: String::new(),
                install_location: String::new(),
                uninstall_string: String::new(),
                quiet_uninstall_string: String::new(),
                registry_key: "fixture".into(),
                estimated_size_kb: 0,
                install_date: String::new(),
                display_icon: String::new(),
            };
            let mut report:FullCleanupReport=serde_json::from_value(serde_json::json!({
                "app_name":app.name,"dry_run":false,"backup_dir":"","uninstall_ok":false,"uninstall_message":"",
                "deleted":1,"failed":0,"skipped":0,"aborted":false,"restore_point_ok":false,
                "restore_point_msg":"","errors":[],"item_details":[]
            })).unwrap();
            let append = || {
                crate::history::append("Twins", 1, 0, 0, 0, false, false, "")
                    .unwrap()
                    .unwrap()
            };
            let first = append();
            let id = first.id.clone();
            let second = append();
            assert_ne!(id, second.id);
            register(&app, &mut report, Some(first));
            let receipt = report.report_id.as_ref().unwrap();
            assert_eq!(linked_history(receipt).as_deref(), Some(id.as_str()));
            assert!(linked_history(&second.id).is_none());
            std::fs::write(&rules, br#"{"names":["Twins"]}"#).unwrap();
            assert!(linked_history(receipt).is_none());
            std::fs::write(&rules, b"{}").unwrap();
            assert_eq!(crate::history::delete_by_ids(&[id]).unwrap(), 1);
            assert!(linked_history(receipt).is_none());
            assert_eq!(crate::history::load_checked(2).unwrap(), vec![second]);
        });
    }

    fn item(status: &str) -> ItemDetail {
        ItemDetail {
            disposition: None,
            path: r"C:\Fixture".into(),
            kind: "dir".into(),
            scope: None,
            status: status.into(),
            message: String::new(),
        }
    }
    #[test]
    fn only_successful_rows_can_be_checked_and_errors_are_not_absence() {
        let mut rows = vec![item("deleted"); 8];
        rows.extend([
            item("skipped"),
            item("skipped"),
            item("skipped"),
            item("delayed"),
            item("failed"),
        ]);
        let mut calls = 0;
        let findings = check_with(&rows, &(0..8).collect::<Vec<_>>(), |_| {
            calls += 1;
            match calls {
                7 => Ok(true),
                8 => Err("denied".into()),
                _ => Ok(false),
            }
        })
        .unwrap();
        for (state, expected) in [("removed", 6), ("present", 1), ("unknown", 1)] {
            assert_eq!(
                findings.iter().filter(|r| r.state == state).count(),
                expected
            );
        }
        for ids in [vec![0, 0], vec![8], vec![11], vec![12], vec![13]] {
            assert!(check_with(&rows, &ids, |_| panic!("invalid request must not read")).is_err());
        }
        assert!(find("invalid").is_err());
    }
}
