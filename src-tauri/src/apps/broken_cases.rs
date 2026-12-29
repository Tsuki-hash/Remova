use super::*;
use crate::test_support::registry_mutations::{Mutation, Spy};
use crate::test_support::TempDir;

const ID: &str = "{11111111-1111-1111-1111-111111111111}";
const PRODUCT: &str =
    r"HKLM64\SOFTWARE\Classes\Installer\Products\11111111111111111111111111111111";

fn exercise(case: &str) {
    let dir = TempDir::new("broken-ownership");
    let location = dir.path().join("missing");
    let rules = dir.path().join("rules.json");
    let snapshot = dir.path().join("copy");
    let user = matches!(
        case,
        "user" | "cross" | "other_account" | "same_account" | "changed_account"
    );
    let hive = if user { "HKCU" } else { "HKLM64" };
    let target = InstalledApp {
        name: "Broken".into(),
        version: "1".into(),
        publisher: "Vendor".into(),
        registry_key: format!(r"{hive}\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{ID}"),
        install_location: location.to_string_lossy().into_owned(),
        source: hive.into(),
        uninstall_string: format!("MsiExec.exe /X{ID}"),
        quiet_uninstall_string: String::new(),
        estimated_size_kb: 0,
        display_icon: String::new(),
        install_date: String::new(),
    };
    let mut expected = broken_install_from(&target).unwrap();
    let product = BrokenKey {
        path: PRODUCT.into(),
        stamp: "7".into(),
    };
    let entry = BrokenKey {
        path: target.registry_key.clone(),
        stamp: "1".into(),
    };
    let mut approved = if user { vec![] } else { vec![product.clone()] };
    approved.push(entry);
    expected.cleanup = Some(approved.clone());
    let write_rules = |s: &str| std::fs::write(&rules, s).unwrap();
    let mut live = target.clone();
    let mut owners = Vec::new();
    let mut coverage = ScanCompleteness::complete();
    match case {
        "cross" | "sibling" | "unnamed" => {
            let mut other = live.clone();
            other.registry_key =
                r"HKLM32\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Healthy".into();
            other.source = "HKLM32".into();
            other.install_location = dir.path().to_string_lossy().into_owned();
            other.name = if case == "unnamed" {
                String::new()
            } else {
                "Healthy".into()
            };
            other.quiet_uninstall_string = other.uninstall_string.clone();
            other.uninstall_string.clear();
            owners.push(other);
        }
        "partial" => coverage.status = ScanStatus::Partial,
        "failed_root" => coverage.failed_roots.push("unreadable".into()),
        "name" => write_rules(r#"{"names":["Broken"]}"#),
        "publisher" => write_rules(r#"{"publishers":["Vendor"]}"#),
        "path" => write_rules(&serde_json::json!({"paths":[dir.path()]}).to_string()),
        "corrupt" => write_rules("{"),
        "version" => live.version = "2".into(),
        "location" => live.install_location.push_str("-new"),
        "time" => expected.cleanup.as_mut().unwrap().last_mut().unwrap().stamp = "0".into(),
        "no_scope" => expected.cleanup = None,
        "observing" => expected.observing = true,
        _ => {}
    }
    owners.push(live);
    let _inventory = inventory_test_support::use_source(move || (owners.clone(), coverage.clone()));
    let calls = Spy::new();
    let run = || {
        let lookup = |_: &BrokenInstall| {
            let mut product = product.clone();
            if case == "replacement" && snapshot.exists() {
                product.stamp = "8".into();
            }
            Ok(
                if matches!(
                    case,
                    "user" | "same_account" | "other_account" | "changed_account"
                ) || !calls.calls().is_empty()
                {
                    vec![]
                } else {
                    vec![product]
                },
            )
        };
        let backup = |_: &BrokenInstall, keys: &[BrokenKey]| -> Result<_, String> {
            if case == "backup_failure" {
                return Err("fixture backup failed".into());
            }
            std::fs::write(&snapshot, serde_json::to_vec(keys).unwrap()).unwrap();
            if case == "changed_account" {
                crate::safe_copy::probe::SHELL.set(Some("changed".into()));
            }
            if case == "repaired" {
                std::fs::create_dir(&location).unwrap();
            }
            if case == "new_ignore" {
                write_rules(r#"{"names":["Broken"]}"#);
            }
            let verify = |_: &str| -> Result<bool, String> {
                if case == "after_first" && !calls.calls().is_empty() {
                    write_rules(r#"{"names":["Broken"]}"#);
                }
                Ok(case != "changed_tree" && case != "bad_copy")
            };
            Ok((snapshot.to_string_lossy().into_owned(), verify))
        };
        cleanup_broken_with(
            &expected,
            case != "ordinary" && case != "user",
            lookup,
            backup,
        )
    };
    if case == "other_account" {
        crate::safe_copy::probe::SHELL.set(Some("other".into()));
    }
    let outcome = crate::ignore::with_test_ignore_path(rules.clone(), run);
    if case == "other_account" {
        crate::safe_copy::probe::SHELL.set(crate::safe_copy::account().ok());
        assert!(!snapshot.exists());
    }
    if case == "changed_account" {
        crate::safe_copy::probe::SHELL.set(crate::safe_copy::account().ok());
        assert!(snapshot.exists());
    }
    let actual = calls.calls();
    let wanted: Vec<String> = match case {
        "normal" | "user" | "same_account" => approved.iter().map(|x| x.path.clone()).collect(),
        "after_first" => vec![PRODUCT.into()],
        _ => vec![],
    };
    assert_eq!(
        actual,
        wanted
            .iter()
            .cloned()
            .map(Mutation::DeleteKey)
            .collect::<Vec<_>>(),
        "{case}"
    );
    if let Ok(report) = outcome {
        assert_eq!(report.removed, wanted, "{case}");
        assert_eq!(report.failed.len(), approved.len() - wanted.len(), "{case}");
        let saved: Vec<BrokenKey> =
            serde_json::from_slice(&std::fs::read(report.backup_dir).unwrap()).unwrap();
        assert_eq!(saved, approved);
    } else {
        assert!(wanted.is_empty(), "{case}");
    }
    if matches!(
        case,
        "partial"
            | "failed_root"
            | "cross"
            | "sibling"
            | "unnamed"
            | "name"
            | "publisher"
            | "path"
            | "corrupt"
            | "time"
            | "location"
            | "version"
            | "ordinary"
            | "no_scope"
    ) {
        assert!(!snapshot.exists(), "{case}");
    }
}

#[test]
fn the_repair_tool_cannot_offer_hidden_system_updates() {
    let dir = TempDir::new("repair-visibility");
    let mut target = fixture(dir.join("missing").to_string_lossy().into_owned());
    target.name = "Update for Fixture".into();
    let mut visible = vec![target.clone()];
    filter_visible_apps(&mut visible, &crate::ignore::IgnoreList::default());
    assert!(visible.is_empty());
    let _guard = inventory_test_support::use_source(move || {
        (vec![target.clone()], ScanCompleteness::complete())
    });
    crate::ignore::with_test_ignore_path(dir.join("ignore.json"), || {
        assert!(scan_broken_installs().items.is_empty());
    });
}

fn fixture(location: String) -> InstalledApp {
    InstalledApp {
        name: "Fixture".into(),
        publisher: "Vendor".into(),
        version: "2".into(),
        source: "HKLM32".into(),
        registry_key: format!(r"HKLM32\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{ID}"),
        install_location: location,
        uninstall_string: format!("MsiExec.exe /X{ID}"),
        quiet_uninstall_string: String::new(),
        display_icon: String::new(),
        install_date: String::new(),
        estimated_size_kb: 0,
    }
}

#[test]
fn shared_installer_product_and_redirected_registration_are_each_planned_once() {
    let dir = TempDir::new("product-views");
    let app = fixture(dir.join("absent").to_string_lossy().into_owned());
    let record = broken_install_from(&app).unwrap();
    let mut reads = vec![];
    let planned = broken::product_scopes(&record, |path| {
        reads.push(path.to_owned());
        Ok(Some(7))
    })
    .unwrap();
    assert_eq!(planned.len(), 1);
    assert_eq!(planned[0].path, PRODUCT);
    assert_eq!(reads, [PRODUCT]);
    assert!(broken::product_scopes(&record, |_| Ok(None))
        .unwrap()
        .is_empty());
    assert!(broken::product_scopes(&record, |_| Err("unreadable".into())).is_err());
    let lookup = |_: &BrokenInstall| broken::product_scopes(&record, |_| Ok(Some(7)));
    let _inventory = inventory_test_support::use_source(move || {
        (vec![app.clone()], ScanCompleteness::complete())
    });
    let keys = broken::scope(
        &record,
        std::slice::from_ref(&record.app),
        &ScanCompleteness::complete(),
        &lookup,
    )
    .unwrap();
    assert_eq!(keys[0].path, PRODUCT);
    assert_eq!(keys[1].path, record.app.registry_key);
}

#[test]
fn the_uninstall_operand_can_be_in_either_command_but_never_inferred() {
    let dir = TempDir::new("both-commands");
    let mut app = fixture(dir.join("missing").to_string_lossy().into_owned());
    app.quiet_uninstall_string = format!("MsiExec.exe /I{ID}");
    assert!(broken_install_from(&app).is_some());
    std::mem::swap(&mut app.uninstall_string, &mut app.quiet_uninstall_string);
    assert!(broken_install_from(&app).is_some());
    app.quiet_uninstall_string.clear();
    assert!(broken_install_from(&app).is_none());
    app.quiet_uninstall_string = "MsiExec.exe /X{11111111-1111-1111-1111-111111111112}".into();
    assert!(broken_install_from(&app).is_none());
}
#[test]
fn broken_checks_all_installations_and_failed_sources() {
    for case in [
        "cross",
        "sibling",
        "unnamed",
        "partial",
        "failed_root",
        "ordinary",
    ] {
        exercise(case);
    }
}
#[test]
fn broken_checks_rules_before_backup_and_each_key() {
    for case in [
        "name",
        "publisher",
        "path",
        "corrupt",
        "new_ignore",
        "after_first",
    ] {
        exercise(case);
    }
}
#[test]
fn broken_binds_review_to_source_and_verified_copy() {
    for case in [
        "location",
        "version",
        "time",
        "no_scope",
        "observing",
        "replacement",
        "changed_tree",
        "repaired",
        "bad_copy",
        "backup_failure",
    ] {
        exercise(case);
    }
}
#[test]
fn broken_removes_only_the_unchanged_reviewed_keys_once() {
    for case in ["normal", "user"] {
        exercise(case);
    }
}

#[test]
fn an_elevated_registry_backup_stays_in_the_same_interactive_account() {
    exercise("same_account");
    exercise("other_account");
    exercise("changed_account");
}
