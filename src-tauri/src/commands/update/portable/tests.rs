use super::*;
use crate::test_support::TempDir;
use std::fs;

fn next_version() -> String {
    let patch = env!("CARGO_PKG_VERSION_PATCH").parse::<u64>().unwrap() + 1;
    format!(
        "{}.{}.{patch}",
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR")
    )
}

fn archive(names: &[&str], version: &str) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for name in names {
        writer
            .start_file(
                *name,
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated),
            )
            .unwrap();
        let data = match *name {
            "Remova.exe" => b"MZ portable fixture".to_vec(),
            "PORTABLE.txt" => notice(version),
            _ => b"new version".to_vec(),
        };
        writer.write_all(&data).unwrap();
    }
    writer.finish().unwrap().into_inner()
}
fn layout() -> TempDir {
    let root = TempDir::new("portable-update");
    for (name, bytes) in [
        ("Remova.exe", b"initial image".as_slice()),
        ("PORTABLE.txt", &notice(CURRENT)),
        ("LICENSE", LICENSE),
        ("THIRD-PARTY-NOTICES.md", NOTICES),
        ("personal.txt", b"untouched"),
    ] {
        fs::write(root.join(name), bytes).unwrap();
    }
    root
}

#[test]
fn portable_preserves_the_entire_old_distribution_and_user_files() {
    let root = layout();
    let exe = root.join("Remova.exe");
    let id = identity(&exe).unwrap();
    assert_ne!(notice(CURRENT), notice(&next_version()));
    let previous = NAMES.map(|name| fs::read(root.join(name)).unwrap());
    let zip = archive(&NAMES, &next_version());
    assert!(recognize(&exe, id));
    replace(&exe, id, &zip, &next_version()).unwrap();
    assert!(fs::read(&exe).unwrap().starts_with(b"MZ"));
    assert_eq!(
        fs::read(root.join("PORTABLE.txt")).unwrap(),
        notice(&next_version())
    );
    for (name, data) in NAMES.iter().zip(previous) {
        assert_eq!(fs::read(root.join(backup_name(name))).unwrap(), data);
    }
    assert_eq!(fs::read(root.join("personal.txt")).unwrap(), b"untouched");
    assert!(!recognize(&exe, id));
    assert!(replace(&exe, id, &zip, &next_version()).is_err());
}

#[test]
fn portable_late_failure_rolls_back_every_completed_rename() {
    for conflict in NAMES {
        let root = layout();
        let exe = root.join("Remova.exe");
        let id = identity(&exe).unwrap();
        let prior = NAMES.map(|n| fs::read(root.join(n)).unwrap());
        let collision = root.join(backup_name(conflict));
        fs::write(&collision, b"foreign").unwrap();
        assert!(replace(&exe, id, &archive(&NAMES, &next_version()), &next_version()).is_err());
        for (name, data) in NAMES.iter().zip(prior) {
            assert_eq!(fs::read(root.join(name)).unwrap(), data);
        }
        assert_eq!(fs::read(&collision).unwrap(), b"foreign");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 6);
    }
}

#[test]
fn portable_rejects_wrong_archives_changed_sources_and_modified_neighbors() {
    let zip = archive(&NAMES, &next_version());
    let root = layout();
    let exe = root.join("Remova.exe");
    let id = identity(&exe).unwrap();
    let mut damaged = zip.clone();
    let start = zip::ZipArchive::new(std::io::Cursor::new(&zip))
        .unwrap()
        .by_name("LICENSE")
        .unwrap()
        .data_start()
        .unwrap() as usize;
    damaged[start] ^= 0x10;
    for bad in [
        &damaged[..],
        &zip[..13],
        &archive(&NAMES, "9.0.0"),
        &archive(&["../other", "Remova.exe"], &next_version()),
        &archive(&NAMES[..3], &next_version()),
    ] {
        assert!(replace(&exe, id, bad, &next_version()).is_err());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 5);
    }
    for name in ["uninstall.exe", ".remova-install-channel"] {
        fs::write(root.join(name), b"foreign").unwrap();
        assert!(!recognize(&exe, id));
        assert!(replace(&exe, id, &zip, &next_version()).is_err());
        fs::remove_file(root.join(name)).unwrap();
    }
    fs::hard_link(&exe, root.join("linked.exe")).unwrap();
    assert!(replace(&exe, id, &zip, &next_version()).is_err());
    fs::remove_file(root.join("linked.exe")).unwrap();
    fs::write(root.join("LICENSE"), b"user edited").unwrap();
    assert!(replace(&exe, id, &zip, &next_version()).is_err());
    assert_eq!(fs::read(root.join("LICENSE")).unwrap(), b"user edited");
    fs::write(root.join("LICENSE"), LICENSE).unwrap();
    fs::rename(&exe, root.join("original")).unwrap();
    fs::write(&exe, b"new owner").unwrap();
    assert!(replace(&exe, id, &zip, &next_version()).is_err());
    assert_eq!(fs::read(&exe).unwrap(), b"new owner");
    assert_eq!(fs::read(root.join("original")).unwrap(), b"initial image");
}

#[test]
fn portable_can_update_the_executable_while_it_is_running() {
    const CHILD: &str = "REMOVA_SELF_RENAME_FIXTURE";
    if let Some(root) = std::env::var_os(CHILD) {
        let exe = std::env::current_exe().unwrap();
        assert_eq!(exe.file_name().unwrap(), "Remova.exe");
        assert_eq!(exe.parent().unwrap(), Path::new(&root));
        assert!(exe.parent().unwrap().starts_with(std::env::temp_dir()));
        assert_eq!(
            fs::read(exe.with_file_name("personal.txt")).unwrap(),
            b"untouched"
        );
        let id = identity(&exe).unwrap();
        replace(&exe, id, &archive(&NAMES, &next_version()), &next_version()).unwrap();
        println!("portable running image replaced");
        return;
    }
    let root = layout();
    let exe = root.join("Remova.exe");
    fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
    let original = identity(&exe).unwrap();
    let result = std::process::Command::new(&exe)
        .env(CHILD, root.path())
        .args([
            "--exact",
            std::thread::current().name().unwrap(),
            "--nocapture",
        ])
        .output()
        .unwrap();
    assert!(
        result.status.success()
            && String::from_utf8_lossy(&result.stdout).contains("portable running image replaced"),
        "{} {}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        identity(&root.join(backup_name("Remova.exe"))).unwrap(),
        original
    );
    assert_ne!(identity(&exe).unwrap(), original);
}
