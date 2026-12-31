//! Full-pipeline smoke test: dry-run →backup →delete →restore.
//! Keep the application, backup, seal store and ignore file in one disposable directory.

use std::fs;
use std::path::PathBuf;

use crate::apps::{inventory_test_support, InstalledApp};
use crate::executor::{
    run_cleanup_dry, run_cleanup_dry_for_app, run_full_cleanup, FullCleanupOptions,
};
use crate::scan_contract::{ScanCompleteness, ScanStatus};
use crate::scanner::{CleanupItem, Confidence, Evidence, ItemKind, RiskLevel};

fn fake_app(name: &str, loc: &str) -> InstalledApp {
    InstalledApp {
        name: name.into(),
        version: "1.0.0".into(),
        publisher: "Test Vendor".into(),
        install_location: loc.into(),
        uninstall_string: String::new(),
        quiet_uninstall_string: String::new(),
        source: "HKLM64".into(),
        registry_key: format!(
            r"HKLM64\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{{{name}}}"
        ),
        estimated_size_kb: 0,
        install_date: String::new(),
        display_icon: String::new(),
    }
}

fn file_item(path: &str) -> CleanupItem {
    CleanupItem {
        path: path.into(),
        kind: ItemKind::Dir,
        score: 90,
        confidence: Confidence::Confirmed,
        risk: RiskLevel::Low,
        reason: "install location".into(),
        evidence: vec![Evidence {
            code: "install_loc".into(),
            label: "Install location".into(),
            weight: 90,
            detail: String::new(),
        }],
        shared: false,
        service_bound: false,
        user_data: false,
        user_library: false,
        size_kb: None,
        size_capped: false,
        bucket: None,
    }
}

fn unreadable_inventory() -> inventory_test_support::Guard {
    inventory_test_support::use_source(|| {
        (vec![], ScanCompleteness::partial(1, vec!["HKCU".into()]))
    })
}

#[test]
fn pipeline_dry_run_backup_delete_restore() {
    let _host = unreadable_inventory();
    pipeline_fixture(false);
    assert_eq!(
        crate::apps::scan_install_registrations().1.status,
        ScanStatus::Partial
    );
}

#[test]
fn pipeline_retains_sources_when_ownership_is_lost_after_backup() {
    pipeline_fixture(true);
}

fn pipeline_fixture(lose_ownership: bool) {
    // Serialize with prune test: both mutate REMOVA_BACKUP_DIR.
    let _guard = crate::backup::lock_backup_env();
    let fixture = crate::test_support::TempDir::new("pipeline");
    // TEMP can include 8.3 aliases outside the profile component. The
    // positive case must use the real spelling throughout backup and restore.
    #[cfg(windows)]
    let root = PathBuf::from(crate::fsutil::long_path_form(fixture.path()).unwrap());
    #[cfg(not(windows))]
    let root = fixture.path();
    let library = root.join("Library");
    fs::create_dir(&library).unwrap();
    crate::safety::with_test_libraries(vec![library], || {
        crate::ignore::with_test_ignore_path(root.join("ignore.json"), || {
            exercise_pipeline(&root, lose_ownership);
        });
    });
}

