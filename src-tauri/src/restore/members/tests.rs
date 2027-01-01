use super::*;
use crate::test_support::TempDir;
use std::fs;

fn fixture(
    folders: bool,
    legacy: bool,
    count: usize,
    run: impl FnOnce(&TempDir, &Path, &str, &str),
) {
    let _env = crate::backup::lock_backup_env();
    // Copy preflight also reads the pending scans. Follow the order used
    // by safe_copy and retire this fixture's scans before releasing the vault.
    let _scans = crate::scan_allow::test_lock();
    let root = TempDir::new("vault-member");
    crate::backup::apply_private_acl(&root).unwrap();
    let store = root.subdir("vault");
    let _backup = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", &store);
    let _store = crate::path_seal::TestStore::new(root.join("seals"));
    let name = format!("{}_saved", now().unwrap());
    let dir = super::super::samples::session(&store, &name, folders, legacy, count);
    let preview = super::super::preview_session(&name, &dir).unwrap();
    let id = preview.member_version.unwrap();
    run(&root, &dir, &id, &name);
    close_backup_members(id.clone());
    assert!(lookup(&id).is_err());
}

#[test]
fn retrieve_only_the_201st_member_without_changing_restore_eligibility() {
    for folders in [true, false] {
        for legacy in [true, false] {
            fixture(folders, legacy, 201, |root, dir, id, name| {
                let list = lookup(id).unwrap();
                let mut page = list.page(None, None, || false).unwrap();
                let branch = if folders {
                    Some(page.items[0].id.clone())
                } else {
                    None
                };
                if let Some(branch) = &branch {
                    page = list.page(Some(branch), None, || false).unwrap();
                }
                assert_eq!(page.items.len(), 200);
                let last = list
                    .page(branch.as_deref(), page.next.as_deref(), || false)
                    .unwrap();
                assert_eq!(last.items.len(), 1);
                let result = list.search(" SAmple- ", 1, || false).unwrap();
                assert_eq!(result.page, 1);
                assert_eq!(result.total, if folders { 202 } else { 201 });
                let member = result
                    .items
                    .iter()
                    .find(|m| m.id == last.items[0].id)
                    .unwrap();
                assert_eq!(member.bytes, Some(8));
                let original = dir
                    .parent()
                    .unwrap()
                    .join(if folders { "original/left" } else { "original" })
                    .join("sample-000200.txt");
                fs::create_dir_all(original.parent().unwrap()).unwrap();
                fs::write(&original, b"new").unwrap();
                let dest = root.subdir("private");
                let target =
                    Destination::capture(dest.clone(), safe_copy::account().unwrap()).unwrap();
                let op = Operation::begin("member", id).unwrap();
                let report = retrieve(&list, &member.id, &target, &op).unwrap();
                assert_eq!(report.items[0].state, safe_copy::State::Saved, "{report:?}");
                assert_eq!(fs::read_dir(&dest).unwrap().count(), 1);
                assert_eq!(
                    fs::read(dest.join("sample-000200.txt")).unwrap(),
                    b"item-200"
                );
                assert_eq!(fs::read(&original).unwrap(), b"new");
                let inputs = super::super::validate_session(dir, || false).unwrap();
                assert_eq!(inputs.seal.session, name);
                assert!(inputs.inventory.is_some());
                assert_eq!(
                    fs::read(dir.join(if folders {
                        "files/left/sample-000200.txt"
                    } else {
                        "files/sample-000200.txt"
                    }))
                    .unwrap(),
                    b"item-200"
                );
            });
        }
    }
}

#[test]
fn a_session_replaced_before_first_expansion_paging_or_save_loses_its_grant() {
    for when in ["first", "page", "save"] {
        fixture(false, false, 201, |root, dir, id, name| {
            let list = lookup(id).unwrap();
            let page = (when != "first").then(|| list.page(None, None, || false).unwrap());
            fs::rename(dir, root.join("old")).unwrap();
            super::super::samples::session(dir.parent().unwrap(), name, false, false, 201);
            let cursor = page.as_ref().and_then(|p| p.next.as_deref());
            assert!(list.page(None, cursor, || false).is_err());
            if when == "save" {
                let dest = root.subdir("private");
                let target =
                    Destination::capture(dest.clone(), safe_copy::account().unwrap()).unwrap();
                let op = Operation::begin("member", id).unwrap();
                assert!(retrieve(&list, &page.unwrap().items[0].id, &target, &op).is_err());
                assert_eq!(fs::read_dir(dest).unwrap().count(), 0);
            }
        });
    }
}

#[test]
fn a_changed_payload_or_forged_member_never_reaches_the_writer() {
    fixture(true, false, 2, |root, dir, id, _| {
        let list = lookup(id).unwrap();
        let folders = list.page(None, None, || false).unwrap();
        let left = list
            .page(Some(&folders.items[0].id), None, || false)
            .unwrap();
        let other = list
            .page(Some(&folders.items[1].id), None, || false)
            .unwrap();
        assert_ne!(left.items[0].id, other.items[0].id);
        assert_ne!(left.items[0].relative, other.items[0].relative);
        fs::write(dir.join("files/left/sample-000000.txt"), b"tampered").unwrap();
        let dest = root.subdir("private");
        let target = Destination::capture(dest.clone(), safe_copy::account().unwrap()).unwrap();
        let op = Operation::begin("member", id).unwrap();
        for member in ["../target", &folders.items[0].id, &left.items[0].id] {
            assert!(retrieve(&list, member, &target, &op).is_err());
            assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
        }
    });
}

