//! MSI database cross-check (M4E.3, read-only) — reconcile three views of the
//! same installed products:
//!
//! 1. raw `Uninstall` records, including unnamed and maintenance-only rows;
//! 2. the packed `Classes\Installer\Products` keys Windows Installer owns;
//! 3. the Windows Installer product database (`MsiEnumProducts`), the
//!    supported enumeration API.
//!
//! A record that lost its product key is the classic "orphan uninstall entry";
//! a product key without a record hides a product from Programs & Features.
//! This module only diagnoses — deletion stays in the existing broken-install
//! flow with its fresh scan, exact ProductCode match and Safety Vault backup.

pub(crate) mod health;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MsiDiagnosis {
    /// Braced, upper-cased ProductCode GUID.
    pub product_code: String,
    pub display_name: String,
    #[serde(default)]
    pub hidden: bool,
    pub install_location: String,
    /// None = the location is empty/UNC/unknown (existence not judgeable).
    pub location_exists: Option<bool>,
    pub has_uninstall_record: bool,
    pub has_installer_key: bool,
    pub in_msi_db: bool,
    /// Stable class: `consistent` | `missing_location` | `record_only` |
    /// `key_only` | `db_only` | `db_missing` | `inconclusive`.
    /// Presence flags are positive evidence only; false does not prove absence
    /// when report completeness is Partial.
    pub class: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MsiConsistencyReport {
    pub products: Vec<MsiDiagnosis>,
    #[serde(default)]
    pub rules_unavailable: bool,
    /// Per-source status: `uninstall_ok`, `installer_keys_ok`, `msi_db_ok`,
    /// or `<source>_unavailable:<reason>`. An ok note certifies only that source;
    /// overall completeness remains authoritative for the entire report.
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub completeness: crate::scan_contract::ScanCompleteness,
}

type UninstallRecord = (String, String, String, Option<bool>);

/// Pure reconciliation over complete views. Invalid identities produce no
/// diagnosis; production records the validation error as an incomplete view.
pub fn reconcile(
    uninstall: &[UninstallRecord],
    installer_keys: &HashSet<String>,
    msi_db: &HashSet<String>,
) -> Vec<MsiDiagnosis> {
    let uninstall = validate_uninstall(Collected::complete(uninstall.to_vec()));
    let installer = validate_codes(Collected::complete(
        installer_keys.iter().cloned().collect(),
    ));
    let db = validate_codes(Collected::complete(msi_db.iter().cloned().collect()));
    reconcile_views(
        &group_records(uninstall, crate::inventory::normalized),
        &installer,
        &db,
    )
}

/// A view may contain positive observations without proving absence of any
/// other product. Completeness belongs to this invocation, never a global flag.
#[derive(Clone)]
struct Collected<T> {
    rows: Vec<T>,
    failures: Vec<String>,
}

impl<T> Collected<T> {
    fn complete(rows: Vec<T>) -> Self {
        Self {
            rows,
            failures: Vec::new(),
        }
    }

