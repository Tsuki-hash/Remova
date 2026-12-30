//! One read of raw registrations. Source membership is attached to a product,
//! never to an ambiguous registration. Only the original broken record can
//! enter the existing operation-specific preflight.
use super::{normalize_product_code, registration_product, Collected};
use crate::{
    apps::{self, BrokenInstall, InstalledApp},
    ignore::IgnoreList,
    regscan::Stop,
    scan_contract::{ScanCompleteness, ScanStatus},
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashSet};

#[cfg(test)]
mod tests;

#[derive(Serialize)]
struct Registration {
    name: String,
    key: String,
    source: String,
    location: String,
    exists: Option<bool>,
}
#[derive(Serialize)]
struct Product {
    code: String,
    hidden: bool,
    conflict: bool,
    sources: [Option<bool>; 3],
    records: Vec<Registration>,
    reasons: Vec<&'static str>,
    action: Option<usize>,
}
struct Entry {
    app: InstalledApp,
    hidden: bool,
    exists: Option<bool>,
    needs_proof: bool,
}
struct Facts {
    registrations: BTreeMap<String, Vec<Entry>>,
    complete: bool,
    invalid: BTreeMap<String, Vec<usize>>,
    uncertain: BTreeSet<String>,
}
impl Facts {
    fn read(
        raw: Collected<InstalledApp>,
        rules: Option<&IgnoreList>,
        mut exists: impl FnMut(&str) -> Option<bool>,
    ) -> Self {
        let mut facts = Self {
            registrations: BTreeMap::new(),
            complete: raw.known(),
            invalid: BTreeMap::new(),
            uncertain: BTreeSet::new(),
        };
        let mut paths = BTreeMap::new();
        // Ordinals are within the successfully read rows of a view. Registry
        // enumeration offsets cannot be reconstructed after a skipped read.
        let mut ordinals = BTreeMap::<String, usize>::new();
        for app in raw.rows {
            if crate::scan_task::cancelled() {
                facts.complete = false;
                break;
            }
            let ordinal = ordinals.entry(app.source.clone()).or_default();
            *ordinal += 1;
            let (code, needs_proof) = match registration_product(&app) {
                Ok(Some(p)) => p,
                Ok(None) => continue,
                Err(()) => {
                    // An unknown operation cannot grant an action or prove
                    // absence. Keep its veto local to every code it names.
                    facts.uncertain.extend(
                        crate::msi_target::product_claims(&app).map(|id| id.to_ascii_uppercase()),
                    );
                    facts.invalid.entry(app.source).or_default().push(*ordinal);
                    continue;
                }
            };
            let hidden = rules.is_none_or(|r| crate::ignore::require_visible_app(r, &app).is_err());
            let path = crate::regops::expand_env_string(app.install_location.trim());
            let path = path.trim().trim_matches('"').trim();
            let exists = if path.is_empty() || path.contains('%') || hidden {
                None
            } else {
                *paths.entry(path.to_owned()).or_insert_with(|| exists(path))
            };
            facts.registrations.entry(code).or_default().push(Entry {
                app,
                hidden,
                exists,
                needs_proof,
            });
        }
        facts
    }
    fn join(
        &self,
        keys: &Collected<String>,
        db: &Collected<String>,
        items: &[BrokenInstall],
    ) -> Vec<Product> {
        let key_set: HashSet<_> = keys.rows.iter().collect();
        let db_set: HashSet<_> = db.rows.iter().collect();
        let mut codes: BTreeSet<_> = self.registrations.keys().collect();
        codes.extend(keys.rows.iter().chain(&db.rows));
        let mut candidates = BTreeMap::<String, Vec<usize>>::new();
        for (i, row) in items.iter().enumerate() {
            if let Some(code) = normalize_product_code(&row.guid) {
                candidates.entry(code).or_default().push(i)
            }
        }
        let known = |found: bool, complete: bool| (found || complete).then_some(found);
        codes
            .into_iter()
            .filter_map(|code| {
                let key = key_set.contains(code);
                let product = db_set.contains(code);
                let entries = self
                    .registrations
                    .get(code)
                    .into_iter()
                    .flatten()
                    .filter(|e| !e.needs_proof || key || product)
                    .collect::<Vec<_>>();
                if entries.is_empty() && !key && !product {
                    return None;
                }
                let hidden = entries.iter().any(|e| e.hidden);
                let conflict = entries.len() > 1;
                let sources = [
                    known(
                        !entries.is_empty(),
                        self.complete && self.invalid.is_empty(),
                    ),
                    known(key, keys.known()),
                    known(product, db.known()),
                ];
                let action = match (entries.as_slice(), candidates.get(code).map(Vec::as_slice)) {
                    ([e], Some([i]))
                        if self.complete
                            && !self.uncertain.contains(code)
                            && !hidden
                            && !e.needs_proof
                            && e.exists == Some(false)
                            && crate::protection::same_registration(&e.app, &items[*i].app) =>
                    {
                        Some(*i)
                    }
                    _ => None,
                };
                let records = entries
                    .iter()
                    .map(|e| {
                        let visible = |s: &String| if hidden { String::new() } else { s.clone() };
                        Registration {
                            name: visible(&e.app.name),
                            source: e.app.source.clone(),
                            key: visible(&e.app.registry_key),
                            location: visible(&e.app.install_location),
                            exists: if hidden { None } else { e.exists },
                        }
                    })
                    .collect::<Vec<_>>();
                let mut reasons = vec![];
                if records.iter().any(|r| r.exists == Some(false)) {
                    reasons.push("missing_location")
                }
                for (state, reason) in
                    sources
                        .iter()
                        .zip(["missing_record", "missing_key", "missing_database"])
                {
                    if *state == Some(false) {
                        reasons.push(reason)
                    }
                }
                Some(Product {
                    code: code.clone(),
                    hidden,
                    conflict,
                    sources,
                    records,
                    reasons,
                    action,
                })
            })
            .collect()
    }
}