#[test]
fn expiry_is_exclusive_and_waiting_can_be_cancelled_without_affecting_restore() {
    assert!(within(Some(100), 99).is_ok());
    assert!(within(Some(100), 100).is_err());
    assert!(within(Some(100), 101).is_err());
    assert!(within(None, 99).is_err());
    fixture(false, false, 1, |root, dir, id, _| {
        let list = lookup(id).unwrap();
        let page = list.page(None, None, || false).unwrap();
        let dest = root.subdir("cancelled");
        let target = Destination::capture(dest.clone(), safe_copy::account().unwrap()).unwrap();
        let operation = Operation::begin("member", "wait-on-vault").unwrap();
        let lock = executor::CLEANUP_LOCK.lock().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let t = scope.spawn(move || {
                executor::FIRST_WAIT.set(Some(Box::new(move || tx.send(()).unwrap())));
                let result = retrieve(&list, &page.items[0].id, &target, &operation);
                assert_eq!(safe_copy::probe::counts(), [0; 4]);
                result
            });
            let waiting = rx.recv_timeout(Duration::from_secs(5));
            if waiting.is_err() {
                drop(lock);
                panic!("did not wait for the real lock");
            }
            assert!(!crate::commands::backup_cmd::cancel_restore(
                "wait-on-vault".into()
            ));
            assert!(!safe_copy::cancel_copy(
                "config".into(),
                "wait-on-vault".into()
            ));
            assert!(safe_copy::cancel_copy(
                "member".into(),
                "wait-on-vault".into()
            ));
            assert_eq!(t.join().unwrap().unwrap_err(), "copy:cancel");
            drop(lock);
        });
        assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
        assert_eq!(
            fs::read(dir.join("files/sample-000000.txt")).unwrap(),
            b"item-0"
        );
        assert!(lookup(id).unwrap().check().is_ok());
        assert!(executor::wait_for_cleanup_lock(|| false).unwrap().is_some());
        println!("member wait=WouldBlock cancelled=member only staging=0 written=0 retained=0 seal=unchanged lock=reacquired");
    });
}

#[test]
fn a_page_cannot_authorize_an_unseen_sibling_or_reuse_a_cursor_in_another_folder() {
    fixture(true, false, 201, |_root, _dir, id, _| {
        let list = lookup(id).unwrap();
        let roots = list.page(None, None, || false).unwrap();
        let page = list.page(Some(&roots.items[0].id), None, || false).unwrap();
        let cursor = page.next.as_deref().unwrap();
        assert!(list
            .page(Some(&roots.items[1].id), Some(cursor), || false)
            .is_err());
        let forgery = format!("{id}:201");
        assert!(list.node(&forgery).is_err());
        assert!(list.page(Some(&roots.items[0].id), None, || true).is_err());
        assert!(list
            .page(Some(&roots.items[0].id), Some(cursor), || false)
            .is_ok());
    });
}

#[test]
fn waiting_across_the_deadline_never_creates_a_file() {
    fixture(false, false, 1, |root, _dir, id, _| {
        let list = lookup(id).unwrap();
        let page = list.page(None, None, || false).unwrap();
        let op = Operation::begin("member", id).unwrap();
        let dest = root.subdir("selected");
        let target = Destination::capture(dest.clone(), safe_copy::account().unwrap()).unwrap();
        let guard = executor::CLEANUP_LOCK.lock().unwrap();
        let (send, receive) = std::sync::mpsc::channel();

        std::thread::scope(|scope| {
            let thread = scope.spawn(|| {
                TEST_CLOCK.set(Some(list.expires - 1));
                list.live().unwrap();
                let expires = list.expires;
                executor::FIRST_WAIT.set(Some(Box::new(move || {
                    TEST_CLOCK.set(Some(expires));
                    send.send(()).unwrap();
                })));
                retrieve(&list, &page.items[0].id, &target, &op)
            });
            let waiting = receive.recv_timeout(Duration::from_secs(5));
            drop(guard);
            waiting.unwrap();
            assert_eq!(thread.join().unwrap().unwrap_err(), "member:expired");
            assert!(list.check().is_ok());
            assert!(executor::wait_for_cleanup_lock(|| false).unwrap().is_some());
            println!("member wait=WouldBlock time=deadline-1->deadline result=expired retained=0 seal=unchanged lock=reacquired");
        });
        assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
    });
}