fn exercise_pipeline(root: &std::path::Path, lose_ownership: bool) {
    let _seal_store = crate::path_seal::TestStore::new(root.join("seals"));
    let bak = root.join("Backup");
    fs::create_dir_all(&bak).unwrap();
    // Self-restoring, so a later test that installs its own override is not
    // silently repointed at this one.
    let _backup_env = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", &bak);
    let app_dir = root.join("FakeApp");
    fs::create_dir_all(app_dir.join("bin")).unwrap();
    // Avoid a `.exe` name in %TEMP% —Defender can quarantine mid-test and flake backup.
    fs::write(app_dir.join("bin").join("app.bin"), b"fake-binary").unwrap();
    fs::write(app_dir.join("readme.txt"), b"hello remova").unwrap();
    let loc = app_dir.to_string_lossy().to_string();

    let app = fake_app("RemovaPipelineSmoke", &loc);
    let items = vec![file_item(&loc)];
    // Use the same isolated registration for preview, backup and disposition.
    // A fresh read must still observe changes injected after publication.
    let registered = app.clone();
    let _inventory = inventory_test_support::use_source(move || {
        (vec![registered.clone()], ScanCompleteness::complete())
    });

    // 1) Dry-run (app-aware policy gate): planned, nothing deleted
    let dry = run_cleanup_dry_for_app(&app, &items);
    assert!(dry.dry_run);
    assert_eq!(dry.deleted_planned, 1, "{dry:?}");
    assert_eq!(dry.skipped, 0);
    assert!(app_dir.exists(), "dry-run must not delete");
    assert_eq!(fs::read_dir(&bak).unwrap().count(), 0);

    // 2) Full cleanup with backup (skip official uninstaller —no uninstall string)
    let mut missing = None;
    let report = crate::executor::run_full_cleanup_before_delete(
        &app,
        &items,
        &FullCleanupOptions {
            batch_stamp: None,
            vendor_review: None,
            dry_run: false,
            skip_official_uninstall: true,
            backup_enabled: true,
            restore_point: false,
            cleanup_source: None,
            scope_revision: None,
            uninstall_review: None,
        },
        || {
            if lose_ownership {
                missing = Some(unreadable_inventory());
            }
        },
    );
    assert!(!report.aborted, "cleanup aborted: {:?}", report.errors);
    assert_eq!(report.failed, 0);
    assert!(report.backup_verified, "{report:?}");
    assert_eq!(report.item_details.len(), 1);
    assert_eq!(report.item_details[0].path, loc);
    assert!(
        !report.backup_dir.is_empty(),
        "backup_dir should be recorded"
    );

    let session = PathBuf::from(&report.backup_dir);
    assert_eq!(session.parent(), Some(bak.as_path()));
    assert_eq!(fs::read_dir(&bak).unwrap().count(), 1);
    assert!(
        session.is_dir(),
        "backup session missing: {}",
        report.backup_dir
    );
    if lose_ownership {
        assert!(missing.is_some());
        assert_eq!((report.deleted, report.delayed, report.skipped), (0, 0, 1));
        assert_eq!(
            report.item_details[0].message,
            crate::protection::tree::UNKNOWN
        );
        assert!(crate::path_seal::verified_seal(&session).is_ok());
    } else {
        assert_eq!(report.deleted, 1, "{report:?}");
        assert!(!app_dir.exists(), "dir should be deleted after cleanup");
        // 3) Restore from the recorded session
        let msgs = crate::restore::restore_session(&session).expect("restore failed");
        assert!(msgs.iter().any(|m| m.contains("restored")));
    }
    assert_eq!(
        fs::read(app_dir.join("bin/app.bin")).unwrap(),
        b"fake-binary"
    );
    assert_eq!(
        fs::read_to_string(app_dir.join("readme.txt")).unwrap(),
        "hello remova"
    );
}

#[test]
fn pipeline_skips_protected_and_shallow_paths() {
    let items = vec![
        CleanupItem {
            path: r"C:\".into(),
            kind: ItemKind::Dir,
            score: 90,
            confidence: Confidence::Confirmed,
            risk: RiskLevel::Low,
            reason: "t".into(),
            evidence: vec![],
            shared: false,
            service_bound: false,
            user_data: false,
            user_library: false,
            size_kb: None,
            size_capped: false,
            bucket: None,
        },
        CleanupItem {
            path: r"C:\Windows".into(),
            kind: ItemKind::Dir,
            score: 90,
            confidence: Confidence::Confirmed,
            risk: RiskLevel::Low,
            reason: "t".into(),
            evidence: vec![],
            shared: false,
            service_bound: false,
            user_data: false,
            user_library: false,
            size_kb: None,
            size_capped: false,
            bucket: None,
        },
    ];
    let dry = run_cleanup_dry("Protected", &items);
    assert_eq!(dry.deleted_planned, 0);
    assert_eq!(dry.skipped, 2);
}

#[test]
fn pipeline_empty_items_aborts() {
    let app = fake_app("Empty", r"C:\Program Files\NoSuchApp");
    let report = run_full_cleanup(
        &app,
        &[],
        &FullCleanupOptions {
            batch_stamp: None,
            vendor_review: None,
            dry_run: false,
            skip_official_uninstall: true,
            backup_enabled: false,
            restore_point: false,
            cleanup_source: None,
            scope_revision: None,
            uninstall_review: None,
        },
    );
    assert!(report.aborted);
    assert_eq!(report.deleted, 0);
}