    fn known(&self) -> bool {
        self.failures.is_empty()
    }
}

impl From<Result<Vec<String>, String>> for Collected<String> {
    fn from(r: Result<Vec<String>, String>) -> Self {
        match r {
            Ok(rows) => Self::complete(rows),
            Err(e) => Self {
                rows: vec![],
                failures: vec![e],
            },
        }
    }
}
impl From<Result<(Vec<String>, Vec<String>), String>> for Collected<String> {
    fn from(r: Result<(Vec<String>, Vec<String>), String>) -> Self {
        r.map(|(keys, _)| keys).into()
    }
}
impl From<crate::regscan::Reading<String>> for Collected<String> {
    fn from(r: crate::regscan::Reading<String>) -> Self {
        Self {
            rows: r.items,
            failures: r
                .stop
                .map(|s| format!("{}:{}", s.reason, s.at))
                .into_iter()
                .collect(),
        }
    }
}

fn validate_uninstall(mut view: Collected<UninstallRecord>) -> Collected<UninstallRecord> {
    view.rows.retain_mut(|(code, _, _, _)| {
        if let Some(normalized) = normalize_product_code(code) {
            *code = normalized;
            true
        } else {
            view.failures.push("invalid_product_code".into());
            false
        }
    });
    view
}

fn validate_codes(mut view: Collected<String>) -> Collected<String> {
    view.rows = view
        .rows
        .into_iter()
        .filter_map(|code| {
            let normalized = normalize_product_code(&code);
            if normalized.is_none() {
                view.failures.push("invalid_product_code".into());
            }
            normalized
        })
        .collect();
    view
}

struct UninstallView {
    membership_known: bool,
    // None records a positive membership with conflicting metadata.
    records: std::collections::HashMap<String, Option<UninstallRecord>>,
    failures: Vec<String>,
}

fn group_records(
    view: Collected<UninstallRecord>,
    location_key: impl Fn(&str) -> String,
) -> UninstallView {
    use std::collections::hash_map::Entry;
    let mut records = std::collections::HashMap::new();
    let membership_known = view.known();
    let mut failures = view.failures;
    for row in view.rows {
        match records.entry(row.0.clone()) {
            Entry::Vacant(slot) => {
                slot.insert(Some(row));
            }
            Entry::Occupied(mut slot) => {
                if let Some(old) = slot.get_mut() {
                    if old.1 != row.1
                        || old.3 != row.3
                        || location_key(&old.2) != location_key(&row.2)
                    {
                        slot.insert(None);
                        failures.push("conflicting_product_registration".into());
                    } else if row.2 < old.2 {
                        old.2 = row.2;
                    }
                }
            }
        }
    }
    UninstallView {
        records,
        failures,
        membership_known,
    }
}

fn reconcile_views(
    uninstall: &UninstallView,
    installer: &Collected<String>,
    db: &Collected<String>,
) -> Vec<MsiDiagnosis> {
    let installer_keys: HashSet<_> = installer.rows.iter().cloned().collect();
    let msi_db: HashSet<_> = db.rows.iter().cloned().collect();
    let mut codes: HashSet<_> = uninstall.records.keys().cloned().collect();
    codes.extend(installer_keys.iter().chain(msi_db.iter()).cloned());
    let mut out: Vec<MsiDiagnosis> = codes
        .into_iter()
        .map(|code| {
            let entry = uninstall.records.get(&code);
            let record = entry.and_then(Option::as_ref);
            let name = record.map(|r| r.1.clone()).unwrap_or_default();
            let location = record.map(|r| r.2.clone()).unwrap_or_default();
            let has_uninstall_record = entry.is_some();
            let has_installer_key = installer_keys.contains(&code);
            let in_msi_db = msi_db.contains(&code);
            // Reconciliation never touches disk. A missing location is an
            // independent positive observation, not absence from another view.
            let location_exists = record.and_then(|r| r.3);
            let unknown_membership = entry.is_some_and(Option::is_none)
                || (!has_uninstall_record && !uninstall.membership_known)
                || (!has_installer_key && !installer.known())
                || (!in_msi_db && !db.known());
            let class = if unknown_membership {
                "inconclusive"
            } else if has_uninstall_record && !has_installer_key {
                "record_only"
            } else if has_installer_key && !has_uninstall_record {
                "key_only"
            } else if location_exists == Some(false) {
                "missing_location"
            } else if in_msi_db && !has_uninstall_record && !has_installer_key {
                "db_only"
            } else if !in_msi_db && has_uninstall_record {
                "db_missing"
            } else {
                "consistent"
            };
            MsiDiagnosis {
                product_code: code.to_uppercase(),
                display_name: name,
                hidden: false,
                install_location: location,
                location_exists,
                has_uninstall_record,
                has_installer_key,
                in_msi_db,
                class: class.into(),
            }
        })
        .collect();
    out.sort_by(|a, b| a.product_code.cmp(&b.product_code));
    out
}

/// The product codes of the Windows Installer database, normalized.
///
/// Only the codes take part in the reconciliation: the name and location a
/// diagnosis shows come from the uninstall record. Reading them here for every
/// product cost two installer queries each and the answers were dropped.
fn database_read(
    mut next: impl FnMut(u32) -> Result<Option<String>, &'static str>,
) -> crate::regscan::Reading<String> {
    crate::regscan::diagnostic_read(100_000, |i| {
        next(i)?
            .map(|code| normalize_product_code(&code).ok_or("invalid"))
            .transpose()
    })
}
#[cfg(windows)]
fn msi_db_products() -> crate::regscan::Reading<String> {
    use windows::Win32::System::ApplicationInstallationAndServicing::MsiEnumProductsW;
    database_read(|index| {
        let mut buf = [0u16; 39];
        let status = unsafe { MsiEnumProductsW(index, windows::core::PWSTR(buf.as_mut_ptr())) };
        match status {
            259 => Ok(None),
            0 => String::from_utf16(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(buf.len())])
                .map(Some)
                .map_err(|_| "invalid"),
            code => Err(crate::regscan::read_failure(
                windows::Win32::Foundation::WIN32_ERROR(code),
            )),
        }
    })
}

