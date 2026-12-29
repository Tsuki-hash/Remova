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

#[test]
fn incomplete_competitors_can_veto_but_never_authorize_an_export() {
    for code in [true, false] {
        let root = TempDir::new("editor-peer");
        crate::backup::apply_private_acl(&root).unwrap();
        let current = app(&root, code);
        let roaming = root.subdir("Roaming");
        let (sub, name, alias, image) = if code {
            (
                "Roaming/Code/User",
                "keybindings.json",
                "Microsoft Visual Studio Code",
                "Code.exe",
            )
        } else {
            (
                "Roaming/Notepad++",
                "shortcuts.xml",
                "Notepad++",
                "notepad++.exe",
            )
        };
        fs::write(root.subdir(sub).join(name), b"prefs").unwrap();
        let mut peer = current.clone();
        peer.registry_key.push('2');
        peer.name = alias.into();
        peer.install_location.clear();
        peer.version.clear();
        let check = |p: &InstalledApp| resolve(&current, &[current.clone(), p.clone()], &roaming);
        assert!(!supports(&peer));
        assert_eq!(check(&peer).unwrap_err(), AMBIGUOUS);
        peer.name = "unrelated".into();
        assert!(check(&peer).is_ok());
        for icon in [
            format!(r#""C:\Program Files\Editor\{image}",0"#),
            format!(r#"C:\a,b\{image},-1"#),
        ] {
            peer.display_icon = icon;
            assert_eq!(check(&peer).unwrap_err(), AMBIGUOUS);
        }
    }
}

#[test]
fn display_icon_and_uninstaller_agreement_protects_missing_install_location() {
    let root = TempDir::new("editor-owner");
    let mut row = app(&root, false);
    let base = PathBuf::from(&row.install_location);
    row.display_icon = format!(r#""{}",0"#, base.join("notepad++.exe").display());
    row.uninstall_string = format!(r#""{}""#, base.join("uninstall.exe").display());
    row.install_location.clear();
    let owners = crate::protection::Owners::from_rows(&[row], None, true);
    let protected = root.subdir("apps/Notepad++/save");
    assert!(owners.verify(protected.to_str().unwrap()).is_err());
    assert!(owners
        .verify(root.subdir("independent").to_str().unwrap())
        .is_ok());
}

#[test]
fn quiet_and_parameterized_uninstallers_veto_shared_locations_without_granting_export() {
    let root = TempDir::new("paired-root");
    let mut row = app(&root, false);
    let base = root.subdir("Other Vendor/App, One");
    let sub = base.join("settings");
    let sibling = root.subdir("Other Vendor/App, One Backup");
    fs::create_dir(&sub).unwrap();
    row.display_icon = format!(r#""{}",-1"#, base.join("notepad++.exe").display());
    row.install_location.clear();
    let exe = base.join("uninstall.exe");
    let quoted = format!(r#""{}" /S"#, exe.display());
    let unrelated = format!(r#""{}" /remove"#, sibling.join("uninstall.exe").display());
    for (normal, quiet, blocked) in [
        (quoted.as_str(), "", true),
        ("", quoted.as_str(), true),
        (unrelated.as_str(), quoted.as_str(), true),
        (quoted.as_str(), unrelated.as_str(), true),
        (unrelated.as_str(), "", false),
        (
            "msiexec.exe /x {11111111-1111-1111-1111-111111111111}",
            "",
            false,
        ),
        ("", "", false),
    ] {
        row.uninstall_string = normal.to_owned();
        row.quiet_uninstall_string = quiet.to_owned();
        let owners = crate::protection::Owners::from_rows(std::slice::from_ref(&row), None, true);
        assert_eq!(
            owners.verify(sub.to_str().unwrap()).is_err(),
            blocked,
            "{normal} {quiet}"
        );
        assert!(owners.verify(sibling.to_str().unwrap()).is_ok());
        assert!(crate::inventory::paired_install_root(&row, Some("notepad++.exe")).is_none());
    }
}
