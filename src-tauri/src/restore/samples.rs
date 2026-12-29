//! Real files with synthetic contents. Never use the system vault or a vendor profile.
use super::*;
use crate::{fsutil, path_seal, test_support::TempDir};
use std::collections::BTreeMap;

pub(super) fn session(
    root: &Path,
    name: &str,
    folders: bool,
    legacy: bool,
    count: usize,
) -> PathBuf {
    let dir = root.join(name);
    let files = dir.join("files");
    fs::create_dir_all(&files).unwrap();
    let mut map = BTreeMap::new();
    let mut entries = BTreeMap::new();
    let original = root.join("original");
    if folders {
        for key in ["left", "right"] {
            fs::create_dir(files.join(key)).unwrap();
            map.insert(key.to_owned(), original.join(key).display().to_string());
            entries.insert(format!("files/{key}"), None);
        }
    }
    for n in 0..count {
        let leaf = format!("sample-{n:06}.txt");
        let key = if folders {
            format!("left/{leaf}")
        } else {
            map.insert(leaf.clone(), original.join(&leaf).display().to_string());
            leaf
        };
        fs::write(files.join(&key), format!("item-{n}")).unwrap();
        let digest = path_seal::publication_file_digest(&files.join(&key)).unwrap();
        entries.insert(format!("files/{key}"), Some(digest));
    }
    if folders {
        let rel = "files/right/sample-000000.txt";
        fs::write(dir.join(rel), b"other").unwrap();
        entries.insert(
            rel.to_owned(),
            Some(path_seal::publication_file_digest(&dir.join(rel)).unwrap()),
        );
    }
    fs::write(
        files.join("path_map.json"),
        serde_json::to_vec(&map).unwrap(),
    )
    .unwrap();
    if legacy {
        let digests = entries
            .into_iter()
            .filter_map(|(k, v)| Some((k, v?)))
            .collect();
        path_seal::write_seal_with_files(&dir, "", &map, &Default::default(), Some(digests))
            .unwrap();
    } else {
        let digest = path_seal::write_file_manifest(&dir, &entries).unwrap();
        path_seal::write_seal_with_manifest(&dir, &map, &Default::default(), digest).unwrap();
    }
    dir
}

#[test]
fn both_inventory_formats_have_real_members_past_the_preview_limit() {
    let root = TempDir::new("member-pages");
    let _store = path_seal::TestStore::new(root.join("seals"));
    for legacy in [false, true] {
        for folders in [false, true] {
            let name = format!("1800000000_{legacy}_{folders}");
            let dir = session(&root, &name, folders, legacy, 201);
            let p = preview_session(&name, &dir).unwrap();
            assert_eq!(p.entries.len(), if folders { 2 } else { 200 });
            assert!(!p.manual_file_restore);
            let inputs = validate_session(&dir, || false).unwrap();
            let entries = match inputs.inventory.unwrap() {
                payload::Inventory::LegacyFiles(m) => m,
                payload::Inventory::Complete(m) => {
                    m.into_iter().filter_map(|(k, v)| Some((k, v?))).collect()
                }
            };
            assert_eq!(entries.len(), 201 + usize::from(folders));
            for (rel, digest) in entries {
                assert_eq!(
                    path_seal::publication_file_digest(&dir.join(rel)).unwrap(),
                    digest
                );
            }
            assert_eq!(session_expiry(&dir, &name, 7), Some(1_800_604_800));
            assert!(!root.join("original").exists());
        }
    }
}

#[test]
fn hard_links_share_identity_but_identical_bytes_and_path_prefixes_do_not() {
    let root = TempDir::new("meter");
    let first = root.subdir("Cache").join("a");
    let other = root.subdir("Cache2").join("a");
    let link = root.join("second-name");
    fs::write(&first, b"x").unwrap();
    fs::write(&other, b"x").unwrap();
    fs::hard_link(&first, &link).unwrap();
    let id = |path: &Path| fsutil::object_identity(&fs::File::open(path).unwrap()).unwrap();
    assert_eq!(id(&link), id(&first));
    assert_ne!(id(&other), id(&first));
    assert!(!other.starts_with(first.parent().unwrap()));
    assert_eq!(
        fs::metadata(&other).unwrap().len() + fs::metadata(&first).unwrap().len(),
        2
    );
}

