use super::*;
pub(super) fn app(name: &str) -> InstalledApp {
    InstalledApp {
        name: name.into(),
        version: "1".into(),
        publisher: "Publisher".into(),
        install_location: format!(r"C:\Apps\{name}"),
        uninstall_string: "unins.exe".into(),
        quiet_uninstall_string: String::new(),
        source: "HKLM64".into(),
        registry_key: format!(r"HKLM64\Uninstall\{name}"),
        estimated_size_kb: 0,
        install_date: String::new(),
        display_icon: String::new(),
    }
}
fn rows(input: &[InstalledApp]) -> Capture {
    capture(input, &IgnoreList::default())
}
#[test]
fn two_snapshots_separate_upgrade_move_new_and_missing() {
    let old = rows(&[app("Converter"), app("Editor")]);
    let mut update = app("Editor");
    update.version = "2".into();
    update.install_location = r"D:\Apps\Editor".into();
    let changes = differences(&old.entries, &rows(&[app("Assistant"), update]));
    assert_eq!(
        changes.iter().map(|c| c.kind).collect::<Vec<_>>(),
        [Kind::Changed, Kind::New, Kind::Missing]
    );
    assert!(changes[0].moved && changes[0].version_changed);
    assert!(!serde_json::to_string(&old.entries)
        .unwrap()
        .contains("unins.exe"));
}
#[test]
fn raw_conflicts_before_aliases() {
    let x = app("Editor");
    let mut y = x.clone();
    y.source = "HKLM32".into();
    y.registry_key = y.registry_key.replace("64", "32");
    let old = rows(&[x.clone(), y.clone()]);
    assert_eq!(old.entries.len(), 1);
    assert!(differences(&old.entries, &rows(&[y.clone(), x.clone()])).is_empty());
    assert!(differences(&old.entries, &rows(std::slice::from_ref(&y))).is_empty());
    y.registry_key.push_str("-other");
    let conflict = rows(&[x.clone(), y.clone()]);
    assert_eq!(conflict.entries.len(), 2);
    assert!(differences(&old.entries, &conflict)
        .iter()
        .all(|c| c.kind == Kind::Review));
    assert_eq!(differences(&old.entries, &rows(&[y]))[0].kind, Kind::Review);
    let mut lost = x.clone();
    lost.uninstall_string.clear();
    assert_eq!(
        differences(&old.entries, &rows(&[lost]))[0].kind,
        Kind::Information
    );
    let mut hidden = x.clone();
    hidden.name = "Private".into();
    hidden.registry_key.push('2');
    let current = capture(
        &[hidden, x],
        &IgnoreList {
            names: vec!["Private".into()],
            ..Default::default()
        },
    );
    let result = differences(&old.entries, &current);
    assert_eq!(result[0].kind, Kind::Review);
    assert!(!serde_json::to_string(&result).unwrap().contains("Private"));
}
#[test]
fn only_store_failure_permits_desktop_comparison() {
    assert!(comparable(&ScanCompleteness::partial(
        3,
        vec!["Store".into()]
    )));
    for root in DESKTOP {
        assert!(!comparable(&ScanCompleteness::partial(
            3,
            vec![root.into()]
        )));
    }
    assert!(!comparable(&ScanCompleteness::cancelled(3)));
    assert!(overlaps(r"C:\Foo", r"c:\foo\bar"));
    assert!(!overlaps(r"C:\Foo", r"c:\foo2"));
}
#[test]
fn compare_five_hundred() {
    let raw = (0..500)
        .map(|i| app(&format!("Item{i}")))
        .collect::<Vec<_>>();
    let before = rows(&raw);
    let after = rows(&raw);
    let mut times = Vec::new();
    for round in 0..31 {
        let start = std::time::Instant::now();
        assert!(differences(&before.entries, &after).is_empty());
        if round > 0 {
            times.push(start.elapsed().as_micros())
        }
    }
    times.sort();
    eprintln!(
        "500 rows 30 rounds us median={} p95={} max={}",
        times[14], times[28], times[29]
    );
}

