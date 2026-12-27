//! Portable-app candidates (M4, read-only).
//!
//! A firewall rule names an executable that still exists, yet no installed
//! application claims that path — the shape of a portable app running from
//! an arbitrary folder. Cross-references two existing sources only; no new
//! probing beyond an existence check. Nothing here deletes or writes.

use serde::{Deserialize, Serialize};
use std::path::Path;

const RULE_CAP: usize = 10_000;
const RESULT_CAP: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortableCandidate {
    /// Executable path from the firewall rule (exists on disk).
    pub exe_path: String,
    /// Firewall rule display name that revealed the path.
    pub rule_name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortableScanResult {
    pub candidates: Vec<PortableCandidate>,
    #[serde(default)]
    pub omitted: u32,
    #[serde(default)]
    pub incomplete: bool,
}

/// Normalize ownership roots once. A rule only visits its own path components.
fn owner_roots(roots: &[String]) -> std::collections::HashSet<String> {
    roots
        .iter()
        .take_while(|_| !crate::scan_task::cancelled())
        .filter_map(|root| crate::fsutil::path_key(Path::new(root)))
        .collect()
}

fn claimed_by_install(lowercase_exe: &str, roots: &std::collections::HashSet<String>) -> bool {
    roots.contains(lowercase_exe)
        || lowercase_exe
            .match_indices('\\')
            .any(|(i, _)| roots.contains(&lowercase_exe[..i]))
}

/// Scan firewall rules for live executables no install record claims.
pub fn scan_portable_candidates() -> PortableScanResult {
    let stopped = || PortableScanResult {
        incomplete: true,
        ..Default::default()
    };
    if crate::scan_task::cancelled() {
        return stopped();
    }
    let inventory = crate::apps::scan_install_owners();
    if crate::scan_task::cancelled() {
        return stopped();
    }
    let (rules, incomplete) =
        crate::regscan::list_values_with_status(crate::firewall::FIREWALL_RULES_KEY, RULE_CAP);
    candidates_from_rules(rules, &inventory, incomplete)
}

fn candidates_from_rules(
    rules: Vec<(String, String)>,
    inventory: &crate::apps::InstallInventory,
    incomplete: bool,
) -> PortableScanResult {
    let roots = owner_roots(&inventory.install_roots);
    let mut candidates = std::collections::BTreeMap::new();
    for (value_name, raw) in rules {
        if crate::scan_task::cancelled() {
            break;
        }
        // Reuse the firewall parser for the App= field.
        let Some(rule) = crate::firewall::parse_rule_public(&value_name, &raw) else {
            continue;
        };
        let exe = rule.app_path;
        if exe.is_empty() {
            continue;
        }
        if !crate::fsutil::is_local_drive_path(&exe) {
            continue;
        }
        let Some(key) = crate::fsutil::path_key(Path::new(&exe)) else {
            continue;
        };
        if candidates.contains_key(&key)
            || claimed_by_install(&key, &roots)
            || !Path::new(&exe).is_file()
        {
            continue;
        }
        candidates.insert(
            key,
            PortableCandidate {
                exe_path: exe,
                rule_name: rule.rule_name,
            },
        );
    }
    PortableScanResult {
        omitted: candidates.len().saturating_sub(RESULT_CAP) as u32,
        candidates: candidates.into_values().take(RESULT_CAP).collect(),
        incomplete: incomplete
            || crate::scan_task::cancelled()
            || inventory.completeness.status != crate::scan_contract::ScanStatus::Complete,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_portable_check_does_not_build_an_owner_index() {
        let roots = vec![r"C:\Example\Editor".to_owned(), r"D:\Apps\Games".to_owned()];
        assert_eq!(owner_roots(&roots).len(), 2);
        let id = crate::scan_task::begin().unwrap();
        let mut built = usize::MAX;
        let result = crate::scan_task::run(id, || {
            crate::scan_task::cancel(id).unwrap();
            built = owner_roots(&roots).len();
        });
        assert_eq!(result.unwrap_err(), "scan:cancelled");
        assert_eq!(built, 0);
    }

    #[cfg(windows)]
    #[test]
    fn display_name_and_rule_id_never_replace_the_firewall_application_path() {
        let tmp = crate::test_support::TempDir::new("portable-label");
        let exe = tmp.join("editor.exe");
        std::fs::write(&exe, []).unwrap();
        let _source = crate::apps::inventory_test_support::use_source(|| {
            (vec![], crate::scan_contract::ScanCompleteness::complete())
        });
        let rules = vec![
            (
                "opaque-id".into(),
                format!("v2.0|Name=Inbound audio|App={}|", exe.display()),
            ),
            (
                "editor.exe".into(),
                format!(
                    "v2.0|Name=editor.exe|App={}|",
                    tmp.join("absent.exe").display()
                ),
            ),
        ];
        let result = candidates_from_rules(rules, &crate::apps::scan_install_owners(), false);
        assert_eq!(result.candidates.len(), 1);
        assert_eq!(result.candidates[0].exe_path, exe.to_str().unwrap());
        assert_eq!(result.candidates[0].rule_name, "Inbound audio");
    }

    #[test]
    #[cfg(windows)]
    fn counts_only_distinct_valid_executables_before_limiting_results() {
        let tmp = crate::test_support::TempDir::new("portable-unique");
        let rows: Vec<_> = (0..105)
            .map(|i| {
                let exe = tmp.join(format!("tool{i}.exe"));
                std::fs::write(&exe, []).unwrap();
                (
                    format!("rule{i}"),
                    format!("v2.0|App={}|Name=tool{i}|", exe.display()),
                )
            })
            .collect();
        let mut repeats = vec![rows[0].clone(); 100];
        repeats.extend_from_slice(&rows[1..3]);
        let mut invalid = rows[..100].to_vec();
        invalid.push(("other".into(), "v2.0|Name=incomplete|".into()));
        for (rules, count, omitted) in [(repeats, 3, 0), (invalid, 100, 0), (rows, 100, 5)] {
            let _source = crate::apps::inventory_test_support::use_source(|| {
                (vec![], crate::scan_contract::ScanCompleteness::complete())
            });
            let inventory = crate::apps::scan_install_owners();
            let result = candidates_from_rules(rules, &inventory, false);
            assert_eq!((result.candidates.len(), result.omitted), (count, omitted));
        }
    }

    #[cfg(windows)]
    #[test]
    fn raw_owner_roots_and_both_inventory_statuses_contribute_to_portable_results() {
        use crate::scan_contract::ScanCompleteness;
        let temp = crate::test_support::TempDir::new("portable-install-owners");
        let owned = temp.join("helper.exe");
        std::fs::write(&owned, []).unwrap();
        let rule = (
            "fixture".into(),
            format!("v2.0|App={}|Name=helper|", owned.display()),
        );
        for (state, partial) in [
            (ScanCompleteness::complete(), false),
            (ScanCompleteness::partial(2, vec!["HKLM64".into()]), true),
            (ScanCompleteness::cancelled(1), true),
        ] {
            let app: crate::apps::InstalledApp = serde_json::from_value(serde_json::json!({
                "name": "", "version": "1", "publisher": "", "install_location": temp.path(),
                "uninstall_string": "", "quiet_uninstall_string": "", "source": "HKCU",
                "registry_key": "fixture", "estimated_size_kb": 0, "install_date": "", "display_icon": ""
            })).unwrap();
            let _source = crate::apps::inventory_test_support::use_source(move || {
                (vec![app.clone()], state.clone())
            });
            let inventory = crate::apps::scan_install_owners();
            assert!(inventory.apps.is_empty());
            for firewall_partial in [false, true] {
                let result =
                    candidates_from_rules(vec![rule.clone()], &inventory, firewall_partial);
                assert!(result.candidates.is_empty());
                assert_eq!(result.incomplete, partial || firewall_partial);
            }
        }
    }

    #[test]
    #[cfg(windows)]
    fn mixed_separators_match_install_owners_and_deduplicate_rules() {
        let fixture = crate::test_support::TempDir::new("portable-slashes");
        let owned_dir = fixture.subdir("Installed");
        let owned = owned_dir.join("tool.exe");
        let portable = fixture.join("portable.exe");
        for file in [&owned, &portable] {
            std::fs::write(file, []).unwrap();
        }
        let owned_slashes = owned.to_string_lossy().replace('\\', "/");
        let portable_slashes = portable.to_string_lossy().replace('\\', "/");
        let rules = || {
            vec![
                (
                    "1".into(),
                    format!("v2.0|App={}|Name=installed|", owned.display()),
                ),
                (
                    "2".into(),
                    format!("v2.0|App={owned_slashes}|Name=installed|"),
                ),
                (
                    "3".into(),
                    format!("v2.0|App={portable_slashes}|Name=portable|"),
                ),
                (
                    "4".into(),
                    format!("v2.0|App={}|Name=portable|", portable.display()),
                ),
            ]
        };
        for root in [
            owned_dir.to_string_lossy().into_owned(),
            owned_dir.to_string_lossy().replace('\\', "/") + "/",
        ] {
            let app: crate::apps::InstalledApp = serde_json::from_value(serde_json::json!({
                "name": "", "version": "1", "publisher": "", "install_location": root,
                "uninstall_string": "", "quiet_uninstall_string": "", "source": "HKCU",
                "registry_key": "fixture", "estimated_size_kb": 0, "install_date": "", "display_icon": ""
            })).unwrap();
            let _source = crate::apps::inventory_test_support::use_source(move || {
                (
                    vec![app.clone()],
                    crate::scan_contract::ScanCompleteness::complete(),
                )
            });
            let inventory = crate::apps::scan_install_owners();
            let result = candidates_from_rules(rules(), &inventory, false);
            assert_eq!(result.candidates.len(), 1);
            assert_eq!(result.candidates[0].exe_path, portable_slashes);
        }
    }

    #[test]
    fn claim_matching_respects_boundaries() {
        let roots = owner_roots(&[
            r" C:\Program Files\App\ ".into(),
            r"D:\".into(),
            r"\\server\share".into(),
        ]);
        for (path, expected) in [
            (r"C:\Program Files\App\bin\x.exe", true),
            (r"C:\Program Files\Appx\bin\x.exe", false),
            (r"C:\Program Files\App", true),
            (r"D:\Portables\x.exe", true),
            (r"\\server\share\bin", true),
            (r"\\server\shared\bin", false),
        ] {
            assert_eq!(
                claimed_by_install(&path.to_lowercase(), &roots),
                expected,
                "{path}"
            );
        }
    }
}