#[test]
#[ignore = "creates an isolated 100,000-file vault, run serially"]
fn large_index_paging_keeps_one_verified_session() {
    let start = Instant::now();
    let before = super::super::SESSION_CHECKS.get();
    fixture(true, false, 99_999, |_, _dir, id, _| {
        let list = lookup(id).unwrap();
        assert_eq!(
            list.nodes.iter().filter(|n| n.digest.is_some()).count(),
            100_000
        );
        let initial = super::super::SESSION_CHECKS.get();
        assert_eq!(initial - before, 1);
        let first = list.page(None, None, || false).unwrap();
        let parent = &first.items[0].id;
        println!(
            "vault ready including fixture creation ms={} nodes={} limits={MAX_BYTES} checks={}",
            start.elapsed().as_millis(),
            list.nodes.len(),
            initial - before
        );
        let mut timings = vec![];
        let mut cursor = None;
        let mut members = std::collections::HashSet::new();
        for _ in 0..20 {
            let now = Instant::now();
            let page = list
                .page(Some(parent), cursor.as_deref(), || false)
                .unwrap();
            timings.push(now.elapsed().as_micros());
            assert_eq!(page.items.len(), PAGE);
            for m in page.items {
                assert!(m.bytes.is_some() && !m.directory);
                assert!(members.insert(m.id));
            }
            cursor = page.next;
        }
        assert_eq!(members.len(), 4000);
        assert_eq!(super::super::SESSION_CHECKS.get(), initial);
        println!("paged 20 x 200 members full revalidation=0 us {timings:?}");
    });
    println!(
        "vault closed and fixture removed ms={}",
        start.elapsed().as_millis()
    );
}
#[test]
fn preview_grants_are_bounded_and_closing_one_does_not_retire_its_neighbors() {
    fixture(false, false, 1, |_, dir, id, name| {
        let next = || {
            super::super::preview_session(name, dir)
                .unwrap()
                .member_version
                .unwrap()
        };
        let a = next();
        let b = next();
        assert!(lookup(id).is_err());
        let list = lookup(&a).unwrap();
        let page = list.page(None, None, || false).unwrap();
        close_backup_members(a.clone());
        assert!(lookup(&a).is_err());
        assert!(lookup(&b).unwrap().node(&page.items[0].id).is_err());
        assert!(lookup(&b).unwrap().page(None, None, || false).is_ok());
        close_backup_members(b);
    });
}
#[test]
fn a_completed_export_blocks_reusing_its_directory_for_a_member() {
    fixture(false, false, 1, |root, dir, id, _| {
        let list = lookup(id).unwrap();
        let page = list.page(None, None, || false).unwrap();
        let path = root.join("shortcuts.xml");
        fs::write(&path, b"test preferences").unwrap();
        let config = safe_copy::Source::inspect(path, "shortcuts.xml".into(), None).unwrap();
        let folder = root.subdir("copies");
        let destination =
            Destination::capture(folder.clone(), safe_copy::account().unwrap()).unwrap();
        let first = safe_copy::save(&destination, &[config], &[], || Ok(()), || false);
        assert_eq!(first.items[0].state, safe_copy::State::Saved);
        assert!(Destination::capture(folder.clone(), safe_copy::account().unwrap()).is_err());
        let op = Operation::begin("member", id).unwrap();
        safe_copy::probe::reset();
        let result = retrieve(&list, &page.items[0].id, &destination, &op).unwrap();
        assert_eq!(safe_copy::probe::counts(), [0; 4]);
        assert_eq!(result.items[0].state, safe_copy::State::Failed);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        assert_eq!(
            fs::read(folder.join("shortcuts.xml")).unwrap(),
            b"test preferences"
        );
        assert_eq!(
            fs::read(dir.join("files/sample-000000.txt")).unwrap(),
            b"item-0"
        );
        super::super::validate_session(dir, || false).unwrap();
    });
}

#[test]
fn a_single_member_and_session_changes_serialize_in_both_orders() {
    use crate::restore;
    use std::sync::mpsc::channel;
    for action in ["prune", "delete", "restore"] {
        for member_first in [true, false] {
            fixture(false, false, 1, |root, dir, id, name| {
                assert_eq!(crate::backup::backup_root(), root.join("vault"));
                assert_eq!(dir, root.join("vault").join(name));
                let original = root.subdir("vault/original").join("sample-000000.txt");
                let list = lookup(id).unwrap();
                let page = list.page(None, None, || false).unwrap();
                let output = root.subdir("private");
                let dest =
                    Destination::capture(output.clone(), safe_copy::account().unwrap()).unwrap();
                let op = Operation::begin("member", id).unwrap();
                let (starting, started) = channel();
                let (ready, proceed) = channel();
                restore::ON_SESSION_CHECK.set(Some(Box::new(move || {
                    starting.send(()).unwrap();
                    proceed.recv_timeout(Duration::from_secs(10)).unwrap();
                })));
                let run = |member: bool| {
                    if member {
                        return retrieve(&list, &page.items[0].id, &dest, &op)
                            .is_ok_and(|r| r.items[0].state == safe_copy::State::Saved);
                    }
                    match action {
                        "prune" => {
                            restore::prune_old_sessions_at(
                                crate::constants::BACKUP_RETENTION_DAYS,
                                Some(list.expires + 1),
                            ) == 1
                        }
                        "delete" => restore::delete_session_by_name(name).is_ok(),
                        _ => restore::restore_session(dir).is_ok(),
                    }
                };
                let (first, second, locked) = std::thread::scope(|scope| {
                    let run_ref = &run;
                    let next = scope.spawn(move || {
                        started.recv_timeout(Duration::from_secs(10)).unwrap();
                        let locked = matches!(
                            executor::CLEANUP_LOCK.try_lock(),
                            Err(std::sync::TryLockError::WouldBlock)
                        );
                        ready.send(()).unwrap();
                        (run_ref(!member_first), locked)
                    });
                    let first = run(member_first);
                    let (second, locked) = next.join().unwrap();
                    (first, second, locked)
                });
                let retained = member_first || action == "restore";
                println!("session {action} member_first={member_first} first={first} second={second} locked={locked} copy={} original={} session={}",
                    fs::read_dir(&output).unwrap().count(),original.exists(),dir.exists());
                assert!(first && locked);
                assert_eq!(second, retained);
                assert_eq!(
                    fs::read_dir(&output).unwrap().count(),
                    usize::from(retained)
                );
                if retained {
                    assert_eq!(
                        fs::read(output.join("sample-000000.txt")).unwrap(),
                        b"item-0"
                    )
                }
                assert_eq!(dir.exists(), action == "restore");
                assert_eq!(original.exists(), action == "restore");
                if action == "restore" {
                    assert_eq!(fs::read(&original).unwrap(), b"item-0");
                    assert_eq!(
                        fs::read(dir.join("files/sample-000000.txt")).unwrap(),
                        b"item-0"
                    );
                }
            });
        }
    }
}