#[test]
#[ignore = "isolated timing samples, run serially with --nocapture"]
fn isolated_measurements() {
    use crate::protection::tree::{Budget, Tree};
    use std::time::Instant;
    fn time<T>(name: &str, mut task: impl FnMut() -> T) {
        std::hint::black_box(task());
        let mut us = Vec::new();
        for _ in 0..20 {
            let start = Instant::now();
            std::hint::black_box(task());
            us.push(start.elapsed().as_micros());
        }
        println!("sample {name} us {us:?}");
    }
    let root = TempDir::new("component-data");
    let _store = path_seal::TestStore::new(root.join("seals"));
    let name = "1800000000_baseline";
    let dir = session(&root, name, true, false, 201);
    time("preview201", || preview_session(name, &dir).unwrap());
    let cache = root.subdir("Cache");
    crate::ignore::with_test_ignore_path(root.join("ignore.json"), || {
        for n in 1..=8193 {
            fs::write(cache.join(format!("{n:06}.bin")), b"c").unwrap();
            if matches!(n, 4999..=5001) {
                time(&format!("estimate{n}"), || {
                    let (kb, capped) = crate::dirsize::walk_size_kb_capped(&cache);
                    assert_eq!(capped, n >= 5000);
                    assert_eq!(kb, 5);
                });
            }
            if matches!(n, 8191..=8193) {
                let started = Instant::now();
                let t = Tree::inspect(&cache, &mut Budget::new());
                println!(
                    "protection {n} observed {} blocked {:?} us {}",
                    t.members.len(),
                    t.blocked(),
                    started.elapsed().as_micros()
                );
                if n > 8192 {
                    assert!(t.blocked().is_some());
                }
            }
        }
    });
    let records: Vec<_> = (0..2000)
        .map(|n| {
            (
                format!("{{abcdef00-1111-2222-3333-{n:012}}}"),
                "Example".to_owned(),
                String::new(),
                Some(n >= 200),
            )
        })
        .collect();
    let codes = records.iter().map(|r| r.0.to_uppercase()).collect();
    time("products2000", || {
        let rows = crate::msiconsistency::reconcile(&records, &codes, &codes);
        assert_eq!(rows.len(), 2000);
        assert_eq!(
            rows.iter()
                .filter(|r| r.class == "missing_location")
                .count(),
            200
        );
    });
}

#[test]
fn process_exit_distinguishes_rename_keep_and_acknowledgement() {
    const CHILD: &str = "REMOVA_TEST_PUBLICATION_PARENT";
    const CONTENT: &[u8] = br#"[{"key":"ctrl+shift+0","command":"editor.action.formatDocument"}]"#;
    if let Some(value) = std::env::var_os(CHILD) {
        let root = PathBuf::from(value);
        assert_eq!(root.parent(), Some(std::env::temp_dir().as_path()));
        assert!(root
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("remova_exit-"));
        let pins = fsutil::pin_local_scan_path(&root).unwrap();
        let dir = pins.last().unwrap();
        let mut file = publish::create_temporary_file(dir, "staged".as_ref(), 0).unwrap();
        publish::check_temporary_publication(&file).unwrap();
        file.write_all(CONTENT).unwrap();
        file.sync_all().unwrap();
        publish::commit_file(&file, "keybindings.json".as_ref()).unwrap();
        let at = std::env::var("REMOVA_TEST_COMMIT_POINT").unwrap();
        if at == "rename" {
            std::process::exit(23);
        }
        publish::keep_published_entry(&file).unwrap();
        if at == "keep" {
            std::process::exit(23);
        }
        drop(file);
        assert_eq!(fs::read(root.join("keybindings.json")).unwrap(), CONTENT);
        std::process::exit(23);
    }
    for (point, count) in [("rename", 0), ("keep", 1), ("ack", 1)] {
        let root = TempDir::new("exit-copy");
        crate::backup::apply_private_acl(&root).unwrap();
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "restore::samples::process_exit_distinguishes_rename_keep_and_acknowledgement",
            ])
            .env(CHILD, root.path())
            .env("REMOVA_TEST_COMMIT_POINT", point)
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(23));
        let target = root.join("keybindings.json");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), count, "{point}");
        if count == 1 {
            assert_eq!(fs::read(&target).unwrap(), CONTENT);
        }
        assert!(!root.join("staged").exists());
        println!("checkpoint {point}: {count} final, no staging file");
    }
}