/// Only canonical 8-4-4-4-12 GUIDs, optionally enclosed in one brace pair.
/// Never strip arbitrary characters or accept compact/packed GUIDs here.
pub(crate) fn normalize_product_code(raw: &str) -> Option<String> {
    let text = raw.trim();
    let guid = if text.starts_with('{') && text.ends_with('}') {
        &text[1..text.len() - 1]
    } else {
        text
    };
    if guid.len() != 36
        || !guid.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    {
        return None;
    }
    Some(format!("{{{}}}", guid.to_ascii_uppercase()))
}

/// Keep the native (subkeys, value names) tuple intact through the injectable
/// boundary: value names are not packed ProductCodes.
fn installer_key_codes<S: Into<Collected<String>>>(
    mut snapshot: impl FnMut(&str) -> S,
) -> Collected<String> {
    let mut view = Collected::complete(Vec::new());
    for alias in ["HKLM64", "HKLM32"] {
        if crate::scan_task::cancelled() {
            view.failures.push("scan:cancelled".into());
            break;
        }
        let root = format!(r"{alias}\SOFTWARE\Classes\Installer\Products");
        let collected = snapshot(&root).into();
        view.failures
            .extend(collected.failures.iter().map(|e| format!("{root}:{e}")));
        for packed in collected.rows {
            if crate::scan_task::cancelled() {
                break;
            }
            match unpack_product_code(&packed) {
                Some(guid) => view.rows.push(guid),
                None => view.failures.push(format!("{root}:invalid_packed_code")),
            }
        }
    }
    view
}

/// Exact inverse of `apps::packed_product_code`: undo the nibble swap on the
/// last two groups, then reverse the first three.
pub fn unpack_product_code(packed: &str) -> Option<String> {
    if packed.len() != 32 || !packed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let hex = packed.to_ascii_uppercase();
    let mut out = String::with_capacity(32);
    for range in [0..8, 8..12, 12..16] {
        out.extend(hex[range].chars().rev());
    }
    for pair in hex.as_bytes()[16..].chunks(2) {
        out.push(pair[1] as char);
        out.push(pair[0] as char);
    }
    let guid = format!(
        "{}-{}-{}-{}-{}",
        &out[0..8],
        &out[8..12],
        &out[12..16],
        &out[16..20],
        &out[20..32]
    );
    normalize_product_code(&guid)
}

fn registration_product(app: &crate::apps::InstalledApp) -> Result<Option<(String, bool)>, ()> {
    let commands = [&app.uninstall_string, &app.quiet_uninstall_string];
    if commands.iter().all(|c| c.trim().is_empty()) {
        Ok(
            crate::msi_target::code(app.registry_key.rsplit('\\').next().unwrap_or_default())
                .map(|id| (id.to_ascii_uppercase(), true)),
        )
    } else if commands
        .iter()
        .any(|c| crate::msi_target::parse(c).is_some())
    {
        Ok(crate::msi_target::registered(app)?.map(|id| (id.to_ascii_uppercase(), false)))
    } else {
        Ok(None)
    }
}

/// Adapt inventory rows at the same boundary used by production and fixtures.
/// The caller supplies per-invocation completeness, not a cached/global flag.
fn uninstall_records(
    apps: Collected<crate::apps::InstalledApp>,
    mut exists: impl FnMut(&str) -> Option<bool>,
    corroborated: impl Fn(&str) -> bool,
    mut observe: impl FnMut(&str, &crate::apps::InstalledApp),
) -> Collected<UninstallRecord> {
    let mut failures = apps.failures;
    let rows = apps
        .rows
        .into_iter()
        .take_while(|_| !crate::scan_task::cancelled())
        .filter_map(|app| {
            // A maintenance command supplies identity, never permission to
            // remove. Vendor commands are not MSI evidence. A commandless
            // key needs independent confirmation from an Installer view.
            let code = match registration_product(&app) {
                Ok(Some((code, needs_proof))) if !needs_proof || corroborated(&code) => Some(code),
                Err(()) => {
                    failures.push("invalid_uninstall_product_code".into());
                    None
                }
                _ => None,
            };
            code.map(|code| {
                let code = code.to_ascii_uppercase();
                observe(&code, &app);
                let location = crate::regops::expand_env_string(&app.install_location);
                let location = location.trim().trim_matches('"').trim();
                let location_exists = if crate::scan_task::cancelled()
                    || location.is_empty()
                    || location.contains('%')
                {
                    None
                } else {
                    exists(location)
                };
                (code, app.name, app.install_location, location_exists)
            })
        })
        .collect();
    validate_uninstall(Collected { rows, failures })
}

