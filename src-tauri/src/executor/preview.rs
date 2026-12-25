//! Dry-run (preview-only) cleanup plan —shares the real delete gates, writes nothing.

use crate::scanner::{CleanupItem, ItemKind};
use std::path::Path;

use super::{CleanupReport, ItemDetail};

/// Dry-run with the same semantic gates as full delete when `app` is known.
pub fn run_cleanup_dry_for_app(
    app: &crate::apps::InstalledApp,
    items: &[CleanupItem],
) -> CleanupReport {
    run_cleanup_dry_for_app_source(app, items, crate::policy::CleanupSource::Uninstall)
}

pub fn run_cleanup_dry_for_app_source(
    app: &crate::apps::InstalledApp,
    items: &[CleanupItem],
    source: crate::policy::CleanupSource,
) -> CleanupReport {
    run_cleanup_dry_for_app_snapshot(app, items, source, None)
}

pub(crate) fn run_cleanup_dry_for_app_snapshot(
    app: &crate::apps::InstalledApp,
    items: &[CleanupItem],
    source: crate::policy::CleanupSource,
    scan: Option<&crate::scan_allow::AppFileSnapshot>,
) -> CleanupReport {
    let mut deleted_planned = 0u32;
    let mut skipped = 0u32;
    let errors = vec![];
    let mut details = vec![];
    // the preview must not answer a damaged ignore list with a
    // wider list than the run that follows. `load()` swallows the read error.
    let ignore = match crate::ignore::load_checked() {
        Ok(ignore) => ignore,
        Err(e) => return ignore_read_abort_dry(app.name.clone(), e),
    };

    if let Some(snapshot) = scan {
        if let Err(error) = snapshot.verify_registration() {
            return ignore_read_abort_dry(app.name.clone(), error);
        }
    }
    let mut checks = crate::protection::Checks::default();
    let ownership = (source == crate::policy::CleanupSource::Orphan)
        .then(crate::orphans::CleanupOwnership::read);
    for it in items {
        let decision = crate::policy::gate_cleanup_item(Some(app), it, source, &ignore);
        let refused = if !decision.is_allow() {
            Some(decision.message())
        } else {
            ownership
                .as_ref()
                .and_then(|owners| owners.verify(Path::new(&it.path)).err())
                .or_else(|| checks.check(app, it, source, scan).err())
        };
        if let Some(message) = refused {
            skipped += 1;
            details.push(ItemDetail {
                disposition: Some(super::Disposition::Unverified),
                scope: crate::scanner::path_scope(it).map(str::to_owned),
                path: it.path.clone(),
                kind: format!("{:?}", it.kind).to_lowercase(),
                status: "skipped".into(),
                message: message.to_string(),
            });
            continue;
        }
        // align dry-run outcome probes with full delete: a probe error is
        // "cannot tell" and must not be planned as deletable.
        let reason = match it.kind {
            ItemKind::File | ItemKind::Dir => match Path::new(&it.path).try_exists() {
                Ok(true) => None,
                Ok(false) => Some("path missing"),
                Err(_) => Some("access denied"),
            },
            ItemKind::Path => path_refusal(it),
            ItemKind::Registry => None,
        };
        if let Some(message) = reason {
            skipped += 1;
            details.push(ItemDetail {
                disposition: Some(super::Disposition::Unverified),
                scope: crate::scanner::path_scope(it).map(str::to_owned),
                path: it.path.clone(),
                kind: format!("{:?}", it.kind).to_lowercase(),
                status: "skipped".into(),
                message: message.into(),
            });
            continue;
        }
        deleted_planned += 1;
        details.push(ItemDetail {
            disposition: None,
            scope: crate::scanner::path_scope(it).map(str::to_owned),
            path: it.path.clone(),
            kind: format!("{:?}", it.kind).to_lowercase(),
            status: "planned".into(),
            message: "[dry-run]".into(),
        });
    }

    CleanupReport {
        app_name: app.name.clone(),
        app_key: crate::apps::app_key(app),
        dry_run: true,
        uninstall_command: vec![],
        uninstall_message: "dry-run: official uninstaller not launched".into(),
        deleted_planned,
        skipped,
        errors,
        item_details: details,
    }
}