mod publication;

#[test]
fn a_matching_basename_in_another_folder_never_substitutes_for_the_selection() {
    for legacy in [true, false] {
        fixture(true, legacy, 1, |root, dir, id, _| {
            let list = lookup(id).unwrap();
            let page = list.page(None, None, || false).unwrap();
            assert_eq!(page.items.len(), 2);
            let original = root
                .subdir("vault/original/right")
                .join("sample-000000.txt");
            fs::write(&original, b"new").unwrap();
            let matches = list.search("000000.TXT", 0, || false).unwrap();
            assert_eq!(matches.total, 2);
            let right = list.search(r"right\sample", 0, || false).unwrap();
            assert_eq!(right.total, 1);
            assert_eq!(right.items[0].relative, "right/sample-000000.txt");
            for branch in page.items {
                let child = list.page(Some(&branch.id), None, || false).unwrap();
                let row = matches
                    .items
                    .iter()
                    .find(|row| row.id == child.items[0].id)
                    .unwrap();
                let leaf = "sample-000000.txt";
                let expected: &[u8] = match row.relative.as_str() {
                    "left/sample-000000.txt" => b"item-0",
                    "right/sample-000000.txt" => b"other",
                    other => panic!("unexpected member {other}"),
                };
                let output = root.subdir(&format!("copy-{}", branch.relative));
                let folder =
                    Destination::capture(output.clone(), safe_copy::account().unwrap()).unwrap();
                let op = Operation::begin("member", id).unwrap();
                safe_copy::probe::reset();
                let result = retrieve(&list, &row.id, &folder, &op).unwrap();
                let counts = safe_copy::probe::counts();
                assert_eq!(
                    result.items[0].state,
                    safe_copy::State::Saved,
                    "legacy={legacy} selected={} reason={:?} writes={counts:?} outputs={:?}",
                    row.relative,
                    result.items[0].reason,
                    fs::read_dir(&output).unwrap().count()
                );
                assert_eq!(counts, [1, expected.len(), 1, 1]);
                assert_eq!(fs::read_dir(&output).unwrap().count(), 1);
                assert_eq!(fs::read(output.join(leaf)).unwrap(), expected);
                assert_eq!(fs::read(&original).unwrap(), b"new");
                let inputs = crate::restore::validate_session(dir, || false).unwrap();
                assert_eq!(fingerprint(&inputs.seal).unwrap(), list.stamp.seal);
                println!(
                    "legacy={legacy} selected={} output=1 original=new seal=unchanged",
                    row.relative
                );
            }
        });
    }
}

#[test]
fn manual_only_and_out_of_retention_previews_never_issue_a_member_grant() {
    use crate::restore::{preview_session, publish, samples};
    let root = TempDir::new("ineligible-member");
    let _store = path_seal::TestStore::new(root.subdir("seals"));
    let store = root.subdir("vault");
    let old = root.subdir("vault/1700000000_old");
    fs::create_dir(old.join("files")).unwrap();
    let map = BTreeMap::from([(
        "file".to_owned(),
        root.join("original").display().to_string(),
    )]);
    fs::write(old.join("files/file"), b"old").unwrap();
    fs::write(
        old.join("files/path_map.json"),
        serde_json::to_vec(&map).unwrap(),
    )
    .unwrap();
    path_seal::write_seal(&old, "", &map, &Default::default()).unwrap();
    let preview = preview_session("1700000000_old", &old).unwrap();
    assert!(preview.manual_file_restore && !preview.files_need_newer_windows);
    assert!(preview.member_version.is_none());
    assert_eq!(preview.unavailable, 1);
    assert!(!root.join("original").exists());
    let name = format!("{}_test", now().unwrap());
    let session = samples::session(&store, &name, false, false, 1);
    let manual =
        publish::with_file_support_failure(publish::FileSupportFailure::LegacyWindows, || {
            preview_session(&name, &session).unwrap()
        });
    assert!(manual.manual_file_restore && manual.files_need_newer_windows);
    assert!(manual.member_version.is_none());
    for (prefix, reason) in [("1", "member:expired"), ("18446744073709551615", MANUAL)] {
        let name = format!("{prefix}_test");
        let session = samples::session(&store, &name, false, false, 1);
        let preview = preview_session(&name, &session).unwrap();
        assert_eq!(preview.member_notice.as_deref(), Some(reason));
        assert!(preview.member_version.is_none());
        assert_eq!(
            fs::read(session.join("files/sample-000000.txt")).unwrap(),
            b"item-0"
        );
    }
    assert!(!store.join("original").exists());
    assert_eq!(fs::read_dir(&store).unwrap().count(), 4);
}