#[test]
fn separate_cache_roots_can_change_ownership_without_changing_file_identity() {
    use crate::protection::ProtectedRoots;
    let root = TempDir::new("cache-owners");
    let cache = root.subdir("Cache");
    let mine = root.subdir("Cache/Code");
    let shared = root.subdir("Cache/Other");
    let user = root.subdir("Data");
    fs::write(mine.join("entry"), b"cache").unwrap();
    fs::write(user.join("save.db"), b"save").unwrap();
    let id = fsutil::local_directory_id(&mine).unwrap();
    let initial = ProtectedRoots::collect([shared.to_str().unwrap()].into_iter());
    assert!(initial.verify(mine.to_str().unwrap()).is_ok());
    assert!(initial.verify(cache.to_str().unwrap()).is_err());
    let later =
        ProtectedRoots::collect([shared.to_str().unwrap(), mine.to_str().unwrap()].into_iter());
    assert!(later.verify(mine.to_str().unwrap()).is_err());
    assert_eq!(fsutil::local_directory_id(&mine).unwrap(), id);
    assert_eq!(fs::read(mine.join("entry")).unwrap(), b"cache");
    assert_eq!(fs::read(user.join("save.db")).unwrap(), b"save");
}

fn reviewed_session_replacement(delete: bool, same_content: bool) {
    let _guard = crate::backup::lock_backup_env();
    let root = TempDir::new("reviewed-vault");
    crate::backup::apply_private_acl(&root).unwrap();
    let vault = root.subdir("vault");
    let original = root.subdir("vault/original");
    let _vault = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", &vault);
    let _seals = path_seal::TestStore::new(root.join("seals"));
    let mutations = crate::test_support::registry_mutations::Spy::new();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let name = format!("{stamp}_sample");
    let first = session(&vault, &name, false, false, 1);
    let preview = preview_by_name(&name).unwrap();
    assert_eq!(preview.files, 1);
    let old = root.join("preserved");
    fs::rename(&first, &old).unwrap();
    let count = if same_content { 1 } else { 2 };
    let other = session(&vault, &name, false, false, count);
    assert_eq!(validate_session(&other, || false).unwrap().map.len(), count);
    let apply = |review: &RestorePreview| {
        if delete {
            delete_reviewed(&name, SessionStatus::Verified, &review.review_version)
        } else {
            restore_reviewed(&name, &review.review_version).map(|_| ())
        }
    };
    let writes = std::rc::Rc::new(std::cell::Cell::new(0));
    let closed = writes.clone();
    let result = fsutil::with_delete_observer(
        move |_, removed| {
            if removed {
                closed.set(closed.get() + 1);
            }
        },
        || apply(&preview),
    );
    println!(
        "delete={delete} same_content={same_content} closed={} replacement_exists={} restored={}",
        writes.get(),
        other.is_dir(),
        fs::read_dir(&original).unwrap().count()
    );
    assert!(result.is_err());
    assert_eq!(writes.get(), 0);
    assert_eq!(fs::read_dir(&original).unwrap().count(), 0);
    assert_eq!(
        fs::read(old.join("files/sample-000000.txt")).unwrap(),
        b"item-0"
    );
    assert_eq!(
        fs::read(other.join("files/sample-000000.txt")).unwrap(),
        b"item-0"
    );
    assert!(mutations.calls().is_empty());
    let fresh = preview_by_name(&name).unwrap();
    assert_eq!(fresh.files, count);
    apply(&fresh).unwrap();
    assert_eq!(other.exists(), !delete);
    assert_eq!(
        fs::read_dir(&original).unwrap().count(),
        if delete { 0 } else { count }
    );
    if !delete {
        assert_eq!(
            fs::read(original.join("sample-000000.txt")).unwrap(),
            b"item-0"
        );
    }
    assert!(mutations.calls().is_empty());
}
#[test]
fn a_reviewed_restore_rejects_a_replaced_session() {
    for same_content in [false, true] {
        reviewed_session_replacement(false, same_content);
    }
}
#[test]
fn a_reviewed_deletion_rejects_a_replaced_session() {
    for same_content in [false, true] {
        reviewed_session_replacement(true, same_content);
    }
}