/// Legacy dry-run without app context —still shares policy safety/user_data gates (A-N3).
/// Prefer `run_cleanup_dry_for_app` when an InstalledApp is known.
pub fn run_cleanup_dry(app_name: &str, items: &[CleanupItem]) -> CleanupReport {
    let ignore = match crate::ignore::load_checked() {
        Ok(ignore) => ignore,
        Err(e) => return ignore_read_abort_dry(app_name.to_string(), e),
    };
    let mut deleted_planned = 0u32;
    let mut skipped = 0u32;
    let errors = vec![];
    let mut details = vec![];

    for it in items {
        let decision = crate::policy::gate_cleanup_item(
            None,
            it,
            crate::policy::CleanupSource::Uninstall,
            &ignore,
        );
        let path_probe = match it.kind {
            ItemKind::File | ItemKind::Dir => Some(Path::new(&it.path).try_exists()),
            _ => None,
        };
        let path_reason = (decision.is_allow() && matches!(it.kind, ItemKind::Path))
            .then(|| path_refusal(it))
            .flatten();
        let ok = decision.is_allow()
            && match path_probe {
                Some(Ok(true)) => true,
                Some(_) => false,
                None => match it.kind {
                    ItemKind::Path => path_reason.is_none(),
                    _ => true,
                },
            };
        if !ok {
            skipped += 1;
            details.push(ItemDetail {
                disposition: Some(super::Disposition::Unverified),
                scope: crate::scanner::path_scope(it).map(str::to_owned),
                path: it.path.clone(),
                kind: format!("{:?}", it.kind).to_lowercase(),
                status: "skipped".into(),
                message: if decision.is_allow() {
                    match path_probe {
                        Some(Ok(false)) => "path missing".into(),
                        Some(Err(_)) => "access denied".into(),
                        _ if path_reason.is_some() => path_reason.unwrap_or_default().into(),
                        _ => "failed safety gate".into(),
                    }
                } else {
                    decision.message().to_string()
                },
            });
            continue;
        }
        deleted_planned += 1;
        details.push(ItemDetail {
            disposition: None,
            scope: crate::scanner::path_scope(it).map(str::to_owned),
            path: it.path.clone(),
            kind: format!("{:?}", it.kind).to_lowercase(),
            status: "planned".into(),
            message: "[dry-run]".into(),
        });
    }

    CleanupReport {
        app_name: app_name.to_string(),
        app_key: String::new(),
        dry_run: true,
        uninstall_command: vec![],
        uninstall_message: "dry-run: official uninstaller not launched".into(),
        deleted_planned,
        skipped,
        errors,
        item_details: details,
    }
}

fn path_refusal(item: &CleanupItem) -> Option<&'static str> {
    let present = match crate::scanner::path_scope(item) {
        Some(scope) => crate::regops::read_path_scope_public(scope)
            .map(|value| crate::regops::path_contains_entry(&value, &item.path)),
        None => crate::regops::path_entry_presence(&item.path),
    };
    match present {
        Ok(true) => None,
        Ok(false) => Some("not found in PATH"),
        Err(_) => Some("PATH scope unreadable"),
    }
}

#[test]
fn path_preview_reads_only_the_selected_scope() {
    use crate::regops::path_mock;
    let _lock = path_mock::lock_mock();
    let _reset = path_mock::reset_on_drop();
    let mut item = crate::scan_allow::tests::cleanup_item(r"C:\FixtureTools\DemoTool\bin");
    item.kind = ItemKind::Path;
    path_mock::install("", &item.path);
    item.reason = "PATH entry (User)".into();
    assert_eq!(path_refusal(&item), Some("not found in PATH"));
    path_mock::set_fail_scope_read(Some("User"));
    assert_eq!(path_refusal(&item), Some("PATH scope unreadable"));
    item.reason = "PATH entry (Machine)".into();
    assert_eq!(path_refusal(&item), None);
    path_mock::install(&item.path, &item.path);
    path_mock::set_fail_scope_read(Some("Machine"));
    assert_eq!(path_refusal(&item), Some("PATH scope unreadable"));
    item.reason = "PATH entry (User)".into();
    assert_eq!(path_refusal(&item), None);
}

/// A preview stops, like the real run, when the ignore list cannot be read.
/// Named apart from pipeline.rs's FullCleanupReport variant on purpose: the
/// two share a purpose, not a return type.
fn ignore_read_abort_dry(app_name: String, error: String) -> CleanupReport {
    CleanupReport {
        app_name,
        app_key: String::new(),
        dry_run: true,
        uninstall_command: vec![],
        uninstall_message: error.clone(),
        deleted_planned: 0,
        skipped: 0,
        errors: vec![error],
        item_details: vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dry_run_counts_registry_safe() {
        let items = vec![CleanupItem {
            path: r"HKLM64\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{ABC}".into(),
            kind: ItemKind::Registry,
            score: 90,
            confidence: crate::scanner::Confidence::Confirmed,
            risk: crate::scanner::RiskLevel::Low,
            reason: "t".into(),
            evidence: vec![],
            shared: false,
            service_bound: false,
            user_data: false,
            user_library: false,
            size_kb: None,
            size_capped: false,
            bucket: None,
        }];
        let r = run_cleanup_dry("App", &items);
        assert!(r.dry_run);
        assert_eq!(r.deleted_planned, 1);
        assert_eq!(r.skipped, 0);
    }

    #[test]
    fn dry_run_skips_critical_service() {
        let items = vec![CleanupItem {
            path: r"HKLM64\SYSTEM\CurrentControlSet\Services\Winmgmt".into(),
            kind: ItemKind::Registry,
            score: 40,
            confidence: crate::scanner::Confidence::Suspected,
            risk: crate::scanner::RiskLevel::High,
            reason: "t".into(),
            evidence: vec![],
            shared: false,
            service_bound: false,
            user_data: false,
            user_library: false,
            size_kb: None,
            size_capped: false,
            bucket: None,
        }];
        let r = run_cleanup_dry("App", &items);
        assert_eq!(r.skipped, 1);
        assert_eq!(r.deleted_planned, 0);
    }
}