/// Every test injection enters at the real collection boundary, before tuple
/// decoding, GUID normalization, completeness propagation and reconciliation.
#[cfg(test)]
fn collect_report(
    inventory: impl FnOnce() -> Collected<crate::apps::InstalledApp>,
    snapshot: impl FnMut(&str) -> Result<(Vec<String>, Vec<String>), String>,
    database: impl FnOnce() -> Result<Vec<String>, String>,
    exists: impl FnMut(&str) -> Option<bool>,
) -> MsiConsistencyReport {
    collect_scoped(
        Some(&crate::ignore::IgnoreList::default()),
        inventory,
        snapshot,
        database,
        exists,
    )
}

fn collect_scoped<S: Into<Collected<String>>, D: Into<Collected<String>>>(
    rules: Option<&crate::ignore::IgnoreList>,
    inventory: impl FnOnce() -> Collected<crate::apps::InstalledApp>,
    snapshot: impl FnMut(&str) -> S,
    database: impl FnOnce() -> D,
    exists: impl FnMut(&str) -> Option<bool>,
) -> MsiConsistencyReport {
    let mut report = MsiConsistencyReport {
        rules_unavailable: rules.is_none(),
        ..Default::default()
    };
    let cancelled = || MsiConsistencyReport {
        rules_unavailable: rules.is_none(),
        completeness: crate::scan_contract::ScanCompleteness::cancelled(0),
        ..Default::default()
    };
    let stopped = |failures: &[String]| {
        crate::scan_task::cancelled() || failures.iter().any(|e| e.contains("scan:cancelled"))
    };
    if crate::scan_task::cancelled() {
        return cancelled();
    }
    let apps = inventory();
    if stopped(&apps.failures) {
        return cancelled();
    }
    let installer = installer_key_codes(snapshot);
    if stopped(&installer.failures) {
        return cancelled();
    }
    let db = validate_codes(database().into());
    if stopped(&db.failures) {
        return cancelled();
    }
    let known: HashSet<_> = installer
        .rows
        .iter()
        .chain(db.rows.iter())
        .map(String::as_str)
        .collect();
    // Never remove evidence before reconciliation. A hidden registration
    // still counts, including when a second view disagrees on the location.
    let mut hidden = HashSet::new();
    let records = uninstall_records(
        apps,
        exists,
        |id| known.contains(id),
        |code, app| {
            if rules.is_none_or(|list| crate::ignore::require_visible_app(list, app).is_err()) {
                hidden.insert(code.to_owned());
            }
        },
    );
    if crate::scan_task::cancelled() {
        return cancelled();
    }
    let uninstall = group_records(records, crate::ignore::location_key);
    for (label, failures) in [
        ("uninstall", &uninstall.failures),
        ("installer_keys", &installer.failures),
        ("msi_db", &db.failures),
    ] {
        if failures.is_empty() {
            report.completeness.roots_scanned += 1;
            report.notes.push(format!("{label}_ok"));
        } else {
            report.completeness.status = crate::scan_contract::ScanStatus::Partial;
            report.completeness.failed_roots.push(label.into());
            report
                .notes
                .extend(failures.iter().map(|e| format!("{label}_unavailable:{e}")));
        }
    }
    if report.notes.iter().any(|n| n.contains("scan:cancelled")) {
        report.completeness.status = crate::scan_contract::ScanStatus::Cancelled;
        return report;
    }
    report.products = reconcile_views(&uninstall, &installer, &db);
    for product in &mut report.products {
        if hidden.contains(&product.product_code) {
            product.hidden = true;
            product.display_name.clear();
            product.install_location.clear();
        }
    }
    report
}