#[test]
fn reviewed_version_rejects_resealed_legacy_and_replaced_empty_sessions() {
    let _guard = crate::backup::lock_backup_env();
    let root = TempDir::new("reviewed-empty");
    crate::backup::apply_private_acl(&root).unwrap();
    let vault = root.subdir("vault");
    let _vault = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", &vault);
    let _seals = path_seal::TestStore::new(root.join("seals"));
    let mutations = crate::test_support::registry_mutations::Spy::new();
    let name = "1700000000_empty";
    let shell = root.subdir("vault/1700000000_empty");
    let listed = || {
        list_session_info()
            .unwrap()
            .into_iter()
            .find(|r| r.name == name)
            .unwrap()
            .review_version
            .unwrap()
    };
    let old = listed();
    fs::rename(&shell, root.join("preserved")).unwrap();
    fs::create_dir_all(shell.join("files")).unwrap();
    assert_eq!(
        delete_reviewed(name, SessionStatus::Unsealed, &old).unwrap_err(),
        review::CHANGED
    );
    assert!(shell.join("files").is_dir());
    let current = listed();
    assert_ne!(current, old);
    delete_reviewed(name, SessionStatus::Unsealed, &current).unwrap();
    assert!(!shell.exists());
    assert!(root.join("preserved").is_dir());
    let name = "1700000000_path";
    let dir = root.subdir("vault/1700000000_path");
    let bytes = serde_json::to_vec(&crate::backup::PathSnapshot::default()).unwrap();
    fs::write(dir.join("path.json"), &bytes).unwrap();
    let digests = BTreeMap::from([("path.json".to_owned(), path_seal::map_digest(&bytes))]);
    let reseal = || path_seal::write_seal(&dir, "", &BTreeMap::new(), &digests).unwrap();
    reseal();
    let old = preview_by_name(name).unwrap();
    assert!(old.member_version.is_none());
    reseal();
    for version in ["", "invalid", &old.review_version] {
        assert_eq!(
            restore_reviewed(name, version).unwrap_err(),
            review::CHANGED
        );
        assert_eq!(
            delete_reviewed(name, SessionStatus::Verified, version).unwrap_err(),
            review::CHANGED
        );
        assert_eq!(fs::read(dir.join("path.json")).unwrap(), bytes);
    }
    let fresh = preview_by_name(name).unwrap();
    assert_ne!(fresh.review_version, old.review_version);
    restore_reviewed(name, &fresh.review_version).unwrap();
    delete_reviewed(name, SessionStatus::Verified, &fresh.review_version).unwrap();
    assert!(!dir.exists());
    assert!(mutations.calls().is_empty());
}

#[test]
fn reviewed_operations_recheck_after_waiting_for_another_writer() {
    let _guard = crate::backup::lock_backup_env();
    let root = TempDir::new("reviewed-wait");
    crate::backup::apply_private_acl(&root).unwrap();
    let vault = root.subdir("vault");
    let _vault = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", &vault);
    let _seals = path_seal::TestStore::new(root.join("seals"));
    let mutations = crate::test_support::registry_mutations::Spy::new();
    for delete in [true, false] {
        let name = format!("1700000000_{delete}");
        let dir = session(&vault, &name, false, true, 1);
        let version = preview_by_name(&name).unwrap().review_version;
        let locked = crate::executor::CLEANUP_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let key = &name;
            let pending = scope.spawn(move || {
                crate::executor::FIRST_WAIT.set(Some(Box::new(move || tx.send(()).unwrap())));
                if delete {
                    delete_reviewed(key, SessionStatus::Verified, &version)
                } else {
                    restore_reviewed(key, &version).map(|_| ())
                }
            });
            rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
            fs::rename(&dir, root.join(&name)).unwrap();
            session(&vault, &name, false, true, 2);
            drop(locked);
            assert_eq!(pending.join().unwrap().unwrap_err(), review::CHANGED);
        });
        assert!(!vault.join("original").exists());
        assert_eq!(
            fs::read(dir.join("files/sample-000001.txt")).unwrap(),
            b"item-1"
        );
        assert_eq!(
            fs::read(root.join(&name).join("files/sample-000000.txt")).unwrap(),
            b"item-0"
        );
        let fresh = preview_by_name(&name).unwrap();
        delete_reviewed(&name, SessionStatus::Verified, &fresh.review_version).unwrap();
        assert!(!dir.exists());
    }
    assert!(mutations.calls().is_empty());
}
