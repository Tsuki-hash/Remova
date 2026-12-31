//! Cleanup history listing, CSV export, and deletion.

use crate::fsutil;
use crate::history;

async fn history_worker<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    #[cfg(test)]
    let dir = history::test_history_dir();
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(test)]
        if let Some(root) = dir {
            let _guard = history::use_history_dir(&root);
            return crate::ignore::with_test_ignore_path(root.join("ignore.json"), job);
        }
        job()
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn list_cleanup_history(all: Option<bool>) -> Result<history::HistoryRead, String> {
    history_worker(move || {
        history::load_with_status(if all.unwrap_or(false) {
            history::HISTORY_MAX_ROWS
        } else {
            crate::constants::HISTORY_LIST_CAP
        })
    })
    .await
}

/// Delete rows by IDs from `list_cleanup_history`. Returns removed count.
#[tauri::command]
pub async fn delete_cleanup_history(ids: Vec<String>) -> Result<usize, String> {
    tauri::async_runtime::spawn_blocking(move || history::delete_by_ids(&ids))
        .await
        .map_err(|e| e.to_string())?
}

/// Clear the cleanup history log (backup sessions are left untouched).
#[tauri::command]
pub async fn clear_cleanup_history() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(history::clear_all)
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn export_history_csv() -> Result<String, String> {
    history_worker(|| {
        let result = history::load_with_status(history::HISTORY_MAX_ROWS)?;
        let rules = crate::ignore::load_checked()?;
        Ok(history_csv(result, &rules))
    })
    .await
}

fn history_csv(result: history::HistoryRead, rules: &crate::ignore::IgnoreList) -> String {
    // Excel (the default Windows .csv handler) needs a UTF-8 BOM
    // or it decodes Chinese app names as ANSI.
    let mut out = String::from(
        "\u{FEFF}app_name,deleted,failed,skipped,delayed,aborted,backup_dir,created_at,processed_logical_bytes,partial,net_released_bytes,volume_changes,cache_members_removed,cache_failure\n",
    );
    for e in result.entries {
        // No publisher or install path was recorded in legacy history.
        let hidden = crate::ignore::is_name_ignored(rules, &e.app_name);
        let hide_dir = hidden || crate::ignore::is_path_ignored(rules, &e.backup_dir);
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{},{},{},{},{}\n",
            fsutil::csv_escape(if hidden { "<ignored>" } else { &e.app_name }),
            e.deleted,
            e.failed,
            e.skipped,
            e.delayed,
            e.aborted,
            fsutil::csv_escape(if hide_dir { "" } else { &e.backup_dir }),
            fsutil::csv_escape(&e.created_at),
            e.processed
                .as_ref()
                .and_then(|p| p
                    .logical_bytes
                    .parse::<u128>()
                    .ok()
                    .filter(|n| *n != 0 || !p.partial))
                .map(|n| n.to_string())
                .unwrap_or_default(),
            e.processed
                .as_ref()
                .map(|p| p.partial.to_string())
                .unwrap_or_default(),
            e.processed
                .as_ref()
                .filter(|p| p.evidence.is_some() && !p.partial)
                .and_then(|p| p.net_bytes.as_ref()?.parse::<u64>().ok())
                .map(|n| n.to_string())
                .unwrap_or_default(),
            e.processed
                .as_ref()
                .filter(|p| !p.volume_changes.is_empty())
                .and_then(|p| serde_json::to_string(&p.volume_changes).ok())
                .map(|v| fsutil::csv_escape(&v))
                .unwrap_or_default(),
            e.partial_cache
                .as_ref()
                .map(|p| p.removed.to_string())
                .unwrap_or_default(),
            e.partial_cache
                .as_ref()
                .map(|p| fsutil::csv_escape(&p.reason))
                .unwrap_or_default()
        ));
    }
    if result.corrupt_rows > 0 {
        out.push_str(&format!(
            "# skipped_unreadable_rows,{}\n",
            result.corrupt_rows
        ));
    }
    out
}

#[test]
fn csv_omits_ignored_names_and_their_sessions_without_losing_counts() {
    let row = history::HistoryEntry {
        app_name: "Example".into(),
        id: "record".into(),
        deleted: 2,
        failed: 3,
        skipped: 4,
        delayed: 1,
        aborted: false,
        dry_run: false,
        backup_dir: r"D:\Example-session".into(),
        partial_cache: Some(history::PartialCache {
            removed: 7,
            reason: "changed".into(),
        }),
        processed: None,
        created_at: "today".into(),
    };
    let entries = vec![
        row.clone(),
        history::HistoryEntry {
            app_name: "Other".into(),
            backup_dir: r"D:\other".into(),
            ..row
        },
    ];
    let rules = crate::ignore::IgnoreList {
        names: vec!["example".into()],
        ..Default::default()
    };
    let csv = history_csv(
        history::HistoryRead {
            entries: entries.clone(),
            corrupt_rows: 1,
        },
        &rules,
    );
    assert!(!csv.contains("Example"));
    assert!(
        csv.contains("Other") && csv.contains("other") && csv.contains("skipped_unreadable_rows,1")
    );
    assert_eq!(csv.lines().count(), 4);
    let restored = history_csv(
        history::HistoryRead {
            entries,
            corrupt_rows: 0,
        },
        &Default::default(),
    );
    assert!(restored.contains("Example-session"));
    assert!(restored
        .lines()
        .next()
        .unwrap()
        .ends_with("cache_members_removed,cache_failure"));
    assert!(restored.lines().nth(1).unwrap().ends_with(",7,changed"));
    for (name, rule) in [
        ("Éditeur", "éditeur"),
        ("ПРИМЕР", "пример"),
        ("工具", "工具"),
    ] {
        let original = history::HistoryEntry {
            app_name: name.into(),
            backup_dir: r"D:\private-marker".into(),
            id: "one".into(),
            deleted: 3,
            failed: 1,
            skipped: 0,
            delayed: 0,
            dry_run: false,
            aborted: false,
            partial_cache: None,
            processed: None,
            created_at: "today".into(),
        };
        let csv = history_csv(
            history::HistoryRead {
                entries: vec![original],
                corrupt_rows: 1,
            },
            &crate::ignore::IgnoreList {
                names: vec![rule.into()],
                ..Default::default()
            },
        );
        assert!(!csv.contains(name) && !csv.contains("private-marker"));
        assert!(csv.contains("skipped_unreadable_rows,1"));
    }
}

#[test]
fn volume_observations_remain_separate_from_net_attribution_in_csv() {
    let row=history::HistoryEntry{
        partial_cache:None,
        app_name:"example".into(),id:"sample".into(),deleted:1,failed:0,skipped:0,
        delayed:0,aborted:false,dry_run:false,backup_dir:String::new(),created_at:"today".into(),
        processed:Some(serde_json::from_value(serde_json::json!({"logical_bytes":"41","partial":false,"net_bytes":null,"evidence":null,
        "volume_changes":[{"drive":"D","start":100,"end":102,"before":"300","after":"250"}]})).unwrap()),
    };
    let csv = history_csv(
        history::HistoryRead {
            entries: vec![row],
            corrupt_rows: 0,
        },
        &Default::default(),
    );
    assert!(csv.contains("net_released_bytes,volume_changes"));
    assert!(csv.contains("today,41,false,,"));
    assert!(csv.contains("300") && csv.contains("250"));
}
