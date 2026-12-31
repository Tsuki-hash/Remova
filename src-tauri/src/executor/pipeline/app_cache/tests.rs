use super::*;
use crate::{
    apps::inventory_test_support as source,
    scan_contract::ScanCompleteness,
    test_support::{EnvVar, TempDir},
};
use std::{cell::RefCell, fs, rc::Rc};

const REV: &str = "1234567890abcdef1234567890abcdef12345678";

type Rows = Arc<Mutex<(Vec<InstalledApp>, ScanCompleteness)>>;
struct Sample {
    root: TempDir,
    app: InstalledApp,
    profile: PathBuf,
    context: Context,
    raw: Rows,
}

fn sample(chrome: bool, work: impl FnOnce(&Sample)) {
    let _env = backup::lock_backup_env();
    let root = TempDir::new("app-slim");
    backup::apply_private_acl(&root).unwrap();
    let _vault = EnvVar::set("REMOVA_BACKUP_DIR", root.subdir("vault"));
    let _store = crate::path_seal::TestStore::new(root.join("seals"));
    let _history = crate::history::use_history_dir(&root.subdir("history"));
    let install = root.subdir("program");
    let (name, publisher, exe) = if chrome {
        ("Google Chrome", "Google LLC", "chrome.exe")
    } else {
        (
            "Microsoft Visual Studio Code",
            "Microsoft Corporation",
            "Code.exe",
        )
    };
    let app = InstalledApp {
        name: name.into(),
        publisher: publisher.into(),
        version: "10.0".into(),
        source: "HKLM64".into(),
        registry_key: format!("HKLM64\\Fixture\\{exe}"),
        display_icon: String::new(),
        install_date: String::new(),
        estimated_size_kb: 0,
        install_location: install.display().to_string(),
        uninstall_string: "never.exe".into(),
        quiet_uninstall_string: String::new(),
    };
    fs::write(install.join(exe), b"synthetic program").unwrap();
    let context = Context {
        roaming: root.subdir("Roaming"),
        local: root.subdir("Local"),
        sid: crate::safe_copy::account().unwrap(),
        elevated: false,
    };
    let profile = if chrome {
        let data = root.subdir("Local/Google/Chrome/User Data");
        fs::write(data.join("Last Version"), b"10.0").unwrap();
        let text = install.join(exe).display().to_string();
        fs::write(
            data.join("Last Browser"),
            text.encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let default = root.subdir("Local/Google/Chrome/User Data/Default");
        fs::write(default.join("Preferences"), b"account").unwrap();
        default
    } else {
        let product = root.subdir("program/resources/app");
        fs::write(
            product.join("product.json"),
            format!(r#"{{"commit":"{REV}","applicationName":"code"}}"#),
        )
        .unwrap();
        let data = root.subdir("Roaming/Code");
        root.subdir("Roaming/Code/User");
        let compiled = root.subdir(&format!("Roaming/Code/CachedData/{REV}"));
        fs::write(compiled.join("0123456789abcdef.jsc"), b"compiled").unwrap();
        data
    };
    for path in ["Cache/Cache_Data", "Code Cache/js"] {
        let path = profile.join(path);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("index"), b"index").unwrap();
        fs::write(path.join("0123456789abcdef_0"), b"file").unwrap();
    }
    fs::write(profile.join("save.db"), b"personal").unwrap();
    let raw = Arc::new(Mutex::new((
        vec![app.clone()],
        ScanCompleteness::complete(),
    )));
    let rows = raw.clone();
    let _source = source::use_source(move || rows.lock().unwrap().clone());
    let rules = root.join("rules.json");
    let fixture = Sample {
        root,
        app,
        profile,
        context,
        raw,
    };
    crate::ignore::with_test_ignore_path(rules, || work(&fixture));
    assert_eq!(fs::read(install.join(exe)).unwrap(), b"synthetic program");
    assert_eq!(
        fs::read(fixture.profile.join("save.db")).unwrap(),
        b"personal"
    );
}
fn scan(s: &Sample) -> Plan {
    collect(&s.app, &s.context).unwrap()
}
fn decide(s: &Sample, backup: bool, count: usize) -> Decision {
    let plan = scan(s);
    let ids = plan
        .rows
        .iter()
        .filter(|r| r.reason.is_none())
        .take(count)
        .map(|r| r.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(ids.len(), count, "{:?}", plan.rows);
    plan.decide(ids, backup).unwrap()
}

#[test]
fn both_products_keep_unselected_roots_and_personal_files() {
    for chrome in [false, true] {
        for backup in [false, true] {
            sample(chrome, |s| {
                let selection = decide(s, backup, 1);
                let target = selection.rows[0].path.clone();
                let result =
                    execute(selection, &Task::default(), || Ok(s.context.clone())).unwrap();
                assert_eq!(result.rows[0].status, "done", "{:?}", result.rows);
                println!("cache control chrome={chrome} backup={backup} closed={} verified={} logical={}",result.rows[0].removed,result.rows[0].verified,result.rows[0].processed.logical_bytes);
                let processed = serde_json::to_value(&result.rows[0].processed).unwrap();
                let change = &processed["volume_changes"][0];
                assert!(change["before"]
                    .as_str()
                    .is_some_and(|v| v.parse::<u64>().is_ok()));
                assert!(change["after"]
                    .as_str()
                    .is_some_and(|v| v.parse::<u64>().is_ok()));
                assert!(change["end"].as_u64().unwrap() >= change["start"].as_u64().unwrap());
                assert!(processed["net_bytes"].is_null());
                assert_eq!(result.rows[0].removed, 3);
                assert_eq!(result.rows[0].backup.is_some(), backup);
                assert!(!target.exists());
                assert_eq!(
                    fs::read(s.profile.join("Code Cache/js/index")).unwrap(),
                    b"index"
                );
                assert!(s.profile.join("Cache").is_dir());
                assert!(result.rows[0].verified);
                if backup {
                    let saved = backup::backup_root().join(result.rows[0].backup.as_ref().unwrap());
                    let seal = crate::path_seal::verified_seal(&saved).unwrap();
                    assert!(seal.file_manifest_digest.is_some());
                }
            });
        }
    }
}

#[test]
fn refusal_after_a_scan_never_deletes_or_queues_the_replacement() {
    for backup in [false, true] {
        for cause in [
            "extra",
            "shared",
            "version",
            "partial",
            "reinstall",
            "root",
            "account",
            "backup",
        ] {
            if !backup && cause == "backup" {
                continue;
            }
            sample(false, |s| {
                let choice = decide(s, backup, 1);
                let path = choice.rows[0].path.clone();
                let mut context = s.context.clone();
                match cause {
                    "extra" => fs::write(path.join("notes.txt"), b"new").unwrap(),
                    "shared" | "version" => {
                        let mut second = s.app.clone();
                        second.registry_key.push('2');
                        if cause == "version" {
                            second.version = "11.0".into();
                        }
                        s.raw.lock().unwrap().0.push(second);
                    }
                    "partial" => {
                        s.raw.lock().unwrap().1 = ScanCompleteness::failed("denied".into())
                    }
                    "reinstall" => s.raw.lock().unwrap().0[0].version.push('2'),
                    "root" => {
                        fs::rename(&path, s.root.join("original")).unwrap();
                        fs::create_dir(&path).unwrap();
                        fs::write(path.join("index"), b"index").unwrap();
                    }
                    "account" => context.sid.push('2'),
                    _ => {
                        fs::remove_dir(backup::backup_root()).unwrap();
                        fs::write(backup::backup_root(), b"block").unwrap();
                    }
                }
                let calls = Rc::new(RefCell::new(Vec::new()));
                let observed = calls.clone();
                let result = fsutil::with_delete_observer(
                    move |p, done| {
                        if done {
                            observed.borrow_mut().push(p.to_owned())
                        }
                    },
                    || execute(choice, &Task::default(), || Ok(context.clone())),
                )
                .unwrap();
                println!("cache preflight cause={cause} backup={backup} status={} closed={} index_intact={}",result.rows[0].status,calls.borrow().len(),fs::read(path.join("index")).unwrap()==b"index");
                assert_ne!(result.rows[0].status, "done", "{cause}");
                assert_eq!(result.rows[0].removed, 0);
                assert!(calls.borrow().is_empty());
                assert_eq!(fs::read(path.join("index")).unwrap(), b"index");
                if cause == "extra" {
                    assert_eq!(fs::read(path.join("notes.txt")).unwrap(), b"new");
                }
                if cause == "root" {
                    assert_eq!(fs::read(s.root.join("original/index")).unwrap(), b"index");
                }
            });
        }
    }
}

#[test]
fn reject_foreign_selections_and_retain_non_cache_contents() {
    sample(false, |s| {
        for foreign in ["toolcache", "other", "../program", ""] {
            assert!(scan(s).decide(vec![foreign.into()], false).is_err());
        }
        let choice = decide(s, true, 1);
        assert!(!choice.matches("wrong", &choice.ids, true));
        assert!(!choice.matches(&choice.token, &choice.ids, false));
        assert!(!choice.matches(&choice.token, &["wrong".into()], true));
        assert!(choice.matches(&choice.token, &choice.ids, true));
        for extra in ["profile.db", "personal.txt", "keep.sav"] {
            let p = s.profile.join("Cache/Cache_Data").join(extra);
            fs::write(&p, b"preserve").unwrap();
            let scan = scan(s);
            let row = scan
                .rows
                .iter()
                .find(|r| r.path == p.parent().unwrap())
                .unwrap();
            assert!(row.reason.is_some());
            fs::remove_file(p).unwrap();
        }
    });
}

#[test]
fn a_committed_root_finishes_and_a_stop_never_advances_to_the_next_root() {
    for backup in [false, true] {
        for point in ["before", "during", "between", "partial", "last"] {
            sample(true, |s| {
                let decision = decide(s, backup, 2);
                let first = decision.rows[0].path.clone();
                let last = decision.rows[1].path.clone();
                let task = Arc::new(Task::default());
                if point == "before" {
                    assert!(task.stop());
                }
                let worker = task.clone();
                let rows = s.raw.clone();
                let mut count = 0;
                let members = Rc::new(RefCell::new(Vec::new()));
                let observed = members.clone();
                let reads = crate::space_meter::Volumes::test_reads();
                let outcome = fsutil::with_delete_observer(
                    move |path, removed| {
                        if !removed {
                            return;
                        }
                        observed.borrow_mut().push(path.to_owned());
                        count += 1;
                        if count == 1 && point == "during" {
                            assert!(worker.stop());
                        }
                        if count == 3 && point == "between" {
                            assert!(worker.stop())
                        }
                        if count == 1 && point == "partial" {
                            rows.lock().unwrap().1 = ScanCompleteness::failed("changed".into());
                        }
                        if count == 4 && point == "last" {
                            assert!(!worker.stop());
                        }
                    },
                    || execute(decision, &task, || Ok(s.context.clone())),
                )
                .unwrap();
                assert_eq!(
                    outcome.rows[0].removed,
                    match point {
                        "before" => 0,
                        "partial" => 1,
                        _ => 3,
                    },
                    "{point} {:?}",
                    outcome.rows
                );
                println!(
                    "cache stop backup={backup} point={point} rows={:?}",
                    outcome
                        .rows
                        .iter()
                        .map(|r| (r.status, r.removed, r.verified, r.backup.is_some()))
                        .collect::<Vec<_>>()
                );
                let started = outcome
                    .rows
                    .iter()
                    .filter(|r| r.status != "stopped")
                    .count();
                assert_eq!(
                    crate::space_meter::Volumes::test_reads() - reads,
                    2 * started,
                    "{point}"
                );
                for row in &outcome.rows {
                    if row.status == "stopped" {
                        assert!(row.processed.volume_changes.is_empty(), "{point}");
                    }
                    if row.status == "done" {
                        assert_eq!(row.processed.volume_changes.len(), 1);
                    }
                }
                assert_eq!(first.exists(), matches!(point, "before" | "partial"));
                assert_eq!(outcome.rows[0].verified, point != "before");
                assert_eq!(outcome.rows[1].removed, if point == "last" { 3 } else { 0 });
                assert_eq!(last.exists(), point != "last");
                let history = crate::history::load_with_status(10).unwrap().entries;
                let partial: Vec<_> = history
                    .iter()
                    .map(|entry| serde_json::to_value(entry).unwrap())
                    .filter(|entry| entry.get("partial_cache").is_some())
                    .collect();
                if point == "partial" {
                    assert_eq!(outcome.rows[0].status, "partial");
                    assert_eq!(partial.len(), 1);
                    assert_eq!(partial[0]["deleted"], 0);
                    assert_eq!(partial[0]["failed"], 1);
                    assert_eq!(partial[0]["partial_cache"]["removed"], 1);
                    assert_eq!(partial[0]["partial_cache"]["reason"], "changed");
                    let closed = members.borrow();
                    assert_eq!(closed.len(), 1);
                    let paths = [
                        (first.join("index"), &b"index"[..]),
                        (first.join("0123456789abcdef_0"), &b"file"[..]),
                    ];
                    assert!(paths.iter().any(|(p, _)| p == &closed[0]));
                    for (p, bytes) in paths {
                        if closed[0] == p {
                            assert_eq!(
                                fs::metadata(&p).unwrap_err().kind(),
                                std::io::ErrorKind::NotFound
                            );
                            assert_eq!(
                                outcome.rows[0].processed.logical_bytes,
                                bytes.len().to_string()
                            );
                        } else {
                            assert_eq!(fs::read(&p).unwrap(), bytes);
                        }
                    }
                    assert_eq!(fs::read(last.join("index")).unwrap(), b"index");
                    assert_eq!(fs::read(last.join("0123456789abcdef_0")).unwrap(), b"file");
                    println!(
                        "partial backup={backup} removed={:?} retained=1 second_selected_root_retained=2",
                        closed[0].file_name().unwrap()
                    );
                }
                if point != "partial" {
                    assert!(partial.is_empty());
                }
                if matches!(point, "during" | "between") {
                    assert_eq!(outcome.rows[1].status, "stopped");
                }
            });
        }
    }
}

#[test]
fn shared_profile_keeps_common_data_and_revalidates_the_build_specific_root() {
    for changed in [false, true] {
        sample(false, |s| {
            let second = s.root.subdir("other/resources/app");
            let product = second.join("product.json");
            let update = |commit: &str| {
                fs::write(
                    &product,
                    format!(r#"{{"commit":"{commit}","applicationName":"code"}}"#),
                )
                .unwrap()
            };
            update(&"a".repeat(40));
            let mut other = s.app.clone();
            other.registry_key.push('2');
            other.install_location = s.root.join("other").display().to_string();
            fs::write(s.root.join("other/Code.exe"), b"other").unwrap();
            s.raw.lock().unwrap().0.push(other);
            let shared = s.profile.join("Cache/Cache_Data/index");
            let member = s
                .profile
                .join("CachedData")
                .join(REV)
                .join("0123456789abcdef.jsc");
            fs::OpenOptions::new()
                .write(true)
                .open(&shared)
                .unwrap()
                .set_len(2 << 30)
                .unwrap();
            fs::OpenOptions::new()
                .write(true)
                .open(&member)
                .unwrap()
                .set_len(1 << 30)
                .unwrap();
            let plan = scan(s);
            assert_eq!(
                plan.rows
                    .iter()
                    .filter(|r| r.reason == Some("shared"))
                    .count(),
                2
            );
            let selected = plan.rows.iter().find(|r| r.reason.is_none()).unwrap();
            assert_eq!(selected.bytes, (1u64 << 30).to_string());
            let choice = decide(s, false, 1);
            if changed {
                update(REV)
            }
            let report = execute(choice, &Task::default(), || Ok(s.context.clone())).unwrap();
            assert_eq!(
                report.rows[0].removed,
                if changed { 0 } else { 2 },
                "{:?}",
                report.rows
            );
            assert_eq!(member.exists(), changed);
            assert_eq!(fs::metadata(shared).unwrap().len(), 2 << 30);
            assert!(s.profile.join("CachedData").is_dir());
        })
    }
}

#[test]
fn request_does_not_accept_authority_from_other_tools() {
    for key in ["uninstall", "registry", "path", "force", "reboot", "scope"] {
        let mut payload = serde_json::json!({"token":"a","selected":["b"],"backup":true});
        payload[key] = true.into();
        assert!(serde_json::from_value::<Request>(payload).is_err());
    }
    sample(true, |s| {
        assert!(
            toolcache::app_cache_item(&s.profile.join("Cache/Cache_Data"), RuleMode::KeepOnly)
                .is_none()
        );
        let mut choice = decide(s, false, 1);
        choice.plan.created -= TTL;
        assert!(!choice.matches(&choice.token, &choice.ids, false));
        let duplicate = scan(s);
        let id = duplicate.rows[0].id.clone();
        assert!(duplicate.decide(vec![id.clone(), id], true).is_err());
        let mut hkcu = s.app.clone();
        hkcu.source = "HKCU".to_string();
        s.raw.lock().unwrap().0 = vec![hkcu.clone()];
        let mut elevated = s.context.clone();
        elevated.elevated = true;
        assert!(collect(&hkcu, &elevated).is_err());
    });
}

#[test]
fn hard_linked_member_is_never_selectable() {
    sample(false, |s| {
        let extra = s.profile.join("Cache/Cache_Data/0123456789abcdef_1");
        fs::hard_link(s.profile.join("save.db"), &extra).unwrap();
        let p = scan(s);
        assert!(p.rows[0].reason.is_some());
        assert!(p.rows[1].reason.is_none());
        let id = p.rows[0].id.clone();
        assert!(p.decide(vec![id], false).is_err());
    });
}

#[test]
fn lock_keeps_original_and_only_a_new_scan_can_retry() {
    // The last lock report belongs to the whole process, including after
    // the writer releases CLEANUP_LOCK and before the next diagnosis.
    crate::test_support::isolated(check_lock_keeps_original_and_only_a_new_scan_can_retry);
}

#[cfg(windows)]
fn check_lock_keeps_original_and_only_a_new_scan_can_retry() {
    use std::os::windows::fs::OpenOptionsExt;
    for backup in [false, true] {
        sample(true, |s| {
            let request = decide(s, backup, 1);
            let name = request.rows[0].path.join("index");
            let holder = fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&name)
                .unwrap();
            let report = execute(request, &Task::default(), || Ok(s.context.clone())).unwrap();
            assert_eq!(report.rows[0].removed, 0);
            assert_eq!(report.rows[0].status, "locked", "{:?}", report.rows);
            let target = name.parent().unwrap().to_str().unwrap();
            let readers = crate::locks::diagnose_locked_path(target).unwrap();
            assert!(
                readers.iter().any(|p| p.pid == std::process::id()),
                "{readers:?}"
            );
            drop(holder);
            assert_eq!(fs::read(&name).unwrap(), b"index");
            let retry = execute(decide(s, backup, 1), &Task::default(), || {
                Ok(s.context.clone())
            })
            .unwrap();
            assert_eq!(retry.rows[0].status, "done");
        })
    }
}

#[test]
fn long_cache_warnings_preserve_the_affected_folder() {
    let long = PathBuf::from(r"C:\Test")
        .join("软".repeat(130))
        .join("blocked-cache");
    let reason = crate::scanner::unreadable_root_code(&long);
    let label = reason.strip_prefix("unreadable_root:").unwrap();
    assert!(
        label.chars().count() <= 120 && label.starts_with("C:") && label.ends_with("blocked-cache")
    );
}

#[test]
#[ignore = "serial capacity sample with thousands of temporary cache members"]
fn over_budget_root_cannot_expand_or_prevent_an_independent_cleanup() {
    sample(false, |s| {
        let base = s.profile.join("Cache/Cache_Data");
        for n in 3..=8193 {
            fs::write(base.join(format!("{n:016x}_0")), b"x").unwrap();
            if n < 8191 {
                continue;
            }
            let start = Instant::now();
            let plan = scan(s);
            let duration = start.elapsed();
            let large = &plan.rows[0];
            let normal = &plan.rows[1];
            println!(
                "cache entries={n} elapsed_us={} status={:?} verified_bytes={} other={:?}",
                duration.as_micros(),
                large.reason,
                large.bytes,
                normal.reason
            );
            assert_eq!(normal.reason, None);
            if n == 8193 {
                assert!(large.reason.is_some());
                let id = normal.id.clone();
                let decision = plan.decide(vec![id], true).unwrap();
                let start = Instant::now();
                let report = execute(decision, &Task::default(), || Ok(s.context.clone())).unwrap();
                assert_eq!(report.rows[0].removed, 3);
                assert!(report.rows[0].verified && report.rows[0].backup.is_some());
                assert_eq!(fs::read_dir(&base).unwrap().count(), 8193);
                println!(
                    "bounded independent backup and cleanup elapsed_us={} removed=3 remaining=8193",
                    start.elapsed().as_micros()
                );
            }
        }
    })
}

#[test]
fn a_real_backup_of_one_root_cannot_authorize_removal_of_another() {
    sample(false, |s| {
        let selected = decide(s, true, 1);
        let saved = execute(selected, &Task::default(), || Ok(s.context.clone())).unwrap();
        let row = &saved.rows[0];
        assert_eq!(row.status, "done");
        let session = backup::backup_root().join(row.backup.as_ref().unwrap());
        let next = decide(s, true, 1);
        let path = &next.rows[0].path;
        assert_eq!(path, &s.profile.join("Code Cache/js"));
        let tree = &next.plan.trees[path.to_str().unwrap()];
        let item = approved(&s.app, path, &next.plan.proof.rules).unwrap();
        let receipt = BackupReceipt::capture(&[item])
            .unwrap()
            .authenticate(&session)
            .unwrap();
        let mut attempts = 0;
        let mut removed = Vec::new();
        let result = receipt.delete_recording(
            path,
            None,
            true,
            Some(tree),
            || {
                attempts += 1;
                Ok(())
            },
            Some(&mut |p| removed.push(p.to_owned())),
        );
        assert!(matches!(result, Err(FilesystemDeleteError::Unverified(_))));
        assert_eq!(attempts, 0);
        assert!(removed.is_empty());
        assert_eq!(fs::read(path.join("index")).unwrap(), b"index");
        assert_eq!(fs::read(path.join("0123456789abcdef_0")).unwrap(), b"file");
        println!(
            "backup first=done second=unverified calls={attempts} removed={} original=unchanged",
            removed.len()
        );
    });
}

#[test]
fn unlocking_never_reuses_a_confirmation_after_a_new_consumer_appears() {
    use std::os::windows::fs::OpenOptionsExt;
    for backup in [false, true] {
        sample(false, |s| {
            let request = decide(s, backup, 1);
            let old = request.ids.clone();
            let path = request.rows[0].path.clone();
            let name = path.join("index");
            let guard = fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&name)
                .unwrap();
            let blocked = execute(request, &Task::default(), || Ok(s.context.clone())).unwrap();
            assert_eq!(blocked.rows[0].status, "locked");
            assert_eq!(blocked.rows[0].removed, 0);
            drop(guard);
            let mut other = s.app.clone();
            other.registry_key.push('2');
            other.version = "11.0".to_owned();
            s.raw.lock().unwrap().0.push(other);
            let shared = scan(s);
            let row = shared.rows.iter().find(|row| row.path == path).unwrap();
            assert_eq!(row.reason, Some("shared"));
            let new_id = row.id.clone();
            assert!(shared.decide(vec![new_id], backup).is_err());
            assert!(scan(s).decide(old, backup).is_err());
            assert_eq!(fs::read(&name).unwrap(), b"index");
            s.raw.lock().unwrap().0.pop();
            let fresh = decide(s, backup, 1);
            assert_eq!(fresh.rows[0].path, path);
            let success = execute(fresh, &Task::default(), || Ok(s.context.clone())).unwrap();
            assert_eq!(success.rows[0].status, "done");
            assert!(success.rows[0].verified);
            assert_eq!(success.rows[0].backup.is_some(), backup);
            assert!(!path.exists());
            println!("unlock backup={backup} locked=0 shared=0 old_grant=rejected fresh={} verified=true",success.rows[0].removed);
        });
    }
}

#[test]
fn shared_build_is_case_insensitive_and_competitor_pins_revalidate_contents() {
    sample(false, |s| {
        let root = s.root.subdir("other/resources/app");
        let marker = root.join("product.json");
        let mut other = s.app.clone();
        other.registry_key.push('2');
        other.install_location = s.root.join("other").display().to_string();
        fs::write(s.root.join("other/Code.exe"), b"editor").unwrap();
        s.raw.lock().unwrap().0.push(other);
        let change = |id: &str| {
            fs::write(
                &marker,
                format!(r#"{{"commit":"{id}","applicationName":"code"}}"#),
            )
            .unwrap()
        };
        change(&"b".repeat(40));
        let plan = scan(s);
        assert!(plan.proof.pin().is_ok());
        change(&REV.to_ascii_uppercase());
        let shared = scan(s);
        assert!(
            shared.rows.iter().all(|r| r.reason == Some("shared")),
            "{:?}",
            shared.rows
        );
        assert!(plan.proof.pin().is_err());
        for backup in [false, true] {
            let plan = scan(s);
            let id = plan
                .rows
                .iter()
                .find(|r| r.kind == "compiled")
                .unwrap()
                .id
                .clone();
            assert!(plan.decide(vec![id], backup).is_err());
        }
        let file = s
            .profile
            .join("CachedData")
            .join(REV)
            .join("0123456789abcdef.jsc");
        assert_eq!(fs::read(file).unwrap(), b"compiled");
    })
}

#[test]
fn pin_denies_in_place_marker_changes_and_late_portable_switches() {
    for (chrome, relative) in [
        (false, "program/resources/app/product.json"),
        (false, "program/data"),
        (true, "Local/Google/Chrome/User Data/Last Version"),
        (true, "Local/Google/Chrome/User Data/Last Browser"),
    ] {
        sample(chrome, |s| {
            let plan = scan(s);
            let marker = s.root.join(relative);
            let pins = plan.proof.pin().unwrap();
            if marker.exists() {
                assert!(fs::OpenOptions::new().write(true).open(&marker).is_err());
            }
            drop(pins);
            fs::write(&marker, b"changed").unwrap();
            assert!(plan.proof.pin().is_err(), "{relative}");
        })
    }
}

#[test]
fn claim_binds_the_original_selection_once_before_any_file_operation() {
    for backup in [true, false] {
        for change in ["token", "selection", "backup", "deadline", "none"] {
            sample(false, |s| {
                let mut decision = decide(s, backup, 1);
                let path = decision.rows[0].path.clone();
                let mut request = Request {
                    token: decision.token.clone(),
                    selected: decision.ids.clone(),
                    backup,
                };
                match change {
                    "token" => request.token.push('!'),
                    "selection" => request.selected[0].push('!'),
                    "backup" => request.backup = !backup,
                    "deadline" => decision.plan.created -= TTL,
                    _ => {}
                }
                let mut state = Slots {
                    decision: Some(decision),
                    ..Default::default()
                };
                let task = Arc::new(Task::default());
                let work = state.claim(&request, &task);
                assert_eq!(work.is_ok(), change == "none");
                assert!(state.claim(&request, &task).is_err());
                let count = Rc::new(RefCell::new(Vec::new()));
                let calls = count.clone();
                fsutil::with_delete_observer(
                    move |p, done| {
                        if done {
                            calls.borrow_mut().push(p.to_owned())
                        }
                    },
                    || {
                        if let Ok(d) = work {
                            let result = execute(d, &task, || Ok(s.context.clone())).unwrap();
                            assert_eq!(result.rows[0].status, "done");
                            assert_eq!(result.rows[0].backup.is_some(), backup);
                            assert!(result.rows[0].verified);
                            if let Some(session) = &result.rows[0].backup {
                                let dir = backup::backup_root().join(session);
                                assert!(crate::path_seal::verified_seal(&dir).is_ok());
                            }
                        }
                    },
                );
                assert_eq!(count.borrow().len(), if change == "none" { 3 } else { 0 });
                if change == "none" {
                    assert_eq!(count.borrow().last(), Some(&path));
                    assert!(!path.exists());
                } else {
                    assert_eq!(fs::read(path.join("index")).unwrap(), b"index");
                    assert_eq!(fs::read(path.join("0123456789abcdef_0")).unwrap(), b"file");
                    assert_eq!(fs::read_dir(backup::backup_root()).unwrap().count(), 0);
                }
                assert_eq!(
                    fs::read(s.profile.join("Code Cache/js/index")).unwrap(),
                    b"index"
                );
                println!(
                    "claim backup={backup} change={change} closed={}",
                    count.borrow().len()
                );
            })
        }
    }
}

#[test]
fn backup_failure_keeps_its_root_and_only_an_independently_backed_root_can_run() {
    sample(true, |s| {
        let choice = decide(s, true, 2);
        let blocked = choice.rows[0].path.clone();
        let eligible = choice.rows[1].path.clone();
        let vault = backup::backup_root();
        assert_eq!(vault, s.root.join("vault"));
        fs::remove_dir(&vault).unwrap();
        fs::write(&vault, b"unavailable").unwrap();
        let calls = Rc::new(RefCell::new(Vec::new()));
        let observed = calls.clone();
        let checks = std::cell::Cell::new(0);
        let result = fsutil::with_delete_observer(
            move |p, done| {
                if done {
                    observed.borrow_mut().push(p.to_owned())
                }
            },
            || {
                execute(choice, &Task::default(), || {
                    checks.set(checks.get() + 1);
                    if checks.get() == 3 {
                        fs::remove_file(&vault).unwrap();
                        fs::create_dir(&vault).unwrap();
                    }
                    Ok(s.context.clone())
                })
            },
        )
        .unwrap();
        assert_eq!(result.rows[0].status, "backup", "{:?}", result.rows);
        assert_eq!(result.rows[0].removed, 0);
        assert_eq!(fs::read(blocked.join("index")).unwrap(), b"index");
        assert_eq!(
            fs::read(blocked.join("0123456789abcdef_0")).unwrap(),
            b"file"
        );
        assert_eq!(result.rows[1].status, "done");
        assert!(result.rows[1].verified);
        assert!(!eligible.exists());
        assert_eq!(calls.borrow().len(), 3);
        assert!(calls.borrow().iter().all(|p| p.starts_with(&eligible)));
        let session = vault.join(result.rows[1].backup.as_ref().unwrap());
        assert!(crate::path_seal::verified_seal(&session).is_ok());
        println!("vault unavailable for first root: removed=0 retained=2; second root sealed=true closed=3");
    });
}

#[test]
fn a_replaced_editor_user_directory_invalidates_the_reviewed_profile() {
    for backup in [false, true] {
        sample(false, |s| {
            let request = decide(s, backup, 1);
            let selected = request.rows[0].path.clone();
            let user = s.profile.join("User");
            fs::rename(&user, s.root.join("previous-user")).unwrap();
            fs::create_dir(&user).unwrap();
            let result = execute(request, &Task::default(), || Ok(s.context.clone())).unwrap();
            assert_eq!(result.rows[0].removed, 0, "{:?}", result.rows);
            assert!(result.rows[0].backup.is_none());
            assert_eq!(fs::read(selected.join("index")).unwrap(), b"index");
            let fresh = execute(decide(s, backup, 1), &Task::default(), || {
                Ok(s.context.clone())
            })
            .unwrap();
            assert_eq!(fresh.rows[0].removed, 3);
        });
    }
}

#[test]
fn each_cache_removal_requires_current_private_directory_grants() {
    for (chrome, change_user) in [(true, false), (false, false), (false, true)] {
        for backup in [false, true] {
            for after in [0, 1] {
                sample(chrome, |s| {
                    let request = decide(s, backup, 1);
                    let selected = request.rows[0].path.clone();
                    let change = if change_user {
                        s.profile.join("User")
                    } else {
                        selected.clone()
                    };
                    let path = change.clone();
                    let hit = Rc::new(std::cell::Cell::new(false));
                    let mutated = hit.clone();
                    let mut closed = 0;
                    let result = fsutil::with_delete_observer(
                        move |_, done| {
                            if done {
                                closed += 1;
                            }
                            if closed == after && !mutated.replace(true) {
                                let output = std::process::Command::new(crate::regops::sys_tool(
                                    "icacls.exe",
                                ))
                                .arg(&path)
                                .args(["/grant", "*S-1-5-32-545:(RX)"])
                                .output()
                                .unwrap();
                                assert!(output.status.success(), "{output:?}");
                            }
                        },
                        || execute(request, &Task::default(), || Ok(s.context.clone())),
                    )
                    .unwrap();
                    assert!(hit.get());
                    let r = &result.rows[0];
                    assert_eq!(
                        r.removed, after,
                        "chrome={chrome} user={change_user} backup={backup} {r:?}"
                    );
                    assert_eq!(r.status, if after == 0 { "changed" } else { "partial" });
                    assert_eq!(r.backup.is_some(), backup);
                    assert!(crate::safe_copy::private_directory(&change, &s.context.sid).is_err());
                    assert_eq!(fs::read_dir(&selected).unwrap().count(), 2 - after);
                    assert_eq!(
                        fs::read(s.profile.join("Code Cache/js/index")).unwrap(),
                        b"index"
                    );
                });
            }
        }
    }
}

#[test]
fn cancellation_observed_inside_a_root_check_is_not_a_stale_registration() {
    for backup in [false, true] {
        sample(true, |s| {
            let request = decide(s, backup, 2);
            let selected = request
                .rows
                .iter()
                .map(|row| row.path.clone())
                .collect::<Vec<_>>();
            let task = Task::default();
            let stopped = std::cell::Cell::new(false);
            let result = execute(request, &task, || {
                if !stopped.replace(true) {
                    assert!(task.stop());
                }
                Ok(s.context.clone())
            })
            .unwrap();
            assert!(stopped.get());
            assert_eq!(fs::read_dir(backup::backup_root()).unwrap().count(), 0);
            assert!(serde_json::to_value(&result).unwrap()["rows"]
                .as_array()
                .unwrap()
                .iter()
                .all(|row| row.get("unverified_backup").is_none()));
            assert!(
                result
                    .rows
                    .iter()
                    .all(|r| r.status == "stopped" && r.removed == 0 && r.backup.is_none()),
                "{:?}",
                result.rows
            );
            assert!(crate::history::load_with_status(10)
                .unwrap()
                .entries
                .is_empty());
            for path in selected {
                assert_eq!(fs::read(path.join("index")).unwrap(), b"index");
            }
        });
    }
}

#[test]
fn new_profile_consumers_are_checked_again_under_pinned_parents() {
    for change in ["portable", "new_user", "empty", "none"] {
        sample(false, |s| {
            let request = decide(s, false, 1);
            let root = s.root.path().to_owned();
            let profile = s.profile.clone();
            let path = request.rows[0].path.clone();
            let mut once = false;
            let result = fsutil::with_delete_observer(
                move |_, done| {
                    if !done && !once {
                        once = true;
                        match change {
                            "portable" => fs::create_dir(root.join("program/data")).unwrap(),
                            "new_user" => {
                                fs::create_dir_all(profile.join("User/profiles/other")).unwrap()
                            }
                            "empty" => fs::create_dir_all(profile.join("User/profiles")).unwrap(),
                            _ => {}
                        }
                    }
                },
                || execute(request, &Task::default(), || Ok(s.context.clone())),
            )
            .unwrap();
            let denied = matches!(change, "portable" | "new_user");
            assert_eq!(
                result.rows[0].removed,
                if denied { 0 } else { 3 },
                "{change} {:?}",
                result.rows
            );
            assert_eq!(path.exists(), denied);
        });
    }
}

#[test]
fn a_late_stop_preserves_an_independent_account_failure() {
    sample(false, |s| {
        let request = decide(s, false, 2);
        let task = Task::default();
        let result = execute(request, &task, || {
            assert!(task.stop());
            Err("account unreadable".into())
        })
        .unwrap();
        assert_eq!(result.rows[0].status, "changed");
        assert_eq!(result.rows[1].status, "stopped");
        assert_eq!(
            crate::history::load_with_status(10).unwrap().entries.len(),
            1
        );
        assert!(result.rows.iter().all(|r| r.removed == 0));
    });
}

#[test]
fn cache_backup_history_tracks_publication_separately_from_authentication() {
    for mode in [
        "stop",
        "error",
        "error_and_stop",
        "history_error",
        "after_auth",
        "normal",
    ] {
        sample(true, |s| {
            let request = decide(s, true, 2);
            let paths = request
                .rows
                .iter()
                .map(|r| r.path.clone())
                .collect::<Vec<_>>();
            let task = Arc::new(Task::default());
            let worker = task.clone();
            let stop = matches!(
                mode,
                "stop" | "error_and_stop" | "history_error" | "after_auth"
            );
            let fail = matches!(mode, "error" | "error_and_stop");
            let log_blocker = s.root.join("history/Remova");
            if mode == "history_error" {
                fs::write(&log_blocker, b"unavailable").unwrap();
            }
            let after_auth = Rc::new(std::cell::Cell::new(false));
            let marker = after_auth.clone();
            crate::test_support::io_failure::on("authenticate", move || {
                if mode == "after_auth" {
                    marker.set(true);
                } else if stop {
                    assert!(worker.stop());
                }
                if fail {
                    return Err(std::io::Error::other("metadata unavailable"));
                }
                Ok(())
            });
            let closed = Rc::new(RefCell::new(Vec::new()));
            let observer = closed.clone();
            let result = fsutil::with_delete_observer(
                move |p, done| {
                    if done {
                        observer.borrow_mut().push(p.to_owned());
                    }
                },
                || {
                    execute(request, &task, || {
                        if after_auth.replace(false) {
                            assert!(task.stop());
                        }
                        Ok(s.context.clone())
                    })
                },
            )
            .unwrap();
            let vault = backup::backup_root();
            let sessions = fs::read_dir(&vault)
                .unwrap()
                .map(|e| e.unwrap().path())
                .collect::<Vec<_>>();
            assert_eq!(sessions.len(), if stop { 1 } else { 2 });
            for session in &sessions {
                assert!(crate::path_seal::verified_seal(session).is_ok());
                assert!(session.join("files/path_map.json").is_file());
            }
            let entries = if mode == "history_error" {
                assert_eq!(fs::read(&log_blocker).unwrap(), b"unavailable");
                vec![]
            } else {
                crate::history::load_with_status(10).unwrap().entries
            };
            assert_eq!(result.rows.len(), 2);
            let first = &result.rows[0];
            let second = &result.rows[1];
            assert_eq!(
                first.status,
                if fail {
                    "backup"
                } else if stop {
                    "stopped"
                } else {
                    "done"
                }
            );
            assert_eq!(second.status, if stop { "stopped" } else { "done" });
            for (i, path) in paths.iter().enumerate() {
                let deleted = if i == 0 { mode == "normal" } else { !stop };
                assert_eq!(result.rows[i].removed, if deleted { 3 } else { 0 });
                assert_eq!(
                    closed
                        .borrow()
                        .iter()
                        .filter(|p| p.starts_with(path))
                        .count(),
                    result.rows[i].removed
                );
                if deleted {
                    assert!(!path.exists());
                } else {
                    assert_eq!(fs::read(path.join("index")).unwrap(), b"index");
                    assert_eq!(fs::read(path.join("0123456789abcdef_0")).unwrap(), b"file");
                }
            }
            let wire = serde_json::to_value(&result).unwrap();
            println!("mode={mode} sealed={} closed={} history={} verified_id={} unverified_id={} history_saved={}",
                sessions.len(), closed.borrow().len(), entries.len(), first.backup.is_some(),
                wire["rows"][0]["unverified_backup"].is_string(), wire["rows"][0]["history_saved"]);
            assert_eq!(
                entries.len(),
                if mode == "history_error" {
                    0
                } else {
                    sessions.len()
                }
            );
            let mut ids = HashSet::new();
            for (i, row) in result.rows.iter().enumerate() {
                let reported = &wire["rows"][i];
                let pending = reported["unverified_backup"].as_str();
                assert_eq!(
                    row.backup.is_some(),
                    row.status == "done" || (i == 0 && mode == "after_auth")
                );
                assert_eq!(
                    pending.is_some(),
                    i == 0 && !matches!(mode, "normal" | "after_auth")
                );
                if i == 1 && stop {
                    continue;
                }
                assert_eq!(reported["history_saved"], mode != "history_error");
                let id = pending.or(row.backup.as_deref()).unwrap();
                assert!(ids.insert(id));
                let session = vault.join(id);
                assert_eq!(session.file_name().unwrap(), id);
                assert!(sessions.contains(&session));
                let map: std::collections::BTreeMap<String, String> =
                    serde_json::from_slice(&fs::read(session.join("files/path_map.json")).unwrap())
                        .unwrap();
                assert_eq!(map.len(), 1);
                assert_eq!(Path::new(map.values().next().unwrap()), paths[i]);
                if mode != "history_error" {
                    let entry = entries
                        .iter()
                        .find(|h| Path::new(&h.backup_dir) == session)
                        .unwrap();
                    assert_eq!(entry.deleted, u32::from(row.status == "done"));
                    assert_eq!(entry.skipped, u32::from(row.status == "stopped"));
                    assert_eq!(entry.aborted, row.status == "stopped");
                    assert_eq!(entry.failed, u32::from(row.status == "backup"));
                }
            }
        });
    }
}

#[test]
fn a_stop_during_backup_must_not_erase_independent_scope_failures() {
    for fail_at in [3, 4] {
        for mode in ["stop", "error", "error_and_stop"] {
            sample(false, |s| {
                let request = decide(s, true, 2);
                let task = Task::default();
                let calls = std::cell::Cell::new(0);
                let paths = request
                    .rows
                    .iter()
                    .map(|row| row.path.clone())
                    .collect::<Vec<_>>();
                let result = execute(request, &task, || {
                    calls.set(calls.get() + 1);
                    if calls.get() == fail_at {
                        if mode != "error" {
                            assert!(task.stop());
                        }
                        if mode != "stop" {
                            return Err("account unreadable".into());
                        }
                    }
                    Ok(s.context.clone())
                })
                .unwrap();
                assert!(calls.get() >= fail_at);
                let first = &result.rows[0];
                let failed = mode != "stop";
                assert_eq!(
                    first.status,
                    if failed { "backup" } else { "stopped" },
                    "{fail_at} {mode} {:?}",
                    result.rows
                );
                assert_eq!(first.removed, 0);
                assert!(paths[0].exists());
                let history = crate::history::load_with_status(10).unwrap().entries;
                let first_wire = serde_json::to_value(first).unwrap();
                assert!(first.backup.is_none());
                let session =
                    backup::backup_root().join(first_wire["unverified_backup"].as_str().unwrap());
                assert!(session.is_dir());
                assert!(crate::path_seal::verified_seal(&session).is_err());
                assert_eq!(
                    history
                        .iter()
                        .filter(|h| Path::new(&h.backup_dir) == session)
                        .count(),
                    1
                );
                assert_eq!(
                    history.iter().map(|h| h.failed).sum::<u32>(),
                    u32::from(failed)
                );
                if mode != "error" {
                    assert_eq!(result.rows[1].status, "stopped");
                    assert_eq!(result.rows[1].removed, 0);
                    assert!(paths[1].exists());
                }
            });
        }
    }
}

#[test]
fn a_cancelled_cache_waiter_cannot_retire_another_cleanups_lock_diagnosis() {
    // The last lock report belongs to the whole process, including after
    // the writer releases CLEANUP_LOCK and before the next diagnosis.
    crate::test_support::isolated(
        check_a_cancelled_cache_waiter_cannot_retire_another_cleanups_lock_diagnosis,
    );
}

#[cfg(windows)]
fn check_a_cancelled_cache_waiter_cannot_retire_another_cleanups_lock_diagnosis() {
    use std::os::windows::fs::OpenOptionsExt;
    for backup in [false, true] {
        sample(true, |s| {
            let request = decide(s, backup, 1);
            let root = request.rows[0].path.clone();
            let index = root.join("index");
            let holder = fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&index)
                .unwrap();
            let target = root.to_str().unwrap();
            let first = execute(request, &Task::default(), || Ok(s.context.clone())).unwrap();
            assert_eq!(first.rows[0].status, "locked");
            let diagnose = || {
                crate::locks::diagnose_locked_path(target)
                    .unwrap()
                    .iter()
                    .any(|p| p.pid == std::process::id())
            };
            assert!(diagnose());
            let next = decide(s, backup, 2);
            let entries = crate::history::load_with_status(10).unwrap().entries.len();
            let task = Arc::new(Task::default());
            let stop = task.clone();
            let held = executor::CLEANUP_LOCK
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            executor::FIRST_WAIT.set(Some(Box::new(move || assert!(stop.stop()))));
            let second =
                execute(next, &task, || panic!("must not start a cancelled request")).unwrap();
            drop(held);
            assert!(executor::FIRST_WAIT.take().is_none());
            assert_eq!(second.rows.len(), 2);
            assert!(second
                .rows
                .iter()
                .all(|row| row.status == "stopped" && row.removed == 0 && row.backup.is_none()));
            assert_eq!(
                crate::history::load_with_status(10).unwrap().entries.len(),
                entries
            );
            assert!(diagnose());
            drop(holder);
            assert_eq!(fs::read(&index).unwrap(), b"index");
            let third = execute(decide(s, backup, 1), &Task::default(), || {
                Ok(s.context.clone())
            })
            .unwrap();
            assert_eq!(third.rows[0].status, "done");
            assert!(!index.exists());
            assert!(!diagnose());
        });
    }
}

#[test]
fn a_failed_member_preserves_the_windows_error_in_history() {
    for backup in [false, true] {
        for (code, reason) in [(32, "locked"), (33, "locked"), (5, "access"), (1117, "io")] {
            sample(true, |s| {
                let decision = decide(s, backup, 1);
                let first = decision.rows[0].path.clone();
                let outcome = fsutil::with_disposition_failure(1, code, || {
                    execute(decision, &Task::default(), || Ok(s.context.clone()))
                })
                .unwrap();
                let row = &outcome.rows[0];
                assert_eq!((row.status, row.removed), ("partial", 1));
                let names = [first.join("index"), first.join("0123456789abcdef_0")];
                assert_eq!(names.iter().filter(|p| p.is_file()).count(), 1);
                for path in names.iter().filter(|p| p.exists()) {
                    let expected: &[u8] = if path.ends_with("index") {
                        b"index"
                    } else {
                        b"file"
                    };
                    assert_eq!(fs::read(path).unwrap(), expected);
                }
                let entries = crate::history::load_with_status(10).unwrap().entries;
                assert_eq!(entries.len(), 1);
                let detail = entries[0].partial_cache.as_ref().unwrap();
                println!(
                    "backup={backup} win32={code} removed={} reason={}",
                    detail.removed, detail.reason
                );
                assert_eq!(detail.removed, 1);
                assert_eq!(detail.reason, reason);
                let csv =
                    tauri::async_runtime::block_on(crate::commands::export_history_csv()).unwrap();
                assert_eq!(csv.lines().count(), 2);
                assert!(csv
                    .lines()
                    .nth(1)
                    .unwrap()
                    .ends_with(&format!(",1,{reason}")));
            });
        }
    }
}

#[test]
fn delete_tree_open_failures_describe_the_source_without_a_removal() {
    use std::io::ErrorKind;
    for backup in [false, true] {
        for (kind, expected) in [
            (ErrorKind::PermissionDenied, "access"),
            (ErrorKind::NotFound, "changed"),
            (ErrorKind::Other, "io"),
        ] {
            sample(true, |s| {
                let decision = decide(s, backup, 1);
                let first = decision.rows[0].path.clone();
                let report = fsutil::with_tree_open_failure(kind, || {
                    execute(decision, &Task::default(), || Ok(s.context.clone()))
                })
                .unwrap();
                let row = &report.rows[0];
                println!(
                    "backup={backup} open={kind:?} status={} removed={}",
                    row.status, row.removed
                );
                assert_eq!(row.status, expected);
                assert_eq!(row.removed, 0);
                assert_eq!(row.backup.is_some(), backup);
                assert!(serde_json::to_value(row).unwrap()["unverified_backup"].is_null());
                assert_eq!(fs::read(first.join("index")).unwrap(), b"index");
                assert_eq!(fs::read(first.join("0123456789abcdef_0")).unwrap(), b"file");
                let entries = crate::history::load_with_status(10).unwrap().entries;
                assert_eq!(entries.len(), 1);
                assert_eq!((entries[0].deleted, entries[0].failed), (0, 1));
                assert!(entries[0].partial_cache.is_none());
                let csv =
                    tauri::async_runtime::block_on(crate::commands::export_history_csv()).unwrap();
                assert!(csv.lines().nth(1).unwrap().ends_with(",,"));
            });
        }
    }
}
