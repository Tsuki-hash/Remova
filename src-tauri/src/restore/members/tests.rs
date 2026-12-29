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
