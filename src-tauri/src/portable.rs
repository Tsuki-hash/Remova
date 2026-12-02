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

/// Pure cross-reference: the exe lives outside every install root. Paths are
/// compared case-insensitively at component boundaries.
fn claimed_by_install(exe_path: &str, install_roots: &[String]) -> bool {
    let exe = exe_path.to_lowercase();
    install_roots.iter().any(|root| {
        let r = root
            .trim()
            .to_lowercase()
            .trim_end_matches('\\')
            .to_string();
        !r.is_empty() && (exe.starts_with(&format!("{r}\\")) || exe == r)
    })
}

/// Scan firewall rules for live executables no install record claims.
pub fn scan_portable_candidates() -> PortableScanResult {
    let apps = crate::apps::scan_installed_inventory();
    let roots: Vec<String> = apps
        .iter()
        .map(|a| a.install_location.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    let (rules, incomplete) =
        crate::regscan::list_values_with_status(crate::firewall::FIREWALL_RULES_KEY, RULE_CAP);
    let mut result = candidates_from_rules(rules, &roots);
    result.incomplete = incomplete || crate::scan_task::cancelled();
    result
}

fn candidates_from_rules(rules: Vec<(String, String)>, roots: &[String]) -> PortableScanResult {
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
        let key = exe.to_lowercase();
        if candidates.contains_key(&key)
            || claimed_by_install(&exe, roots)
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
        incomplete: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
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
            let result = candidates_from_rules(rules, &[]);
            assert_eq!((result.candidates.len(), result.omitted), (count, omitted));
        }
    }

    #[test]
    fn claim_matching_respects_boundaries() {
        let roots = vec![r"C:\Program Files\App".to_string()];
        assert!(claimed_by_install(
            r"C:\Program Files\App\bin\x.exe",
            &roots
        ));
        assert!(!claimed_by_install(
            r"C:\Program Files\Appx\bin\x.exe",
            &roots
        ));
        assert!(!claimed_by_install(r"D:\Portables\x.exe", &roots));
        // Some install records point straight at the exe; equality claims it.
        assert!(claimed_by_install(r"C:\Program Files\App", &roots));
    }
}