#[test]
fn shell_change_revokes_browsing_before_issuance_and_after_building_a_page() {
    fixture(false, false, 1, |_, dir, id, name| {
        let list = lookup(id).unwrap();
        let user = safe_copy::account().unwrap();
        for shell in [None, Some("other".to_string())] {
            safe_copy::probe::SHELL.set(shell.clone());
            assert!(super::super::preview_session(name, dir)
                .unwrap()
                .member_version
                .is_none());
            assert!(list.page(None, None, || false).is_err());
            safe_copy::probe::SHELL.set(Some(user.clone()));
            assert!(list
                .page(None, None, || {
                    safe_copy::probe::SHELL.set(shell.clone());
                    false
                })
                .is_err());
            safe_copy::probe::SHELL.set(Some(user.clone()));
            assert_eq!(list.page(None, None, || false).unwrap().items.len(), 1);
        }
    });
}

#[test]
fn cancelled_preview_does_not_evict_active_neighbors() {
    fixture(true, false, 3, |_, dir, id, name| {
        let other = super::super::preview_session(name, dir)
            .unwrap()
            .member_version
            .unwrap();
        let ticks = std::cell::Cell::new(0usize);
        let count = || {
            ticks.set(ticks.get() + 1);
            false
        };
        let control = super::super::preview_session_with_cancel(name, dir, count).unwrap();
        let last = ticks.get();
        assert!(last > 2);
        drop(control);
        let a = super::super::preview_session(name, dir)
            .unwrap()
            .member_version
            .unwrap();
        let b = super::super::preview_session(name, dir)
            .unwrap()
            .member_version
            .unwrap();
        for at in [1, last / 2, last - 1, last] {
            ticks.set(0);
            let result = super::super::preview_session_with_cancel(name, dir, || {
                ticks.set(ticks.get() + 1);
                ticks.get() >= at
            });
            assert!(result.is_err(), "{at}/{last}");
            assert!(lookup(&a).is_ok() && lookup(&b).is_ok(), "{at}/{last}");
        }
        close_backup_members(a);
        close_backup_members(b);
        close_backup_members(other);
        close_backup_members(id.into());
    });
}

#[test]
fn identically_named_top_level_entries_show_their_distinguishing_parent() {
    let _env = crate::backup::lock_backup_env();
    let root = TempDir::new("mapped-member");
    crate::backup::apply_private_acl(&root).unwrap();
    let store = root.subdir("vault");
    let _backup = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", &store);
    let _store = crate::path_seal::TestStore::new(root.join("seals"));
    for legacy in [true, false] {
        let name = format!("{}_mapped{legacy}", now().unwrap());
        let dir = store.join(&name);
        let mut map = BTreeMap::new();
        let mut entries = BTreeMap::new();
        let mut files = BTreeMap::new();
        for (side, bytes) in [("left", b"this"), ("right", b"that")] {
            let source = dir.join("files").join(side);
            fs::create_dir_all(&source).unwrap();
            fs::write(source.join("item.txt"), bytes).unwrap();
            let target = root.subdir(&format!("{side}/Settings/Config"));
            map.insert(side.to_owned(), target.display().to_string());
            let key = format!("files/{side}/item.txt");
            let digest = path_seal::publication_file_digest(&source.join("item.txt")).unwrap();
            entries.insert(format!("files/{side}"), None);
            entries.insert(key.clone(), Some(digest.clone()));
            files.insert(key, digest);
        }
        fs::write(
            dir.join("files/path_map.json"),
            serde_json::to_vec(&map).unwrap(),
        )
        .unwrap();
        if legacy {
            path_seal::write_seal_with_files(&dir, "", &map, &Default::default(), Some(files))
                .unwrap();
        } else {
            let digest = path_seal::write_file_manifest(&dir, &entries).unwrap();
            path_seal::write_seal_with_manifest(&dir, &map, &Default::default(), digest).unwrap();
        }
        let id = super::super::preview_session(&name, &dir)
            .unwrap()
            .member_version
            .unwrap();
        let list = lookup(&id).unwrap();
        let roots = list.page(None, None, || false).unwrap();
        assert_eq!(
            roots
                .items
                .iter()
                .map(|r| r.relative.as_str())
                .collect::<Vec<_>>(),
            ["left/Settings/Config", "right/Settings/Config"]
        );
        for branch in roots.items {
            let member = list
                .page(Some(&branch.id), None, || false)
                .unwrap()
                .items
                .remove(0);
            let op = Operation::begin("member", &id).unwrap();
            for target in map.values() {
                let folder =
                    Destination::capture(PathBuf::from(target), safe_copy::account().unwrap())
                        .unwrap();
                safe_copy::probe::reset();
                let result = retrieve(&list, &member.id, &folder, &op).unwrap();
                assert_eq!(result.items[0].reason.as_deref(), Some("copy:scope"));
                assert_eq!(safe_copy::probe::counts(), [0; 4]);
                assert_eq!(fs::read_dir(target).unwrap().count(), 0);
                assert!(list.check().is_ok());
                println!(
                    "original mapping legacy={legacy} selected={} other={} events={:?}",
                    member.relative,
                    !target.replace('\\', "/").ends_with(&branch.relative),
                    safe_copy::probe::counts()
                );
            }
            let output = root.subdir(&format!("chosen-{legacy}/{}", branch.relative));
            let dest = Destination::capture(output.clone(), safe_copy::account().unwrap()).unwrap();
            safe_copy::probe::reset();
            let result = retrieve(&list, &member.id, &dest, &op).unwrap();
            assert_eq!(result.items[0].state, safe_copy::State::Saved);
            assert_eq!(safe_copy::probe::counts(), [1, 4, 1, 1]);
            assert_eq!(
                fs::read(output.join("item.txt")).unwrap(),
                if branch.relative.starts_with("left/") {
                    b"this"
                } else {
                    b"that"
                }
            );
        }
        close_backup_members(id);
    }
}

