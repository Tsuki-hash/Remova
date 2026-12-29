use super::*;
use crate::test_support::TempDir;
use std::fs;

fn app(root: &Path, code: bool) -> InstalledApp {
    let (name, publisher, leaf, image) = if code {
        (
            "Microsoft Visual Studio Code (User)",
            "Microsoft Corporation",
            "Code",
            "Code.exe",
        )
    } else {
        (
            "Notepad++ (64-bit x64)",
            "Notepad++ Team",
            "Notepad++",
            "notepad++.exe",
        )
    };
    let path = root.join("apps").join(leaf);
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join(image), b"synthetic app").unwrap();
    InstalledApp {
        name: name.into(),
        publisher: publisher.into(),
        install_location: path.display().to_string(),
        version: "1.0".into(),
        source: if code { "HKCU" } else { "HKLM64" }.into(),
        registry_key: format!("Fixture\\{leaf}"),
        uninstall_string: "unused.exe".into(),
        quiet_uninstall_string: String::new(),
        estimated_size_kb: 0,
        install_date: String::new(),
        display_icon: String::new(),
    }
}

#[test]
fn only_default_files_from_an_unambiguous_registered_editor_are_available() {
    for code in [true, false] {
        let root = TempDir::new("editor");
        crate::backup::apply_private_acl(&root).unwrap();
        let current = app(&root, code);
        let other = app(&root, !code);
        let mut sibling = current.clone();
        sibling.registry_key.push_str("other");
        sibling.version.push('2');
        let roaming = root.subdir("Roaming");
        let dir = root.subdir(if code {
            "Roaming/Code/User"
        } else {
            "Roaming/Notepad++"
        });
        let name = if code {
            "keybindings.json"
        } else {
            "shortcuts.xml"
        };
        let source = dir.join(name);
        let invoke = |rows: &[InstalledApp]| resolve(&current, rows, &roaming);
        let normal = [current.clone(), other.clone()];
        fs::write(dir.join("credentials.db"), b"never read").unwrap();
        fs::write(root.join(name), b"decoy").unwrap();
        assert_eq!(invoke(&normal).unwrap_err(), ABSENT);
        fs::write(&source, b"shortcuts").unwrap();
        let initial = invoke(&normal).unwrap();
        assert_eq!(initial.file, source);
        assert_eq!(invoke(&[current.clone(), sibling]).unwrap_err(), AMBIGUOUS);
        assert!(invoke(std::slice::from_ref(&other)).is_err());
        fs::write(&source, b"changed and longer").unwrap();
        assert_ne!(initial, invoke(&normal).unwrap());
        let portable = Path::new(&current.install_location).join(if code {
            "data"
        } else {
            "doLocalConf.xml"
        });
        fs::write(&portable, b"portable").unwrap();
        assert_eq!(invoke(&normal).unwrap_err(), UNSUPPORTED);
        fs::remove_file(portable).unwrap();
        fs::create_dir_all(dir.join(if code {
            "profiles/other"
        } else {
            "cloud/other"
        }))
        .unwrap();
        assert_eq!(invoke(&normal).unwrap_err(), AMBIGUOUS);
        assert_eq!(fs::read(root.join(name)).unwrap(), b"decoy");
        assert_eq!(fs::read(dir.join("credentials.db")).unwrap(), b"never read");
        assert_eq!(fs::read(&source).unwrap(), b"changed and longer");
        println!("file={name} missing={ABSENT} duplicate={AMBIGUOUS} portable={UNSUPPORTED} redirected={AMBIGUOUS} decoy=unchanged");
    }
}

#[test]
fn export_revokes_the_previous_batch_grant_without_losing_registration_identity() {
    let root = TempDir::new("dispatch");
    let current = app(&root, true);
    let sample = current.clone();
    let _source = crate::apps::inventory_test_support::use_source(move || {
        (
            vec![sample.clone()],
            crate::scan_contract::ScanCompleteness::complete(),
        )
    });
    crate::executor::dispatch::check_export_pause(&current);
}

#[test]
fn a_copy_request_is_owned_cancelled_and_retired_independently() {
    let active = crate::safe_copy::Operation::begin("config", "single-test").unwrap();
    assert!(crate::safe_copy::Operation::begin("config", "single-test").is_err());
    assert!(!crate::safe_copy::cancel_copy(
        "member".into(),
        "single-test".into()
    ));
    assert!(!active.stopped());
    assert!(crate::safe_copy::cancel_copy(
        "config".into(),
        "single-test".into()
    ));
    assert!(active.stopped());
    drop(active);
    assert!(!crate::safe_copy::cancel_copy(
        "config".into(),
        "single-test".into()
    ));
}
