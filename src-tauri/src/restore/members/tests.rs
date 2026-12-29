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
                let member = &last.items[0];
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
    let operation = Operation::begin("member", "wait-on-vault").unwrap();
    let lock = crate::executor::CLEANUP_LOCK.lock().unwrap();
    std::thread::scope(|scope| {
        let t = scope
            .spawn(|| operation.locked(|| -> Result<(), String> { panic!("unexpected write") }));
        assert!(!crate::commands::backup_cmd::cancel_restore(
            "wait-on-vault".into()
        ));
        assert!(safe_copy::cancel_copy(
            "member".into(),
            "wait-on-vault".into()
        ));
        assert!(t.join().unwrap().is_err());
    });
    drop(lock);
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
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let thread = scope.spawn(|| {
                TEST_CLOCK.set(Some(list.expires - 1));
                list.live().unwrap();
                send.send(()).unwrap();
                barrier.wait();
                TEST_CLOCK.set(Some(list.expires));
                retrieve(&list, &page.items[0].id, &target, &op)
            });
            receive.recv().unwrap();
            barrier.wait();
            drop(guard);
            assert_eq!(thread.join().unwrap().unwrap_err(), "member:expired");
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
        let result = retrieve(&list, &page.items[0].id, &destination, &op).unwrap();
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
            for branch in page.items {
                let child = list.page(Some(&branch.id), None, || false).unwrap();
                let row = &child.items[0];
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
                let result = retrieve(&list, &row.id, &folder, &op).unwrap();
                assert_eq!(result.items[0].state, safe_copy::State::Saved);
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