#[test]
fn cancelling_member_session_revalidation_never_writes_or_reports_a_stale_backup() {
    fixture(false, false, 1, |root, dir, id, _| {
        let list = lookup(id).unwrap();
        let page = list.page(None, None, || false).unwrap();
        let op = Operation::begin("member", id).unwrap();
        let output = root.subdir("review");
        let dest = Destination::capture(output.clone(), safe_copy::account().unwrap()).unwrap();
        let target = id.to_owned();
        super::super::ON_SESSION_CHECK.set(Some(Box::new(move || {
            assert!(!safe_copy::cancel_copy("config".into(), target.clone()));
            assert!(safe_copy::cancel_copy("member".into(), target));
        })));
        safe_copy::probe::reset();
        let err = retrieve(&list, &page.items[0].id, &dest, &op).unwrap_err();
        assert_eq!(err, "copy:cancel");
        assert_eq!(safe_copy::probe::counts(), [0; 4]);
        assert_eq!(fs::read_dir(output).unwrap().count(), 0);
        assert_eq!(
            fs::read(dir.join("files/sample-000000.txt")).unwrap(),
            b"item-0"
        );
        assert!(list.check().is_ok());
    });
}

#[test]
fn the_deadline_is_rechecked_before_retention_but_never_undoes_a_committed_copy() {
    for phase in [safe_copy::probe::RENAMED, safe_copy::probe::KEPT] {
        fixture(false, false, 1, |root, dir, id, _| {
            let list = lookup(id).unwrap();
            let page = list.page(None, None, || false).unwrap();
            let op = Operation::begin("member", id).unwrap();
            let output = root.subdir("deadline");
            let dest = Destination::capture(output.clone(), safe_copy::account().unwrap()).unwrap();
            let expires = list.expires;
            TEST_CLOCK.set(Some(expires - 1));
            safe_copy::probe::reset();
            safe_copy::probe::ACTION.set(Some(Box::new(move |at| {
                if at == phase {
                    TEST_CLOCK.set(Some(expires));
                }
            })));
            let result = retrieve(&list, &page.items[0].id, &dest, &op).unwrap();
            TEST_CLOCK.set(None);
            safe_copy::probe::ACTION.set(None);
            let keep = phase == safe_copy::probe::KEPT;
            let counts = safe_copy::probe::counts();
            println!(
                "deadline at {phase} publication={counts:?} status={:?}",
                result.items[0].state
            );
            assert_eq!(counts, [1, 6, 1, usize::from(keep)]);
            assert_eq!(fs::read_dir(&output).unwrap().count(), usize::from(keep));
            if keep {
                assert_eq!(result.items[0].state, safe_copy::State::Saved);
                assert_eq!(
                    fs::read(output.join("sample-000000.txt")).unwrap(),
                    b"item-0"
                );
            } else {
                assert_eq!(result.items[0].reason.as_deref(), Some("member:expired"));
            }
            assert_eq!(
                fs::read(dir.join("files/sample-000000.txt")).unwrap(),
                b"item-0"
            );
            assert!(list.check().is_ok());
        });
    }
}