fn uninstall_inventory(
    (rows, completeness): (
        Vec<crate::apps::InstalledApp>,
        crate::scan_contract::ScanCompleteness,
    ),
) -> Collected<crate::apps::InstalledApp> {
    let missing_coverage = completeness.status != crate::scan_contract::ScanStatus::Complete
        && completeness.failed_roots.is_empty();
    // AppX packages do not supply MSI uninstall records.
    let mut failures: Vec<_> = completeness
        .failed_roots
        .into_iter()
        .filter(|root| root != crate::apps::STORE_INVENTORY_ROOT)
        .collect();
    if completeness.status == crate::scan_contract::ScanStatus::Cancelled {
        failures.push("scan:cancelled".into());
    } else if missing_coverage {
        failures.push("inventory_completeness_unknown".into());
    }
    Collected { rows, failures }
}

/// Full read-only reconciliation. Unknown views supply positive evidence only.
pub fn scan_msi_consistency() -> MsiConsistencyReport {
    if crate::scan_task::cancelled() {
        return MsiConsistencyReport {
            completeness: crate::scan_contract::ScanCompleteness::cancelled(0),
            ..Default::default()
        };
    }
    let mut report = collect_scoped(
        crate::ignore::load_checked().ok().as_ref(),
        || uninstall_inventory(crate::apps::scan_install_registrations()),
        |root| crate::regscan::diagnostic_names(root, false, 10_000, || false),
        msi_db_products,
        |location| {
            if location.is_empty() || !crate::fsutil::is_local_drive_path(location) {
                None
            } else {
                std::path::Path::new(location).try_exists().ok()
            }
        },
    );
    if crate::scan_task::cancelled() {
        report.products.clear();
        report.completeness.status = crate::scan_contract::ScanStatus::Cancelled;
    }
    report
}

#[cfg(test)]
#[path = "msiconsistency/collection_tests.rs"]
mod collection_tests;

#[cfg(test)]
mod tests {
    use super::*;

    const GUID: &str = "{593674B6-8B0D-4E23-8413-6B0E0DA19552}";

    #[test]
    fn packed_round_trip_is_exact() {
        let packed = crate::apps::packed_product_code(GUID).expect("packed");
        assert_eq!(unpack_product_code(&packed).as_deref(), Some(GUID));
        assert_eq!(unpack_product_code("nothex"), None);
    }

    #[test]
    fn reconcile_classes_the_three_views() {
        let uninstall = vec![
            (
                GUID.to_lowercase(),
                "Full".into(),
                r"C:\Program Files\Full".into(),
                Some(true),
            ),
            (
                "{AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE}".to_lowercase(),
                "Orphan".into(),
                r"C:\Gone".into(),
                Some(false),
            ),
            (
                "{99999999-8888-7777-6666-555555555555}".to_lowercase(),
                "HalfBroken".into(),
                r"C:\AlsoGone".into(),
                Some(false),
            ),
            (
                "{77777777-6666-5555-4444-333333333333}".to_lowercase(),
                "NoDir".into(),
                "".into(),
                None,
            ),
        ];
        let installer_keys: HashSet<String> = [
            GUID.to_lowercase(),
            "{11111111-2222-3333-4444-555555555555}".to_lowercase(),
            "{99999999-8888-7777-6666-555555555555}".to_lowercase(),
        ]
        .into_iter()
        .collect();
        let msi_db: HashSet<String> = [
            GUID.to_lowercase(),
            "{99999999-8888-7777-6666-555555555555}".to_lowercase(),
        ]
        .into_iter()
        .collect();
        let out = reconcile(&uninstall, &installer_keys, &msi_db);
        let by_code = |code: &str| out.iter().find(|d| d.product_code == code).unwrap();
        let full = by_code(GUID);
        assert_eq!(full.class, "consistent");
        assert_eq!(full.location_exists, Some(true));
        // Record without product key: the classic orphan record.
        let orphan = by_code("{AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE}");
        assert_eq!(orphan.class, "record_only");
        assert_eq!(orphan.location_exists, Some(false));
        // Key without record: hidden from Programs & Features.
        let key_only = by_code("{11111111-2222-3333-4444-555555555555}");
        assert_eq!(key_only.class, "key_only");
        // All three views present but the directory is gone.
        let broken = by_code("{99999999-8888-7777-6666-555555555555}");
        assert_eq!(broken.class, "missing_location");
        // No install location to judge: never guessed.
        assert_eq!(
            by_code("{77777777-6666-5555-4444-333333333333}").location_exists,
            None
        );
    }
}