#[test]
fn previous_location_filters_a_fresh_scan_without_arming_it() {
    use crate::scan_allow::{app_revision, ORPHAN_SCAN_KEY};
    let _guard = crate::scan_allow::test_lock();
    let dir = crate::test_support::TempDir::new("inventory_match");
    let root = dir.subdir("Program Files");
    let _roots = crate::orphans::use_test_roots(vec![root.clone()]);
    let standard = dir.subdir("Program Files/Converter");
    let few = dir.subdir("Program Files/Few");
    let nested = dir.subdir("Program Files/Vendor/Nested");
    let custom = dir.subdir("Other/Custom");
    for p in [&standard, &nested, &custom] {
        std::fs::write(p.join("helper.exe"), b"fixture").unwrap();
    }
    for f in ["a.json", "b.ini"] {
        std::fs::write(few.join(f), b"fixture").unwrap();
    }
    let previous = app_revision(ORPHAN_SCAN_KEY);
    let rules = IgnoreList::default();
    let mut scan = crate::orphans::review_candidates(&[], &rules, &ScanCompleteness::complete());
    assert_eq!(previous, app_revision(ORPHAN_SCAN_KEY));
    assert!(!scan.cleanup_allowed && scan.scope_revision.is_none());
    let mut old = Entry::from_app(&app("Converter"));
    for path in [&few, &nested, &custom, &root.join("Conver")] {
        old.location = path.display().to_string();
        assert_eq!(
            locator::candidate(&old, &rules, &scan),
            Err(locator::Location::NoMatch)
        );
    }
    for invalid in [
        format!(r#""{}"#, standard.display()),
        format!(r#"{}""#, standard.display()),
        format!(r#""""{}""""#, standard.display()),
        r"%ProgramFiles%\Converter".into(),
        r"%UNKNOWN_REMOVA_DIR%\Converter".into(),
    ] {
        old.location = invalid;
        assert_eq!(
            locator::candidate(&old, &rules, &scan),
            Err(locator::Location::NoMatch)
        );
    }
    old.location = format!(r#""{}""#, standard.display());
    assert_eq!(locator::candidate(&old, &rules, &scan), Ok(0));
    let mut live = app("Renamed");
    live.install_location = standard.join("Nested").display().to_string();
    assert!(occupied(&old, &[live.clone()]));
    old.location = standard.display().to_string();
    live.install_location = format!(r#""{}""#, live.install_location);
    assert!(occupied(&old, &[live]));
    assert!(matches!(locator::candidate(&old, &rules, &scan), Ok(0)));
    old.location = format!("{}/", old.location.replace('\\', "/").to_uppercase());
    assert_eq!(locator::candidate(&old, &rules, &scan), Ok(0));
    scan.items.push(scan.items[0].clone());
    assert_eq!(
        locator::candidate(&old, &rules, &scan),
        Err(locator::Location::Occupied)
    );
    scan.items.pop();
    assert!(occupied(&old, &[app("Converter")]));
    let mut owner = app("Reused");
    owner.install_location = format!("{}\\New", old.location);
    assert!(occupied(&old, &[owner]));
    scan.omitted = 1;
    assert_eq!(
        locator::candidate(&old, &rules, &scan),
        Err(locator::Location::Incomplete)
    );
    scan.omitted = 0;
    scan.items[0].shared = true;
    assert_eq!(
        locator::candidate(&old, &rules, &scan),
        Err(locator::Location::Occupied)
    );
    assert_eq!(previous, app_revision(ORPHAN_SCAN_KEY));
    assert_eq!(
        std::fs::read(standard.join("helper.exe")).unwrap(),
        b"fixture"
    );
    eprintln!("fixture coverage standard=1/1 few=0/1 nested=0/1 custom=0/1 correct=1/1");
}

#[test]
#[ignore = "read-only measurement of local registration sources"]
fn native_registration_time() {
    let start = Instant::now();
    let (raw, c) = apps::scan_install_registrations();
    eprintln!(
        "registration read {} rows, complete roots {}, failed roots {}, elapsed {:?}",
        raw.len(),
        c.roots_scanned,
        c.failed_roots.len(),
        start.elapsed()
    );
    assert!(comparable(&c));
}

#[test]
fn baseline_lifecycle_matches_only_present_scan_evidence() {
    check_baseline_location(false);
}

#[test]
fn quoted_registration_in_baseline_preserves_location_checks() {
    check_baseline_location(true);
}

fn check_baseline_location(quoted: bool) {
    use crate::apps::inventory_test_support::use_source;
    let _lock = crate::scan_allow::test_lock();
    let dir = crate::test_support::TempDir::new("comparison_workflow");
    let root = dir.subdir("Program Files");
    let _roots = crate::orphans::use_test_roots(vec![root]);
    let folder = dir.subdir("Program Files/Converter");
    std::fs::write(folder.join("helper.exe"), b"fixture").unwrap();
    let file = dir.join("private/inventory-baseline.v1.json");
    storage::TEST_FILE.with(|f| f.replace(Some(file.clone())));
    let rules = dir.join("ignore.json");
    let fresh = || ScanCompleteness {
        roots_scanned: 4,
        ..Default::default()
    };
    let mut first = app("Converter");
    first.install_location = if quoted {
        format!(r#""{}""#, folder.display())
    } else {
        folder.display().to_string()
    };
    let _source = use_source(move || (vec![first.clone(), app("Editor")], fresh()));
    ignore::with_test_ignore_path(rules.clone(), || {
        let start = compare().unwrap();
        assert_eq!(start.state, "first");
        assert!(!file.exists());
        change_file(&start.id, false).unwrap();
        let original = std::fs::read(&file).unwrap();
        assert!(change_file(&start.id, true).is_err());
        let _later = use_source(move || {
            let mut updated = app("Editor");
            updated.version = "2".into();
            (vec![updated, app("Assistant")], fresh())
        });
        let later = compare().unwrap();
        assert_eq!(later.state, "ready");
        assert_eq!(later.changes.len(), 3);
        let id = later
            .changes
            .iter()
            .position(|c| c.kind == Kind::Missing)
            .unwrap();
        assert!(matches!(
            associate(&later.id, id),
            Ok(Association::Match { .. })
        ));
        assert!(associate(&later.id, 0).is_err());
        let prepare = || match locator::run(scan_task::begin().unwrap(), || {
            associate(&later.id, id)
        })
        .unwrap()
        {
            Association::Match { candidate_id } => candidate_id,
            _ => panic!("expected a unique directory"),
        };
        use super::locator::{self, Location};
        use crate::scan_allow::{app_revision, ORPHAN_SCAN_KEY};
        let previous = app_revision(ORPHAN_SCAN_KEY);
        // A cancelled successor retires the old hint even if it never makes a match.
        let retired = prepare();
        let cancelled = scan_task::begin().unwrap();
        let interrupted = locator::run(cancelled, || {
            assert!(scan_task::cancel(cancelled).unwrap());
            Ok(Association::NoMatch)
        });
        assert_eq!(interrupted.unwrap_err(), "scan:cancelled");
        assert_eq!(
            locator::scan(Some(&retired), false).location,
            Some(Location::Stale)
        );
        let first = prepare();
        let late_worker = scan_task::begin().unwrap();
        let second = prepare();
        assert_eq!(
            locator::run(late_worker, || panic!("superseded worker")).unwrap_err(),
            "scan:cancelled"
        );
        locator::release(&first);
        assert_eq!(app_revision(ORPHAN_SCAN_KEY), previous);
        let scan = scan_task::run_scoped(scan_task::begin().unwrap(), "orphan", || {
            locator::scan(Some(&second), false)
        })
        .unwrap();
        assert_eq!(scan.location, Some(Location::Located { item_index: 0 }));
        assert!(scan.cleanup_allowed && scan.scope_revision.is_some());
        assert_eq!(app_revision(ORPHAN_SCAN_KEY), scan.scope_revision);
        let replay = locator::scan(Some(&second), false);
        assert!(replay.items.is_empty() && replay.scope_revision.is_none());
        assert_eq!(replay.location, Some(Location::Stale));
        let next = prepare();
        std::fs::rename(&folder, dir.join("original")).unwrap();
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("helper.exe"), b"fixture").unwrap();
        let changed = locator::scan(Some(&next), false);
        assert_eq!(changed.location, Some(Location::Stale));
        assert!(changed.items.is_empty() && !changed.cleanup_allowed);
        assert_eq!(app_revision(ORPHAN_SCAN_KEY), None);
        let ordinary = locator::scan(None, false);
        assert!(ordinary.location.is_none() && ordinary.cleanup_allowed);
        crate::scan_allow::retire_revision(ORPHAN_SCAN_KEY, scan.scope_revision.unwrap());
        assert_eq!(app_revision(ORPHAN_SCAN_KEY), ordinary.scope_revision);
        let expired = prepare();
        locator::expire_for_test();
        assert_eq!(
            locator::scan(Some(&expired), false).location,
            Some(Location::Stale)
        );
        let late = prepare();
        let mut reads = 0;
        {
            let _reinstall = use_source(move || {
                reads += 1;
                let mut apps = vec![app("Editor")];
                if reads >= 3 {
                    apps.push(app("Converter"));
                }
                (apps, fresh())
            });
            let stale = locator::scan(Some(&late), false);
            assert_eq!(stale.location, Some(Location::Occupied));
            assert!(stale.items.is_empty() && stale.scope_revision.is_none());
        }
        let after_close = prepare();
        let session = ACTIVE.lock().unwrap().take();
        assert!(matches!(
            locator::scan(Some(&after_close), false).location,
            Some(Location::Located { .. })
        ));
        *ACTIVE.lock().unwrap() = session;
        assert_eq!(
            std::fs::read(dir.join("original/helper.exe")).unwrap(),
            b"fixture"
        );
        for view in ["HKLM32", "HKLM64"] {
            for late in [false, true] {
                let mut moved = app("Converter");
                moved.source = view.into();
                moved.registry_key = format!(
                    r"{view}\Uninstall\{}",
                    if view == "HKLM32" {
                        "Converter"
                    } else {
                        "NewKey"
                    }
                );
                moved.install_location = dir.join("Other").display().to_string();
                let mut calls = 0;
                let _moved = use_source(move || {
                    calls += 1;
                    let mut rows = vec![app("Editor")];
                    if !late || calls > 1 {
                        rows.push(moved.clone());
                    }
                    (rows, fresh())
                });
                assert_eq!(associate(&later.id, id).unwrap(), Association::Occupied);
                assert_eq!(std::fs::read(&file).unwrap(), original);
                assert_eq!(
                    std::fs::read(folder.join("helper.exe")).unwrap(),
                    b"fixture"
                );
            }
        }
        drop(_later);
        assert_eq!(associate(&later.id, id).unwrap(), Association::Occupied);
        assert!(change_file(&later.id, false).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), original);
        std::fs::write(&rules, br#"{"names":["Converter"]}"#).unwrap();
        assert!(change_file(&later.id, true).is_err());
        let changed = compare().unwrap();
        assert_eq!(changed.state, "different");
        assert!(changed.changes.is_empty());
        change_file(&changed.id, true).unwrap();
        assert!(!file.exists());
        assert!(folder.join("helper.exe").exists());
    });
    storage::TEST_FILE.with(|f| f.replace(None));
}

#[test]
fn renamed_product_code_in_another_view_vetoes_missing_and_old_location() {
    let mut previous = app("Old");
    previous.registry_key = r"HKLM64\Uninstall\{0DECBE0C-422D-46B2-BBF6-190E11CB1FAB}".into();
    let baseline = rows(std::slice::from_ref(&previous)).entries;
    for name in ["Old x86", "新版程序"] {
        let mut current = app(name);
        current.source = "HKLM32".into();
        current.registry_key = previous.registry_key.replacen("64", "32", 1).to_lowercase();
        for hidden in [false, true] {
            if hidden {
                current.uninstall_string.clear();
            }
            let raw = std::slice::from_ref(&current);
            assert!(differences(&baseline, &rows(raw))
                .iter()
                .all(|c| c.kind == Kind::Review));
            assert!(!still_missing(
                &baseline[0],
                &baseline,
                raw,
                &IgnoreList::default()
            ));
        }
    }
    assert!(still_missing(
        &baseline[0],
        &baseline,
        &[app("Other")],
        &IgnoreList::default()
    ));
}

#[test]
fn live_msi_target_prevents_cross_view_misidentification() {
    let product = "{0DECBE0C-422D-46B2-BBF6-190E11CB1FAB}";
    let mut old = app("Old");
    old.registry_key = format!(r"HKLM64\Uninstall\{product}");
    let baseline = rows(&[old]).entries;
    for key in [
        format!("App{product}"),
        format!("{product}_is1"),
        "New".to_string(),
    ] {
        for name in ["New x86", "新版"] {
            let mut new = app(name);
            new.source = "HKLM32".into();
            new.registry_key = format!(r"HKLM32\Uninstall\{key}");
            new.install_location = r"D:\Moved".into();
            for quiet in [false, true] {
                new.uninstall_string = format!("helper.exe /log {product}");
                new.quiet_uninstall_string.clear();
                assert!(still_missing(
                    &baseline[0],
                    &baseline,
                    std::slice::from_ref(&new),
                    &IgnoreList::default()
                ));
                if quiet {
                    new.quiet_uninstall_string = format!("msiexec /x {product} /qn");
                } else {
                    new.uninstall_string = format!("MsiExec.exe /X{product}");
                }
                let raw = std::slice::from_ref(&new);
                assert!(differences(&baseline, &rows(raw))
                    .iter()
                    .all(|c| c.kind == Kind::Review));
                let mut rules = IgnoreList::default();
                assert!(!still_missing(&baseline[0], &baseline, raw, &rules));
                rules.names.push(name.into());
                assert!(!still_missing(&baseline[0], &baseline, raw, &rules));
            }
        }
    }
}

#[test]
fn active_product_evidence_vetoes_stale_association() {
    let a = "{11111111-1111-4111-8111-111111111111}";
    let b = "{22222222-2222-4222-8222-222222222222}";
    let mut old = app("Past");
    old.registry_key = format!(r"HKLM64\Uninstall\{a}");
    let baseline = rows(&[old]).entries;
    for key in ["New".to_string(), format!("Vendor{a}"), format!("{a}_is1")] {
        for source in ["HKCU", "HKLM32"] {
            for name in ["New", "New x86", "新版", "Other", "Older"] {
                let mut current = app(name);
                current.source = source.into();
                current.install_location = r"D:\Moved".into();
                current.registry_key = format!(r"{source}\Uninstall\{key}");
                for (command, occupied) in [
                    (format!("msiexec /X {a}"), true),
                    (format!("msiexec /I{a}"), true),
                    (format!("msiexec /fa {a}"), true),
                    (format!("msiexec /fvomus{a} /quiet"), true),
                    (format!("msiexec /f {a} /log {b}.log"), true),
                    (format!("msiexec /f {b} /log {a}.log"), false),
                    (format!("msiexec /uninstall {a} /qb-"), true),
                    (format!("msiexec /i {a} MSIPATCHREMOVE={b}"), true),
                    (format!("msiexec /package {b} /uninstall {a}"), false),
                    (a.to_owned(), true),
                    (format!("msiexec /x\"{a}\""), true),
                    (format!(r#"msiexec /l*v "{b}.log" /x {a}"#), true),
                    (format!("msiexec /x {b} /log {a}.log"), false),
                    (format!("helper.exe /x {a}"), false),
                ] {
                    for quiet in [false, true] {
                        current.uninstall_string = if quiet {
                            String::new()
                        } else {
                            command.clone()
                        };
                        current.quiet_uninstall_string = if quiet {
                            command.clone()
                        } else {
                            String::new()
                        };
                        let raw = std::slice::from_ref(&current);
                        for hidden in [false, true] {
                            let mut rules = IgnoreList::default();
                            if hidden {
                                rules.names.push(name.into());
                            }
                            assert_eq!(
                                still_missing(&baseline[0], &baseline, raw, &rules),
                                !occupied,
                                "{command} {key}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn registration_quotes_change_neither_inventory_movement_nor_the_owner() {
    let plain = app("Editor");
    let mut quoted = plain.clone();
    quoted.install_location = format!(r#""{}""#, plain.install_location);
    for (before, after) in [(&plain, &quoted), (&quoted, &plain)] {
        let baseline = rows(std::slice::from_ref(before));
        let current = rows(std::slice::from_ref(after));
        let changes = differences(&baseline.entries, &current);
        assert!(
            changes.is_empty(),
            "only quotes changed: {:?}",
            changes.iter().map(|c| c.kind).collect::<Vec<_>>()
        );
        let mut other = app("Other");
        other.install_location = after.install_location.clone();
        let rules = IgnoreList::default();
        assert!(occupied(&baseline.entries[0], std::slice::from_ref(&other)));
        assert!(!still_missing(
            &baseline.entries[0],
            &baseline.entries,
            std::slice::from_ref(&other),
            &rules
        ));
        let conflict = differences(&baseline.entries, &rows(&[other]));
        assert_eq!(conflict.len(), 2);
        assert!(conflict.iter().all(|change| change.kind == Kind::Review));
        let mut moved = after.clone();
        moved.install_location = r#""D:\Apps\Editor""#.into();
        let result = differences(&baseline.entries, &rows(&[moved]));
        assert_eq!(result.len(), 1);
        assert!(result[0].moved);
        let mut alias = after.clone();
        alias.source = "HKLM32".into();
        alias.registry_key = alias.registry_key.replace("64", "32");
        assert!(!duplicate_views(before, &alias));
        assert_eq!(rows(&[before.clone(), alias]).entries.len(), 1);
    }
}