#[derive(Clone, Serialize)]
struct Source {
    name: &'static str,
    view: &'static str,
    observed: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    invalid_rows: Vec<usize>,
    stop: Option<Stop>,
}
#[derive(Serialize)]
pub(crate) struct Health {
    backup_requires_admin: bool,
    batch: u32,
    products: Vec<Product>,
    sources: Vec<Source>,
    items: Vec<BrokenInstall>,
    retry: Vec<usize>,
    completeness: ScanCompleteness,
    rules_unavailable: bool,
    pending: bool,
}

fn check(scan_id: u32, mut publish: impl FnMut(Health)) -> Result<Health, String> {
    let mut stops = BTreeMap::new();
    let (rows, coverage) = apps::registrations_observed(|view, stop| {
        stops.insert(view.to_owned(), stop);
    });
    if coverage.status == ScanStatus::Cancelled || crate::scan_task::cancelled() {
        return Err("scan:cancelled".into());
    }
    let rules = crate::ignore::load_checked().ok();
    if crate::scan_task::cancelled() {
        return Err("scan:cancelled".into());
    }
    let raw = super::uninstall_inventory((rows.clone(), coverage.clone()));
    let mut sources = vec![];
    for view in ["HKLM64", "HKLM32", "HKCU"] {
        let observed = raw.rows.iter().filter(|r| r.source == view).count();
        let failed = raw
            .failures
            .iter()
            .any(|r| r == view || r == "inventory_completeness_unknown");
        sources.push(Source {
            name: "uninstall",
            view,
            observed,
            invalid_rows: vec![],
            stop: failed.then(|| {
                stops.get(view).copied().unwrap_or(Stop {
                    at: 0,
                    reason: "unreadable",
                })
            }),
        });
    }
    let facts = Facts::read(raw, rules.as_ref(), |path| {
        if !apps::fixed_local_install_path(path) {
            return None;
        }
        crate::fsutil::local_scan_exists(std::path::Path::new(path)).ok()
    });
    for source in &mut sources {
        if let Some(rows) = facts.invalid.get(source.view) {
            source.invalid_rows.clone_from(rows);
        }
    }
    let backup_requires_admin = !crate::sysops::is_process_elevated().unwrap_or(false);
    let preview = |keys: &Collected<String>, db: &Collected<String>, sources: &[Source]| Health {
        backup_requires_admin,
        batch: scan_id,
        products: facts.join(keys, db, &[]),
        items: vec![],
        retry: vec![],
        sources: sources.to_owned(),
        completeness: coverage.clone(),
        rules_unavailable: rules.is_none(),
        pending: true,
    };
    let waiting = Collected {
        rows: vec![],
        failures: vec!["pending".into()],
    };
    if crate::scan_task::cancelled() {
        return Err("scan:cancelled".into());
    }
    publish(preview(&waiting, &waiting, &sources));
    let mut views = ["HKLM64", "HKLM32"].into_iter();
    let installer = super::installer_key_codes(|root| {
        let read = crate::regscan::diagnostic_names(root, false, 10_000, || false);
        let invalid_rows = read
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, key)| super::unpack_product_code(key).is_none().then_some(i + 1))
            .collect();
        sources.push(Source {
            name: "installer_keys",
            view: views.next().unwrap_or_default(),
            observed: read.items.len(),
            invalid_rows,
            stop: read.stop,
        });
        read
    });
    if crate::scan_task::cancelled() {
        return Err("scan:cancelled".into());
    }
    publish(preview(&installer, &waiting, &sources));
    let products = super::msi_db_products();
    sources.push(Source {
        name: "msi_db",
        view: "",
        observed: products.items.len(),
        invalid_rows: vec![],
        stop: products.stop,
    });
    if crate::scan_task::cancelled() {
        return Err("scan:cancelled".into());
    }
    let db = Collected::from(products);
    publish(preview(&installer, &db, &sources));
    if crate::scan_task::cancelled() {
        return Err("scan:cancelled".into());
    }
    let snapshot = crate::msi_target::Snapshot::new(&rows);
    let original = apps::broken_from_snapshot(&snapshot, coverage, rules.as_ref());
    if crate::scan_task::cancelled() {
        return Err("scan:cancelled".into());
    }
    let mut report = Health {
        backup_requires_admin,
        batch: scan_id,
        products: facts.join(&installer, &db, &original.items),
        sources,
        items: original.items,
        completeness: original.completeness,
        retry: vec![],
        rules_unavailable: rules.is_none(),
        pending: false,
    };
    let pending = crate::executor::reboot::any_pending() || crate::executor::dispatch::waiting();
    for product in &mut report.products {
        if crate::scan_task::cancelled() {
            return Err("scan:cancelled".into());
        }
        let Some(i) = product.action else { continue };
        let item = &mut report.items[i];
        if pending
            || item.observing
            || report.completeness.status != ScanStatus::Complete
            || !report.completeness.failed_roots.is_empty()
        {
            item.cleanup = None;
            item.retry_stamp = None;
        } else if item.retry_stamp.is_some() && snapshot.permits_retry(&item.app) {
            report.retry.push(i)
        }
    }
    if crate::scan_task::cancelled() {
        return Err("scan:cancelled".into());
    }
    if crate::ignore::load_checked().ok() != rules {
        return Err("inventory:rules".into());
    }
    crate::scan_task::publish(|| {
        crate::icon::remember_additional_icon_apps(report.items.iter().map(|r| r.app.clone()));
    });
    Ok(report)
}

#[tauri::command]
pub(crate) async fn scan_install_health(
    scan_id: u32,
    on_inventory: tauri::ipc::Channel<Health>,
) -> Result<Health, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::scan_task::run_scoped(scan_id, "install-health", || {
            check(scan_id, |report| {
                let _ = on_inventory.send(report);
            })
        })?
    })
    .await
    .map_err(|_| "inventory:unavailable".to_string())?
}
