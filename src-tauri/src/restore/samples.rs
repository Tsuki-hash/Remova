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