#[test]
fn retrieval_preserves_metadata_failure_when_stop_arrives_after_the_last_poll() {
    for late in [false, true] {
        fixture(false, false, 1, |root, dir, id, _| {
            let list = lookup(id).unwrap();
            let page = list.page(None, None, || false).unwrap();
            let op = Operation::begin("member", id).unwrap();
            let output = root.subdir("retrieval");
            let dest = Destination::capture(output.clone(), safe_copy::account().unwrap()).unwrap();
            let target = id.to_owned();
            crate::test_support::io_failure::arm("metadata", move || {
                if late {
                    assert!(safe_copy::cancel_copy("member".into(), target));
                }
            });
            safe_copy::probe::reset();
            let result = retrieve(&list, &page.items[0].id, &dest, &op);
            assert_eq!(op.stopped(), late);
            assert_eq!(safe_copy::probe::counts(), [0; 4]);
            assert_eq!(fs::read_dir(output).unwrap().count(), 0);
            assert_eq!(
                fs::read(dir.join("files/sample-000000.txt")).unwrap(),
                b"item-0"
            );
            assert_eq!(result.unwrap_err(), STALE);
            assert!(list.check().is_ok());
        });
    }
}

fn stop_during_restore_failure(stage: &'static str) {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    fixture(false, false, 2, |_, dir, _, _| {
        let flag = Arc::new(AtomicBool::new(false));
        let stop = flag.clone();
        crate::test_support::io_failure::arm(stage, move || stop.store(true, Ordering::Release));
        let messages = executor::with_operation_cancellation(flag.clone(), || {
            super::super::restore_session(dir)
        })
        .unwrap();
        assert!(flag.load(Ordering::Acquire));
        let target = dir.parent().unwrap().join("original");
        for n in 0..2 {
            let leaf = format!("sample-{n:06}.txt");
            assert!(!target.join(&leaf).exists());
            assert_eq!(
                fs::read(dir.join("files").join(leaf)).unwrap(),
                format!("item-{n}").as_bytes()
            );
        }
        assert_eq!(
            messages
                .iter()
                .filter(
                    |m| m.starts_with("restore failed for ") && m.contains("simulated I/O failure")
                )
                .count(),
            1,
            "{messages:?}"
        );
        assert_eq!(
            messages
                .iter()
                .filter(|m| *m == "restore cancelled")
                .count(),
            1,
            "{messages:?}"
        );
        assert!(super::super::validate_session(dir, || false).is_ok());
    });
}
#[test]
fn restore_preserves_staging_failure_before_late_stop() {
    stop_during_restore_failure("stage");
}
#[test]
fn restore_preserves_publication_failure_before_late_stop() {
    stop_during_restore_failure("publish");
}

#[test]
fn member_search_counts_only_files_bounds_pages_and_rejects_retired_indexes() {
    for count in [1, 199, 200, 201, 400, 401] {
        fixture(false, false, count, |_, _, id, _| {
            let list = lookup(id).unwrap();
            assert_eq!(list.search("*.txt", 0, || false).unwrap().total, 0);
            assert!(list.search("*.txt", 1, || false).is_err());
            assert!(list.nodes.iter().all(|n| n.grant.get().is_none()));
            let mut unique = std::collections::HashSet::new();
            for page in 0..count.div_ceil(PAGE) {
                let result = list.search(".TxT", page, || false).unwrap();
                assert_eq!(result.total, count);
                assert_eq!(result.items.len(), (count - page * PAGE).min(PAGE));
                for row in result.items {
                    assert_eq!(row.relative, format!("sample-{:06}.txt", unique.len()));
                    assert!(!row.directory && unique.insert(row.id));
                }
                assert_eq!(
                    list.nodes
                        .iter()
                        .filter(|n| n.grant.get().is_some())
                        .count(),
                    unique.len()
                );
            }
            assert_eq!(unique.len(), count);
            assert_eq!(
                list.search("txt", count.div_ceil(PAGE), || false)
                    .err()
                    .unwrap(),
                "member:page"
            );
            assert!(list.search("txt", usize::MAX, || false).is_err());
            assert_eq!(
                list.search("txt", 0, || true).err().unwrap(),
                "scan:cancelled"
            );
            list.claimed.store(true, Ordering::Release);
            assert!(list.search("txt", 0, || false).is_err());
            list.claimed.store(false, Ordering::Release);
            let closed = std::cell::Cell::new(false);
            assert_eq!(
                list.search("txt", 0, || {
                    if !closed.replace(true) {
                        close_backup_members(id.to_owned());
                    }
                    false
                })
                .err()
                .unwrap(),
                STALE
            );
        });
    }
}

#[test]
fn member_search_is_independent_of_the_letters_after_the_query() {
    fixture(false, false, 3, |_, _, id, _| {
        {
            // Vary only labels participating in matching. Keep sealed paths intact.
            let mut indexes = INDEXES.lock().unwrap();
            let list =
                Arc::get_mut(indexes.iter_mut().find(|index| index.id == id).unwrap()).unwrap();
            let files = list.nodes.iter_mut().filter(|node| node.digest.is_some());
            for (file, label) in files.zip(["ΦΩΣ.txt", "φως.txt", "φωσ.txt"]) {
                file.relative = label.into();
            }
        }
        let list = lookup(id).unwrap();
        for (query, expected) in [
            ("ΦΩΣ", 3),
            ("φως.TXT", 3),
            ("ΦΩΣ.txt", 3),
            ("ς", 3),
            ("Σ", 3),
            ("σ", 3),
            ("Ωσ.", 3),
            ("*.txt", 0),
            ("φωτ", 0),
        ] {
            let needle = normalize_query(query).unwrap();
            let (positions, total) = list.matching(&needle, 0, &|| false).unwrap();
            assert_eq!((positions.len(), total), (expected, expected), "{query}");
        }
        assert_ne!(
            normalize_query("ß").unwrap(),
            normalize_query("ss").unwrap()
        );
    });
}

