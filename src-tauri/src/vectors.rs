//! Installation vectors (M4E.2, read-only) — one display name can exist as a
//! per-machine MSI, a per-user Inno install, an MSIX package, a global CLI
//! package or a standalone service. The inventory keeps every record separate
//! already; this grouping makes the vectors visible so "uninstall X" can be
//! scoped to the vector the user actually means.
//!
//! Grouping is display-only: it never merges authorization identities, and
//! per-user records are never folded into per-machine ones (the existing
//! `dedup_same_products` rule still holds).

use std::collections::HashMap;

use crate::apps::InstalledApp;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallationVector {
    /// Stable identity: scan source + registry key / package full name. The UI
    /// echoes it back only for display; deletion still goes through the
    /// per-record commands with their own fresh-scan checks.
    pub vector_id: String,
    /// Scan source: HKLM64 / HKLM32 / HKCU / Store.
    pub source: String,
    pub name: String,
    pub version: String,
    pub install_location: String,
    pub registry_key: String,
    #[serde(default)]
    pub estimated_size_kb: i64,
    /// True when this record installs per-user (HKCU / Store for the current
    /// user): no elevation needed for its own uninstaller.
    pub per_user: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProductFamily {
    /// Lowercased product name — the display grouping key.
    pub family: String,
    pub vectors: Vec<InstallationVector>,
}

pub fn vector_id_of(app: &InstalledApp) -> String {
    format!("{}|{}", app.source, app.registry_key)
}

fn vector_of(app: &InstalledApp) -> InstallationVector {
    InstallationVector {
        vector_id: vector_id_of(app),
        source: app.source.clone(),
        name: app.name.clone(),
        version: app.version.clone(),
        install_location: app.install_location.clone(),
        registry_key: app.registry_key.clone(),
        estimated_size_kb: app.estimated_size_kb,
        per_user: app.source.eq_ignore_ascii_case("HKCU")
            || app.source.eq_ignore_ascii_case("Store"),
    }
}

/// Group the inventory into product families by lowercased name. Pure, so the
/// grouping (and its per-user flag) is testable without a real inventory.
pub fn group_families(apps: &[InstalledApp]) -> Vec<ProductFamily> {
    let mut grouped: HashMap<String, Vec<InstallationVector>> = HashMap::new();
    for app in apps {
        let family_key = app.name.trim().to_lowercase();
        if family_key.is_empty() {
            continue;
        }
        grouped.entry(family_key).or_default().push(vector_of(app));
    }
    let mut families: Vec<ProductFamily> = grouped
        .into_iter()
        .map(|(family, mut vectors)| {
            vectors.sort_by(|a, b| a.vector_id.cmp(&b.vector_id));
            ProductFamily { family, vectors }
        })
        .collect();
    families.sort_by(|a, b| a.family.cmp(&b.family));
    families
}

/// Scan coverage is independent of whether names may be displayed.
#[derive(Debug, Serialize)]
pub struct VectorInventory {
    pub items: Vec<ProductFamily>,
    pub completeness: crate::scan_contract::ScanCompleteness,
    pub rules_unavailable: bool,
}

pub fn scan_install_vectors() -> VectorInventory {
    let (apps, completeness) = crate::apps::scan_installed_inventory_with_completeness();
    let cancelled = || VectorInventory {
        rules_unavailable: true,
        items: Vec::new(),
        completeness: crate::scan_contract::ScanCompleteness::cancelled(0),
    };
    if crate::scan_task::cancelled() {
        return cancelled();
    }
    // Group before projection. Neither a hidden installation nor an
    // unreadable rules file may turn multiple installations into one.
    let rules = crate::ignore::load_checked().ok();
    let hidden: std::collections::HashSet<_> = apps
        .iter()
        .take_while(|_| !crate::scan_task::cancelled())
        .filter(|app| {
            rules
                .as_ref()
                .is_none_or(|list| crate::ignore::require_visible_app(list, app).is_err())
        })
        .map(vector_id_of)
        .collect();
    if crate::scan_task::cancelled() {
        return cancelled();
    }
    let mut items = group_families(&apps);
    for (index, group) in items.iter_mut().enumerate() {
        if crate::scan_task::cancelled() {
            return cancelled();
        }
        for (n, row) in group.vectors.iter_mut().enumerate() {
            if hidden.contains(&row.vector_id) {
                row.name.clear();
                row.version.clear();
                row.install_location.clear();
                row.registry_key.clear();
                row.vector_id = format!("hidden-{index}-{n}");
            }
        }
        if group.vectors.iter().all(|v| v.name.is_empty()) {
            group.family.clear();
        }
    }
    VectorInventory {
        rules_unavailable: rules.is_none(),
        items,
        completeness,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derived_install_scans_preserve_registry_coverage() {
        use crate::scan_contract::ScanCompleteness;
        for expected in [
            ScanCompleteness::complete(),
            ScanCompleteness::partial(3, vec!["HKCU".into()]),
            ScanCompleteness::failed("HKLM64".into()),
        ] {
            let state = expected.clone();
            let _inventory = crate::apps::inventory_test_support::use_source(move || {
                (Vec::new(), state.clone())
            });
            let broken = crate::apps::scan_broken_installs();
            let vectors = scan_install_vectors();
            assert!(broken.items.is_empty() && vectors.items.is_empty());
            assert_eq!(broken.completeness, expected);
            assert_eq!(vectors.completeness, expected);
        }
    }

    fn app(name: &str, source: &str, key: &str, version: &str, loc: &str) -> InstalledApp {
        InstalledApp {
            name: name.into(),
            version: version.into(),
            publisher: String::new(),
            install_location: loc.into(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            source: source.into(),
            registry_key: key.into(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        }
    }

    #[test]
    fn vectors_keep_shared_evidence_without_revealing_ignored_identities() {
        let temp = crate::test_support::TempDir::new("private-vectors");
        let file = temp.join("rules.json");
        crate::ignore::with_test_ignore_path(file.clone(), || {
            let mut hidden = app(
                "HiddenFamily",
                "HKCU",
                "private-registration",
                "1",
                r"C:\Fixture\Private",
            );
            hidden.publisher = "Private Company".into();
            let mut sibling = hidden.clone();
            sibling.name = "Visible".into();
            sibling.registry_key = "private-sibling".into();
            let public = app(
                "Visible",
                "HKLM64",
                "ordinary-key",
                "2",
                r"C:\Fixture\Public",
            );
            let _inventory = crate::apps::inventory_test_support::use_source(move || {
                (
                    vec![public.clone(), sibling.clone(), hidden.clone()],
                    crate::scan_contract::ScanCompleteness::complete(),
                )
            });
            for mode in ["plain", "path", "publisher", "name", "unreadable", "plain"] {
                let mut rules = crate::ignore::IgnoreList::default();
                match mode {
                    "name" => rules.names.push("HiddenFamily".into()),
                    "path" => rules.paths.push(r"C:\Fixture\Private".into()),
                    "publisher" => rules.publishers.push("Private Company".into()),
                    _ => (),
                }
                crate::ignore::save(&rules).unwrap();
                if mode == "unreadable" {
                    std::fs::write(&file, b"{").unwrap();
                }
                let scan = scan_install_vectors();
                let wire = serde_json::to_value(&scan).unwrap();
                assert_eq!(
                    wire["rules_unavailable"].as_bool(),
                    Some(mode == "unreadable"),
                    "{mode}"
                );
                assert_eq!(
                    scan.completeness.status,
                    crate::scan_contract::ScanStatus::Complete
                );
                assert_eq!(scan.items.len(), 2);
                assert_eq!(
                    scan.items
                        .iter()
                        .map(|item| item.vectors.len())
                        .sum::<usize>(),
                    3
                );
                let data = serde_json::to_string(&scan.items).unwrap().to_lowercase();
                assert_eq!(data.contains("hiddenfamily"), mode == "plain", "{mode}");
                assert_eq!(
                    data.contains("private-registration"),
                    mode == "plain",
                    "{mode}"
                );
                assert_eq!(
                    data.contains("ordinary-key"),
                    mode != "unreadable",
                    "{mode}"
                );
                if matches!(mode, "path" | "publisher" | "unreadable") {
                    assert!(!data.contains("private"), "{mode}");
                }
            }
        });
    }

    #[test]
    fn same_name_groups_into_one_family_with_distinct_vectors() {
        let families = group_families(&[
            app(
                "Demo",
                "HKLM64",
                r"HKLM64\...\Uninstall\A",
                "1.0",
                r"C:\Program Files\Demo",
            ),
            app(
                "demo",
                "HKCU",
                r"HKCU\...\Uninstall\B",
                "1.3",
                r"C:\Users\u\AppData\Local\Demo",
            ),
            app(
                "Other",
                "Store",
                r"Store\pkg",
                "2.0",
                r"C:\Program Files\WindowsApps\pkg",
            ),
        ]);
        assert_eq!(families.len(), 2);
        assert_eq!(families[0].family, "demo");
        assert_eq!(families[0].vectors.len(), 2);
        // Per-user flag drives the "no elevation needed" display only.
        // The vector sort is by id, so assert membership rather than order.
        assert!(families[0].vectors.iter().any(|v| v.per_user));
        assert!(families[0].vectors.iter().any(|v| !v.per_user));
        // Vector ids never collide across sources even with equal keys.
        assert_ne!(
            families[0].vectors[0].vector_id,
            families[0].vectors[1].vector_id
        );
    }

    #[test]
    fn blank_names_are_skipped_and_families_sort() {
        let families = group_families(&[
            app("Zeta", "Store", r"Store\z", "1", ""),
            app(" alpha ", "HKLM64", "same-key", "1", ""),
            app("ALPHA", "HKCU", "same-key", "2", ""),
            app("  ", "HKLM64", r"HKLM64\...\X", "1", ""),
        ]);
        assert_eq!(families.len(), 2);
        assert_eq!(families[0].family, "alpha");
        assert_eq!(families[1].family, "zeta");
        assert_eq!(
            families[0]
                .vectors
                .iter()
                .map(|v| v.vector_id.as_str())
                .collect::<Vec<_>>(),
            ["HKCU|same-key", "HKLM64|same-key"]
        );
    }
}