#[test]
fn literal_search_validates_the_original_scalars_before_normalizing() {
    assert_eq!(normalize_query(r"  中文\A B.*  ").unwrap(), "中文/a b.*");
    assert!(normalize_query(&"😀".repeat(128)).is_ok());
    for value in [
        "😀".repeat(129),
        " ".repeat(128) + "x",
        "   ".into(),
        "\tx".into(),
        "a\u{7f}".into(),
    ] {
        assert_eq!(normalize_query(&value).err().unwrap(), "member:query");
    }
}

#[test]
#[ignore = "local timing with 10,000 synthetic files"]
fn measure_member_search() {
    fixture(true, false, 9_999, |_, _, id, _| {
        // Add a common display label to precisely 201 files without changing
        // any sealed key or probing a path constructed from the search term.
        {
            let mut indexes = INDEXES.lock().unwrap();
            let list =
                Arc::get_mut(indexes.iter_mut().find(|index| index.id == id).unwrap()).unwrap();
            for node in list
                .nodes
                .iter_mut()
                .filter(|n| n.digest.is_some())
                .take(201)
            {
                node.relative.insert_str(0, "group/");
            }
        }
        let list = lookup(id).unwrap();
        for (q, page, count) in [
            ("none", 0, 0),
            ("right/", 0, 1),
            ("group/", 0, 201),
            ("group/", 1, 201),
            (".txt", 0, 10000),
            (".txt", 1, 10000),
        ] {
            let mut pure = vec![];
            let mut whole = vec![];
            for n in 0..33 {
                let start = Instant::now();
                let (_, total) = list.matching(q, page * PAGE, &|| false).unwrap();
                assert_eq!(total, count);
                let first = start.elapsed().as_micros();
                let start = Instant::now();
                let response = list.search(q, page, || false).unwrap();
                let elapsed = start.elapsed().as_micros();
                assert_eq!(response.total, count);
                assert_eq!(response.items.len(), (count - page * PAGE).min(PAGE));
                if n >= 3 {
                    pure.push(first);
                    whole.push(elapsed);
                }
            }
            println!("count={count} page={page} matching_us={pure:?} full_us={whole:?}");
        }
    });
}

#[test]
fn page_reader_rechecks_each_leaf_and_cannot_use_a_previous_parent_after_failure() {
    let temp = TempDir::new("member-page");
    let first = temp.subdir("original");
    let second = temp.subdir("different");
    fs::write(first.join("same"), b"").unwrap();
    fs::write(second.join("same"), b"abc").unwrap();
    let mut reader = PageReader::default();
    assert_eq!(reader.bytes(&first.join("same")), Some(0));
    assert_eq!(reader.bytes(&first.join("missing")), None);
    assert_eq!(reader.bytes(&temp.join("missing/same")), None);
    assert_eq!(reader.bytes(&second.join("same")), Some(3));
    assert_eq!(reader.bytes(&first.join("same")), Some(0));
    assert_eq!(reader.bytes(&first), None);
}

#[test]
fn member_exports_respect_live_scan_targets_but_not_another_test_session() {
    use crate::scan_allow::{self, AllowScope};
    crate::test_support::isolated(|| {
        let root = TempDir::new("member-scan-scope");
        crate::backup::apply_private_acl(&root).unwrap();
        let output = root.subdir("copy");
        for active in [true, false] {
            fixture(false, false, 1, |_, _, id, _| {
                let list = lookup(id).unwrap();
                let item = list.search("txt", 0, || false).unwrap().items.remove(0);
                let folder =
                    Destination::capture(output.clone(), safe_copy::account().unwrap()).unwrap();
                if active {
                    let reviewed = scan_allow::test_item(output.to_str().unwrap());
                    scan_allow::remember_for_test(AllowScope::Installer, &[reviewed]);
                }
                safe_copy::probe::reset();
                let op = Operation::begin("member", id).unwrap();
                let report = retrieve(&list, &item.id, &folder, &op).unwrap();
                let reason = report.items[0].reason.as_deref();
                let files = fs::read_dir(&output).unwrap().count();
                let counts = safe_copy::probe::counts();
                println!("active={active} reason={reason:?} writes={counts:?} files={files}");
                if active {
                    assert_eq!(reason, Some("copy:scope"));
                    assert_eq!((counts, files), ([0; 4], 0));
                } else {
                    assert_eq!(report.items[0].state, safe_copy::State::Saved, "{reason:?}");
                    assert_eq!((counts, files), ([1, 6, 1, 1], 1));
                    assert_eq!(
                        fs::read(output.join("sample-000000.txt")).unwrap(),
                        b"item-0"
                    );
                }
            });
        }
    });
}
