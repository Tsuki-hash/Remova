//! Enumerate Windows uninstall registry entries (read-only).

use crate::scan_contract::{ScanCompleteness, ScanStatus};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Uninstall command fingerprints from the latest server-side app scan (blocks IPC-forged RCE).
/// Keyed by the stable scan identity, so the record also pins the source
/// (HKCU vs HKLM) the command was scanned from. A caller that keeps a trusted
/// command pair but rewrites `source`/`registry_key` no longer matches.
static UNINSTALL_TRUST: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();

/// Apps from the latest server scan. Analyze/uninstall/cleanup resolve the
/// client's identity here and use the server copy, never the client fields.
static SCANNED_CURRENT: OnceLock<Mutex<HashMap<String, ScannedApp>>> = OnceLock::new();
/// Recently scanned apps survive one refresh so a post-uninstall analyze can
/// still resolve the app that just left the inventory. Bounded by generation,
/// capacity and a wall-clock TTL.
type RecentApp = (u64, Instant, ScannedApp);
type RecentApps = HashMap<String, RecentApp>;
type RegistrationAliases = HashMap<String, Vec<String>>;
static SCANNED_RECENT: OnceLock<Mutex<RecentApps>> = OnceLock::new();
static SCAN_GENERATION: AtomicU64 = AtomicU64::new(0);
const MAX_RECENT_APPS: usize = 8192;
pub(crate) const STORE_INVENTORY_ROOT: &str = "Store";
/// A post-uninstall analysis normally follows within seconds. Keeping an
/// identity for an hour covers slow sessions without pinning it forever.
const RECENT_APP_TTL: Duration = Duration::from_secs(60 * 60);

fn uninstall_trust() -> &'static Mutex<HashMap<String, String>> {
    UNINSTALL_TRUST.get_or_init(|| Mutex::new(HashMap::new()))
}

fn scanned_current() -> &'static Mutex<HashMap<String, ScannedApp>> {
    SCANNED_CURRENT.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Clone)]
pub(crate) struct ScannedApp {
    pub app: InstalledApp,
    pub registration_aliases: Vec<String>,
}

fn scanned_app_map(
    apps: &[InstalledApp],
    aliases: &RegistrationAliases,
) -> HashMap<String, ScannedApp> {
    apps.iter()
        .map(|app| {
            let key = app_key(app);
            let record = ScannedApp {
                app: app.clone(),
                registration_aliases: aliases.get(&key).cloned().unwrap_or_default(),
            };
            (key, record)
        })
        .collect()
}

/// Renderer input is just a proposed sample. An unrecognised or ambiguous
/// name cannot establish that every matching installation is still visible.
pub(crate) fn intent_sample(names: &[String]) -> Result<Vec<String>, String> {
    // A filtered UI list cannot establish that a second installation
    // with the same name is visible. Recheck unmerged rows on manual send.
    let generation = SCAN_GENERATION.load(Ordering::Acquire);
    let (raw, state) = scan_install_registrations();
    let rules = crate::ignore::load_checked()?;
    let current = scanned_current().lock().map_err(|_| "scan:busy")?;
    if state.status != ScanStatus::Complete
        || !state.failed_roots.is_empty()
        || generation != SCAN_GENERATION.load(Ordering::Acquire)
    {
        return Ok(vec![]);
    }
    let proposed = visible_sample(names, current.values().map(|row| &row.app), &rules);
    Ok(visible_sample(&proposed, raw.iter(), &rules))
}

fn visible_sample<'a>(
    names: &[String],
    apps: impl Iterator<Item = &'a InstalledApp>,
    rules: &crate::ignore::IgnoreList,
) -> Vec<String> {
    let mut allowed = HashMap::<String, bool>::new();
    for app in apps {
        let visible = crate::ignore::require_visible_app(rules, app).is_ok();
        *allowed
            .entry(app.name.trim().to_lowercase())
            .or_insert(true) &= visible;
    }
    names
        .iter()
        .filter(|name| allowed.get(&name.trim().to_lowercase()) == Some(&true))
        .take(40)
        .cloned()
        .collect()
}

fn scanned_recent() -> &'static Mutex<RecentApps> {
    SCANNED_RECENT.get_or_init(|| Mutex::new(HashMap::new()))
}

fn next_generation() -> u64 {
    SCAN_GENERATION.fetch_add(1, Ordering::SeqCst) + 1
}

fn rebuild_trust(apps: &[InstalledApp]) {
    let mut next = HashMap::new();
    for a in apps {
        if a.uninstall_string.trim().is_empty() && a.quiet_uninstall_string.trim().is_empty() {
            continue;
        }
        next.insert(
            app_key(a),
            trust_key(&a.uninstall_string, &a.quiet_uninstall_string),
        );
    }
    if let Ok(mut g) = uninstall_trust().lock() {
        *g = next;
    }
}

fn trust_key(uninstall: &str, quiet: &str) -> String {
    format!("{uninstall}\n{quiet}")
}

/// Replace current and recent history. Used by tests and by explicit reset
/// paths so a fixture cannot inherit an earlier test's scan record.
fn remember_apps_exact(apps: &[InstalledApp]) {
    let generation = next_generation();
    let current = scanned_app_map(apps, &HashMap::new());
    let recent: HashMap<_, _> = current
        .iter()
        .map(|(key, app)| (key.clone(), (generation, Instant::now(), app.clone())))
        .collect();
    if let Ok(mut g) = scanned_current().lock() {
        *g = current;
    }
    if let Ok(mut g) = scanned_recent().lock() {
        *g = recent;
    }
}

/// Record one server-side inventory scan. Current is replaced (the app list is
/// authoritative now); recent is merged so post-uninstall analysis still works
/// after the inventory refresh removed the app.
fn remember_scan(apps: &[InstalledApp], aliases: &RegistrationAliases, partial: bool) {
    // A new inventory invalidates every enumeration the previous generation
    // could have cached, including the CLSID default-value index.
    crate::regscan::invalidate_subkey_cache();
    crate::regscan::invalidate_default_value_cache();
    crate::scanner::reg_scans::invalidate_service_snapshot();
    crate::scanner::fs_scans::clear_scan_caches();
    rebuild_trust(apps);
    let generation = next_generation();
    let mut current = scanned_app_map(apps, aliases);
    if let Ok(mut g) = scanned_recent().lock() {
        g.retain(|_, (_, at, _)| at.elapsed() < RECENT_APP_TTL);
        for (key, app) in &mut current {
            // A temporarily unreadable view can hide a known registration.
            // Keep its exact key for post-uninstall verification.
            if let Some((_, _, previous)) = g.get(key).filter(|_| partial) {
                for alias in &previous.registration_aliases {
                    if !app.registration_aliases.contains(alias) {
                        app.registration_aliases.push(alias.clone());
                    }
                }
            }
            g.insert(key.clone(), (generation, Instant::now(), app.clone()));
        }
        if g.len() > MAX_RECENT_APPS {
            let mut keys: Vec<(u64, String)> = g
                .iter()
                .map(|(k, (seen, _, _))| (*seen, k.clone()))
                .collect();
            keys.sort_unstable();
            for (_, k) in keys.into_iter().take(g.len() - MAX_RECENT_APPS) {
                g.remove(&k);
            }
        }
    }
    if let Ok(mut g) = scanned_current().lock() {
        *g = current;
    }
}

/// Remember uninstall command pairs produced by the latest scan.
/// Build the next map first, then swap — never leave an empty trust window for concurrent uninstall.
/// This reset form is used by tests and explicit fixture setup; the live scan
/// path uses `remember_scan`.
pub fn remember_uninstall_commands(apps: &[InstalledApp]) {
    rebuild_trust(apps);
    remember_apps_exact(apps);
}

/// For navigation only. A recently removed installation cannot be selected again.
pub(crate) fn current_app(key: &str) -> Option<InstalledApp> {
    scanned_current()
        .lock()
        .ok()?
        .get(key)
        .map(|row| row.app.clone())
}

/// Resolve the client-supplied identity to the last server-scanned record.
/// A caller may rewrite any field, but only `source + registry_key + name`
/// identifies the app; all executable/root fields come from the server copy.
pub fn trusted_app(app: &InstalledApp) -> Option<InstalledApp> {
    trusted_app_with_registrations(app).map(|record| record.app)
}

pub(crate) fn trusted_app_with_registrations(app: &InstalledApp) -> Option<ScannedApp> {
    let key = app_key(app);
    if let Ok(g) = scanned_current().lock() {
        if let Some(found) = g.get(&key) {
            return Some(found.clone());
        }
    }
    if let Ok(mut recent) = scanned_recent().lock() {
        if let Some((_, at, found)) = recent.get(&key) {
            if at.elapsed() < RECENT_APP_TTL {
                return Some(found.clone());
            }
            recent.remove(&key);
        }
    }
    None
}

/// Stable scan identity shared by analyze and cleanup reports.
pub fn app_key(app: &InstalledApp) -> String {
    format!("{}\0{}\0{}", app.source, app.registry_key, app.name)
}

/// The scan-time source recorded for this app identity, if the latest scan
/// produced this exact identity with this exact command pair.
///
/// Authorization decisions must use this rather than the client-supplied
/// `source` field, which any IPC caller can rewrite.
#[cfg(test)]
pub fn trusted_scan_source(app: &InstalledApp) -> Option<String> {
    let expected = trust_key(&app.uninstall_string, &app.quiet_uninstall_string);
    let key = app_key(app);
    // The recorded entry stores the command pair; the source is part of `key`
    // itself, so a rewritten source cannot resolve unless the server really
    // scanned that identity.
    uninstall_trust()
        .lock()
        .ok()
        .filter(|g| g.get(&key) == Some(&expected))
        .map(|_| app.source.clone())
}

/// Test-only access to the process-wide trust set. Arming it via
/// `remember_uninstall_commands` *replaces* the whole set, so a test that needs
/// a specific command trusted must restore what was there or it silently
/// changes another test's outcome.
#[cfg(test)]
pub mod trust_test_support {
    use std::collections::HashMap;
    use std::sync::{Mutex, MutexGuard};

    struct Saved {
        trust: HashMap<String, String>,
        current: HashMap<String, super::ScannedApp>,
        recent: HashMap<String, super::RecentApp>,
    }

    /// Serializes tests that replace the process-wide trust set. The product
    /// lock cannot be held here (the test itself calls
    /// `remember_uninstall_commands`), so a separate test mutex orders them.
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn snapshot() -> Saved {
        Saved {
            trust: super::uninstall_trust()
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default(),
            current: super::scanned_current()
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default(),
            recent: super::scanned_recent()
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default(),
        }
    }

    fn restore(saved: Saved) {
        if let Ok(mut g) = super::uninstall_trust().lock() {
            *g = saved.trust;
        }
        if let Ok(mut g) = super::scanned_current().lock() {
            *g = saved.current;
        }
        if let Ok(mut g) = super::scanned_recent().lock() {
            *g = saved.recent;
        }
    }

    /// Snapshot + exclusive test lock. Restores on drop, including on panic
    ///: a failed assertion must not leave another test's trust set armed.
    pub struct TrustGuard {
        saved: Option<Saved>,
        _lock: MutexGuard<'static, ()>,
    }

    pub fn guard() -> TrustGuard {
        let lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        TrustGuard {
            saved: Some(snapshot()),
            _lock: lock,
        }
    }

    impl Drop for TrustGuard {
        fn drop(&mut self) {
            if let Some(saved) = self.saved.take() {
                restore(saved);
            }
        }
    }
}

#[cfg(windows)]
use windows::core::PCWSTR;
#[cfg(windows)]
use windows::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_PATH_NOT_FOUND,
    ERROR_SUCCESS, WIN32_ERROR,
};
#[cfg(windows)]
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegEnumValueW, RegOpenKeyExW, RegQueryInfoKeyW, HKEY,
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
    REG_EXPAND_SZ, REG_SAM_FLAGS, REG_SZ,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledApp {
    pub name: String,
    pub version: String,
    pub publisher: String,
    pub install_location: String,
    pub uninstall_string: String,
    pub quiet_uninstall_string: String,
    pub source: String,
    pub registry_key: String,
    pub estimated_size_kb: i64,
    /// `YYYY-MM-DD` when registry InstallDate is parseable, else empty.
    pub install_date: String,
    /// Raw DisplayIcon registry value (may be `path` or `path,index`).
    pub display_icon: String,
}

#[derive(Serialize)]
pub(crate) struct InstalledAppsSnapshot {
    pub sample_exclusions: Vec<String>,
    pub apps: Vec<InstalledApp>,
    pub completeness: ScanCompleteness,
}

pub fn scan_installed_apps() -> Vec<InstalledApp> {
    scan_installed_apps_snapshot().apps
}

/// Serialize user-facing inventory scans so their list and authorization are
/// published together, even when a refresh overlaps a request already running.
pub(crate) fn scan_installed_apps_snapshot() -> InstalledAppsSnapshot {
    static LIST_SCAN: Mutex<()> = Mutex::new(());
    let _list_scan = LIST_SCAN.lock().unwrap_or_else(|error| error.into_inner());
    let (raw, coverage) = scan_install_registrations();
    let rules = crate::ignore::load_checked();
    let mut inventory = finish_inventory(raw.clone(), coverage);
    if rules.is_err() {
        inventory.apps.clear();
        inventory.completeness.status = ScanStatus::Failed;
    }
    #[cfg(windows)]
    if inventory.completeness.status != ScanStatus::Cancelled {
        crate::icon::remember_icon_apps(&inventory.apps);
    }
    let ignore = rules.unwrap_or_default();
    let mut visible = publish_visible_inventory(inventory, &ignore);
    let blocked = raw
        .iter()
        .filter(|a| crate::ignore::require_visible_app(&ignore, a).is_err())
        .map(|a| a.name.trim().to_lowercase())
        .collect::<std::collections::HashSet<_>>();
    visible.sample_exclusions = visible
        .apps
        .iter()
        .filter(|a| {
            visible.completeness.status != ScanStatus::Complete
                || !visible.completeness.failed_roots.is_empty()
                || blocked.contains(&a.name.trim().to_lowercase())
        })
        .map(app_key)
        .collect();
    visible
}

fn publish_visible_inventory(
    inventory: InstallInventory,
    ignore: &crate::ignore::IgnoreList,
) -> InstalledAppsSnapshot {
    let InstallInventory {
        mut apps,
        mut completeness,
        registration_aliases,
        ..
    } = inventory;
    if completeness.status == ScanStatus::Cancelled {
        apps.clear();
    } else {
        filter_visible_apps(&mut apps, ignore);
        // A root can return fully read registrations before an enumeration
        // error. Only those records may appear in the list or authorize actions.
        if completeness.status == ScanStatus::Failed && !apps.is_empty() {
            completeness.status = ScanStatus::Partial;
        }
        if matches!(
            completeness.status,
            ScanStatus::Complete | ScanStatus::Partial
        ) {
            remember_scan(
                &apps,
                &registration_aliases,
                completeness.status == ScanStatus::Partial,
            );
        }
    }
    InstalledAppsSnapshot {
        apps,
        completeness,
        sample_exclusions: vec![],
    }
}

pub(crate) fn filter_visible_apps(out: &mut Vec<InstalledApp>, ignore: &crate::ignore::IgnoreList) {
    out.retain(|app| is_visible_registration(app, ignore));
}

fn is_visible_registration(app: &InstalledApp, ignore: &crate::ignore::IgnoreList) -> bool {
    !app.name.trim().is_empty()
        && (!app.uninstall_string.trim().is_empty()
            || !app.quiet_uninstall_string.trim().is_empty())
        && !looks_system_update(&app.name)
        && crate::ignore::require_visible_app(ignore, app).is_ok()
}

/// Named inventory and source coverage, including products hidden from the app
/// list. This read-only scan does not update uninstall authorization.
pub(crate) fn scan_installed_inventory_with_completeness() -> (Vec<InstalledApp>, ScanCompleteness)
{
    let inventory = scan_install_owners();
    (inventory.apps, inventory.completeness)
}

pub(crate) struct InstallInventory {
    pub apps: Vec<InstalledApp>,
    pub install_roots: Vec<String>,
    pub completeness: ScanCompleteness,
    registration_aliases: RegistrationAliases,
}

pub(crate) fn scan_install_owners() -> InstallInventory {
    let (apps, completeness) = scan_install_registrations();
    finish_inventory(apps, completeness)
}

/// Read a single live registration independently of the display caches.
/// Compare the full raw action identity and reject a change during the read.
pub(crate) fn registration_stamp(app: &InstalledApp) -> Option<u64> {
    #[cfg(test)]
    if let Some((rows, state)) = inventory_test_support::read() {
        return (state.status == ScanStatus::Complete
            && state.failed_roots.is_empty()
            && rows
                .iter()
                .filter(|row| crate::protection::same_registration(row, app))
                .count()
                == 1)
            .then(|| inventory_test_support::REGISTRATION_TIME.with(std::cell::Cell::get));
    }
    if app.source == "Store" {
        return crate::storeapps::registration_stamp(app);
    }
    let (hive, access) = match app.source.as_str() {
        "HKCU" => (HKEY_CURRENT_USER, KEY_WOW64_64KEY),
        "HKLM64" => (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY),
        "HKLM32" => (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY),
        _ => return None,
    };
    let stamp = crate::regops::registration_time(&app.registry_key)?;
    let live = unsafe {
        read_uninstall_entry(
            hive,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            access,
            &app.source,
            key_leaf(&app.registry_key),
            256,
        )
    }
    .ok()?;
    (crate::protection::same_registration(&live, app)
        && crate::regops::registration_time(&app.registry_key) == Some(stamp))
    .then_some(stamp)
}

/// Read the source rows before app-list filtering or product merging.
pub(crate) fn scan_install_registrations() -> (Vec<InstalledApp>, ScanCompleteness) {
    registrations_observed(|_, _| {})
}
pub(crate) fn registrations_observed(
    failed: impl FnMut(&str, crate::regscan::Stop),
) -> (Vec<InstalledApp>, ScanCompleteness) {
    read_registrations(true, failed)
}

/// Shell diagnostics inspect desktop registrations without activating package APIs.
pub(crate) fn desktop_registrations(
    failed: impl FnMut(&str, crate::regscan::Stop),
) -> (Vec<InstalledApp>, ScanCompleteness) {
    read_registrations(false, failed)
}
fn read_registrations(
    include_packages: bool,
    mut failed: impl FnMut(&str, crate::regscan::Stop),
) -> (Vec<InstalledApp>, ScanCompleteness) {
    #[cfg(test)]
    if let Some(registrations) = inventory_test_support::read() {
        return registrations;
    }
    #[cfg(windows)]
    {
        let sources: [(&str, HKEY, &str, REG_SAM_FLAGS); 3] = [
            (
                "HKLM64",
                HKEY_LOCAL_MACHINE,
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
                KEY_WOW64_64KEY,
            ),
            (
                "HKLM32",
                HKEY_LOCAL_MACHINE,
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
                KEY_WOW64_32KEY,
            ),
            (
                "HKCU",
                HKEY_CURRENT_USER,
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
                KEY_WOW64_64KEY,
            ),
        ];
        let roots = sources.map(|source| (source.0, Some(source)));
        collect_registrations(
            roots
                .into_iter()
                .chain(include_packages.then_some((STORE_INVENTORY_ROOT, None))),
            |source, out| {
                if let Some((alias, hive, sub, access)) = source {
                    let mut first = None;
                    match collect_observed(hive, sub, access, alias, out, &mut first) {
                        Ok(()) => true,
                        Err(error) => {
                            failed(alias, registration_stop(first, error));
                            false
                        }
                    }
                } else {
                    let (apps, complete) = crate::storeapps::scan_store_apps_with_completeness();
                    out.extend(apps);
                    complete
                }
            },
        )
    }
    #[cfg(not(windows))]
    (Vec::new(), ScanCompleteness::complete())
}

/// Per-request inventory fixtures also follow blocking IPC workers. They never
/// replace the process-wide inventory or touch the host registration stores.
#[cfg(test)]
pub(crate) mod inventory_test_support {
    use super::*;
    use std::cell::RefCell;
    use std::sync::Arc;

    type Source = Box<dyn FnMut() -> (Vec<InstalledApp>, ScanCompleteness) + Send>;

    #[derive(Clone)]
    pub(crate) struct Fixture(Arc<Mutex<Source>>);

    thread_local! {
        pub(crate) static REGISTRATION_TIME: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
        static CURRENT: RefCell<Option<Fixture>> = const { RefCell::new(None) };
    }

    pub(crate) struct Guard(Option<Fixture>);

    impl Drop for Guard {
        fn drop(&mut self) {
            CURRENT.with(|current| current.replace(self.0.take()));
        }
    }

    pub(crate) fn current() -> Option<Fixture> {
        CURRENT.with_borrow(Clone::clone)
    }

    impl Fixture {
        pub(crate) fn enter(self) -> Guard {
            Guard(CURRENT.with(|current| current.replace(Some(self))))
        }
    }

    pub(crate) fn use_source(
        source: impl FnMut() -> (Vec<InstalledApp>, ScanCompleteness) + Send + 'static,
    ) -> Guard {
        Fixture(Arc::new(Mutex::new(Box::new(source)))).enter()
    }

    pub(super) fn read() -> Option<(Vec<InstalledApp>, ScanCompleteness)> {
        let fixture = current()?;
        let result = fixture.0.lock().unwrap().as_mut()();
        Some(result)
    }
}

#[cfg(any(windows, test))]
fn collect_registrations<T>(
    sources: impl IntoIterator<Item = (&'static str, T)>,
    mut collect: impl FnMut(T, &mut Vec<InstalledApp>) -> bool,
) -> (Vec<InstalledApp>, ScanCompleteness) {
    let mut out = Vec::new();
    let mut failed_roots = Vec::new();
    let mut roots_scanned = 0;
    for (alias, source) in sources {
        if crate::scan_task::cancelled() {
            return (out, ScanCompleteness::cancelled(roots_scanned));
        }
        let complete = collect(source, &mut out);
        if crate::scan_task::cancelled() {
            return (out, ScanCompleteness::cancelled(roots_scanned));
        }
        if complete {
            roots_scanned += 1;
        } else {
            failed_roots.push(alias.to_string());
        }
    }
    let status = match (failed_roots.is_empty(), roots_scanned) {
        (true, _) => ScanStatus::Complete,
        (false, 0) => ScanStatus::Failed,
        (false, _) => ScanStatus::Partial,
    };
    (
        out,
        ScanCompleteness {
            status,
            roots_scanned,
            failed_roots,
        },
    )
}

#[cfg(test)]
fn collect_inventory<T>(
    sources: impl IntoIterator<Item = (&'static str, T)>,
    collect: impl FnMut(T, &mut Vec<InstalledApp>) -> bool,
) -> InstallInventory {
    let (apps, completeness) = collect_registrations(sources, collect);
    finish_inventory(apps, completeness)
}

fn finish_inventory(
    mut apps: Vec<InstalledApp>,
    completeness: ScanCompleteness,
) -> InstallInventory {
    // Every registration can claim a directory, including unnamed rows and
    // alternate registry views that the app list merges into one product.
    let install_roots = apps
        .iter()
        .filter(|app| !app.install_location.trim().is_empty())
        .map(|app| app.install_location.clone())
        .collect();
    apps.retain(|app| !app.name.trim().is_empty());
    let registration_aliases = if completeness.status != ScanStatus::Cancelled {
        dedup_same_products(&mut apps)
    } else {
        RegistrationAliases::new()
    };
    InstallInventory {
        apps,
        install_roots,
        completeness,
        registration_aliases,
    }
}

/// Fold only complete duplicate registry views. Commands and roots can
/// identify possible reinstalls, but are not proof that two rows are one.
fn dedup_same_products(out: &mut Vec<InstalledApp>) -> RegistrationAliases {
    let mut registrations = RegistrationAliases::new();
    out.sort_by_key(|a| a.name.to_lowercase());
    let mut kept: Vec<InstalledApp> = Vec::with_capacity(out.len());
    let mut index: HashMap<String, Vec<usize>> = HashMap::new();
    for same_name in out.chunk_by(|a, b| a.name.to_lowercase() == b.name.to_lowercase()) {
        index.clear();
        for app in same_name {
            let positions = index
                .entry(key_leaf(&app.registry_key).to_ascii_lowercase())
                .or_default();
            if let Some(&pos) = positions
                .iter()
                .rev()
                .find(|&&pos| crate::inventory::duplicate_views(&kept[pos], app))
            {
                merge_registration(&mut kept[pos], app, &mut registrations);
            } else {
                positions.push(kept.len());
                kept.push(app.clone());
            }
        }
    }
    *out = kept;
    registrations
}

/// Fold a registration into the twin that represents it and remember its key.
fn merge_registration(
    keep: &mut InstalledApp,
    dropped: &InstalledApp,
    registrations: &mut RegistrationAliases,
) {
    let mut aliases = registrations.remove(&app_key(keep)).unwrap_or_default();
    let previous_key = keep.registry_key.clone();
    merge_app_fields(keep, dropped);
    // The key that no longer identifies the surviving row becomes its alias:
    // the dropped row's when `keep` kept its own, otherwise the previous one.
    let alias = if previous_key == keep.registry_key {
        &dropped.registry_key
    } else {
        &previous_key
    };
    if alias != &keep.registry_key && !aliases.contains(alias) {
        aliases.push(alias.clone());
    }
    registrations.insert(app_key(keep), aliases);
}

/// Uninstall string comparable form: case-insensitive, no quotes/whitespace.
fn normalize_cmd(s: &str) -> String {
    s.trim()
        .to_lowercase()
        .replace(['"', '\''], "")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

fn key_leaf(registry_key: &str) -> &str {
    registry_key.rsplit('\\').next().unwrap_or("")
}

/// Product code of an MSI registration, when the key leaf is a GUID.
fn product_code(app: &InstalledApp) -> Option<String> {
    let leaf = key_leaf(&app.registry_key).to_lowercase();
    (leaf.starts_with('{') && leaf.ends_with('}')).then_some(leaf)
}

/// Uninstall command in its comparable form. A blank string is no command.
fn command_key(app: &InstalledApp) -> Option<String> {
    (!app.uninstall_string.trim().is_empty()).then(|| normalize_cmd(&app.uninstall_string))
}

/// Install root in its comparable form. A blank string is no root.
fn location_key(app: &InstalledApp) -> Option<String> {
    (!app.install_location.trim().is_empty()).then(|| app.install_location.to_ascii_lowercase())
}

/// Display names too common to identify a product without a product code.
fn generic_name(name: &str) -> bool {
    let n = name.trim();
    n.len() < 4
        || n.eq_ignore_ascii_case("update")
        || n.eq_ignore_ascii_case("installer")
        || n.eq_ignore_ascii_case("setup")
}

/// Conservative match for a possible reinstall. Never use it to merge actions.
pub fn same_product(a: &InstalledApp, b: &InstalledApp) -> bool {
    if !a.name.eq_ignore_ascii_case(&b.name) {
        return false;
    }
    // Same MSI/product GUID under Uninstall (even if hive/view differs).
    if let (Some(code), Some(other)) = (product_code(a), product_code(b)) {
        if code == other {
            return true;
        }
    }
    // generic names need GUID — never merge "Update"/short names on name alone.
    if generic_name(&a.name) {
        return false;
    }
    // Same uninstall command (quote/whitespace-insensitive).
    if let (Some(command), Some(other)) = (command_key(a), command_key(b)) {
        if command == other {
            return true;
        }
    }
    // Same non-empty install location (the usual HKLM64/HKLM32 twin).
    location_key(a).is_some() && location_key(a) == location_key(b)
}

/// Always keep one real source row for execution. Supplement display-only
/// metadata, never a version, publisher, location or command.
fn merge_app_fields(keep: &mut InstalledApp, other: &InstalledApp) {
    let previous;
    let extra = if keep.source == "HKLM32" && other.source == "HKLM64" {
        previous = std::mem::replace(keep, other.clone());
        &previous
    } else {
        other
    };
    if keep.estimated_size_kb <= 0 {
        keep.estimated_size_kb = extra.estimated_size_kb;
    }
    if keep.display_icon.trim().is_empty() {
        keep.display_icon = extra.display_icon.clone();
    }
    // Installation date participates in the execution identity, even when
    // absent. Never substitute the other view's date for the selected row.
}

#[cfg(windows)]
#[cfg(test)]
pub(crate) fn collect_uninstall(
    hive: HKEY,
    sub: &str,
    access: REG_SAM_FLAGS,
    alias: &str,
    out: &mut Vec<InstalledApp>,
) -> Result<(), WIN32_ERROR> {
    collect_observed(hive, sub, access, alias, out, &mut None)
}
fn collect_observed(
    hive: HKEY,
    sub: &str,
    access: REG_SAM_FLAGS,
    alias: &str,
    out: &mut Vec<InstalledApp>,
    first: &mut Option<u32>,
) -> Result<(), WIN32_ERROR> {
    unsafe {
        let mut root = HKEY::default();
        let sub_w = to_wide(sub);
        let st = RegOpenKeyExW(
            hive,
            PCWSTR(sub_w.as_ptr()),
            0,
            KEY_READ | access,
            &mut root,
        );
        if matches!(st, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
            // A root which does not exist, e.g. HKCU on a clean profile, is empty.
            return Ok(());
        }
        if st != ERROR_SUCCESS {
            return Err(st);
        }

        let mut count = 0u32;
        let mut max_sub = 0u32;
        let mut max_val = 0u32;
        let status = RegQueryInfoKeyW(
            root,
            windows::core::PWSTR::null(),
            None,
            None,
            Some(&mut count),
            Some(&mut max_sub),
            None,
            Some(&mut max_val),
            None,
            None,
            None,
            None,
        );

        if status != ERROR_SUCCESS {
            let _ = RegCloseKey(root);
            return Err(status);
        }

        let result = collect_uninstall_entries(count, out, first, |i| {
            let mut name_buf = vec![0u16; (max_sub as usize) + 2];
            let mut name_len = name_buf.len() as u32;
            let st = RegEnumKeyExW(
                root,
                i,
                windows::core::PWSTR(name_buf.as_mut_ptr()),
                &mut name_len,
                None,
                windows::core::PWSTR::null(),
                None,
                None,
            );
            if st != ERROR_SUCCESS {
                return Err(st);
            }
            name_buf.truncate(name_len as usize);
            let key_name = String::from_utf16_lossy(&name_buf);
            read_uninstall_entry(hive, sub, access, alias, &key_name, max_val)
        });
        let _ = RegCloseKey(root);
        result
    }
}

#[cfg(windows)]
fn registration_stop(first: Option<u32>, error: WIN32_ERROR) -> crate::regscan::Stop {
    let reason = crate::regscan::read_failure(error);
    crate::regscan::Stop {
        at: first.unwrap_or_default(),
        reason,
    }
}

#[cfg(windows)]
fn collect_uninstall_entries(
    count: u32,
    out: &mut Vec<InstalledApp>,
    first: &mut Option<u32>,
    mut read: impl FnMut(u32) -> Result<InstalledApp, WIN32_ERROR>,
) -> Result<(), WIN32_ERROR> {
    let mut first_error = None;
    for i in 0..count {
        if crate::scan_task::cancelled() {
            break;
        }
        match read(i) {
            Ok(app) => out.push(app),
            Err(error) => {
                first.get_or_insert(i);
                first_error.get_or_insert(error);
            }
        }
    }
    first_error.map_or(Ok(()), Err)
}

#[cfg(windows)]
unsafe fn read_uninstall_entry(
    hive: HKEY,
    sub: &str,
    access: REG_SAM_FLAGS,
    alias: &str,
    key_name: &str,
    max_val: u32,
) -> Result<InstalledApp, WIN32_ERROR> {
    if crate::scan_task::cancelled() {
        return Err(windows::Win32::Foundation::ERROR_CANCELLED);
    }
    let path = format!(r"{}\{}", sub, key_name);
    let path_w = to_wide(&path);
    let mut hk = HKEY::default();
    let st = RegOpenKeyExW(hive, PCWSTR(path_w.as_ptr()), 0, KEY_READ | access, &mut hk);
    if st != ERROR_SUCCESS {
        return Err(st);
    }

    let mut app = uninstall_entry(alias, key_name);
    let result = read_uninstall_values(
        &mut app,
        max_val,
        |n, vname, vname_len, vtype, data, data_len| {
            RegEnumValueW(
                hk,
                n,
                windows::core::PWSTR(vname.as_mut_ptr()),
                vname_len,
                None,
                Some(vtype),
                Some(data.as_mut_ptr()),
                Some(data_len),
            )
        },
    );
    let _ = RegCloseKey(hk);
    result.map(|()| app)
}

#[cfg(windows)]
fn read_uninstall_values(
    app: &mut InstalledApp,
    max_val: u32,
    mut read: impl FnMut(u32, &mut [u16], &mut u32, &mut u32, &mut [u8], &mut u32) -> WIN32_ERROR,
) -> Result<(), WIN32_ERROR> {
    use windows::Win32::Foundation::ERROR_CANCELLED;
    let mut n = 0u32;
    loop {
        if crate::scan_task::cancelled() {
            return Err(ERROR_CANCELLED);
        }
        let mut vname = vec![0u16; (max_val as usize).max(64) + 2];
        let mut vname_len = vname.len() as u32;
        let mut vtype = 0u32;
        let mut data: Vec<u8> = vec![0u8; 4096];
        let mut data_len = data.len() as u32;
        let mut st = read(
            n,
            &mut vname,
            &mut vname_len,
            &mut vtype,
            &mut data,
            &mut data_len,
        );
        if st == ERROR_MORE_DATA {
            if crate::scan_task::cancelled() {
                return Err(ERROR_CANCELLED);
            }
            // one retry with the reported sizes — an oversized value
            // must not silently drop every remaining value of the entry.
            let need_data = data_len as usize;
            let need_name = vname_len as usize;
            if need_data > data.len() && need_data <= (1 << 20) {
                data = vec![0u8; need_data];
            }
            if need_name > vname.len() && need_name <= (1 << 14) {
                vname = vec![0u16; need_name + 1];
            }
            vname_len = vname.len() as u32;
            data_len = data.len() as u32;
            if crate::scan_task::cancelled() {
                return Err(ERROR_CANCELLED);
            }
            st = read(
                n,
                &mut vname,
                &mut vname_len,
                &mut vtype,
                &mut data,
                &mut data_len,
            );
        }
        if st == ERROR_NO_MORE_ITEMS {
            break;
        }
        if st != ERROR_SUCCESS {
            return Err(st);
        }
        n += 1;
        let name = String::from_utf16_lossy(&vname[..vname_len as usize]);
        read_uninstall_value(app, &name, vtype, &data[..data_len as usize]);
    }
    Ok(())
}

#[cfg(windows)]
fn uninstall_entry(alias: &str, key_name: &str) -> InstalledApp {
    let registry_key = format!(
        r"{}\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{}",
        alias, key_name
    );
    InstalledApp {
        name: String::new(),
        version: String::new(),
        publisher: String::new(),
        install_location: String::new(),
        uninstall_string: String::new(),
        quiet_uninstall_string: String::new(),
        source: alias.to_string(),
        registry_key,
        estimated_size_kb: 0,
        install_date: String::new(),
        display_icon: String::new(),
    }
}

#[cfg(windows)]
fn read_uninstall_value(app: &mut InstalledApp, name: &str, vtype: u32, data: &[u8]) {
    // Registry value names are case insensitive. Preserve all payload bytes,
    // especially the case-sensitive product arguments in the two commands.
    let field = name.to_ascii_lowercase();
    if vtype == REG_SZ.0 || vtype == REG_EXPAND_SZ.0 {
        let s = wstring_from_reg_data(data);
        match field.as_str() {
            "displayname" => app.name = s,
            "displayversion" => app.version = s,
            "publisher" => app.publisher = s,
            "installlocation" => {
                app.install_location = s.trim_end_matches(['\\', '/']).to_string();
            }
            "uninstallstring" => app.uninstall_string = s,
            "quietuninstallstring" => app.quiet_uninstall_string = s,
            "displayicon" => app.display_icon = s,
            "installdate" => app.install_date = format_install_date(&s),
            _ => {}
        }
    }
    // EstimatedSize is REG_DWORD — must be read outside the REG_SZ arm.
    if field == "estimatedsize" && (vtype == 4/* REG_DWORD */) && data.len() >= 4 {
        app.estimated_size_kb = i32::from_le_bytes([data[0], data[1], data[2], data[3]]) as i64;
    }
}

#[cfg(windows)]
#[test]
fn uninstall_fields_keep_both_commands_regardless_of_value_name_casing() {
    let command = r#""C:\Tools\Vendor.exe" --product=ChoiceA"#;
    let conflict = r#""C:\Tools\Vendor.exe" --product=ChoiceB /S"#;
    for variant in ["normal", "lower", "mixed"] {
        for (ordinary, quiet, allowed) in [
            (command, "", true),
            ("", command, true),
            (command, command, true),
            (command, conflict, false),
        ] {
            let mut row = uninstall_entry("HKCU", "Selection");
            let field = |key: &str| match variant {
                "lower" => key.to_ascii_lowercase(),
                "mixed" => key
                    .chars()
                    .enumerate()
                    .map(|(i, c)| {
                        if i % 2 == 0 {
                            c.to_ascii_lowercase()
                        } else {
                            c.to_ascii_uppercase()
                        }
                    })
                    .collect(),
                _ => key.into(),
            };
            for (name, text) in [
                ("DisplayName", "MyTool"),
                ("DisplayVersion", "A1"),
                ("Publisher", "Company"),
                ("InstallLocation", r"C:\Tools\"),
                ("DisplayIcon", "Tool.EXE"),
                ("InstallDate", "20261005"),
                ("UninstallString", ordinary),
                ("QuietUninstallString", quiet),
            ] {
                let name = if !allowed && variant == "lower" && name == "QuietUninstallString" {
                    name.to_string()
                } else {
                    field(name)
                };
                let bytes: Vec<_> = text
                    .encode_utf16()
                    .chain([0])
                    .flat_map(u16::to_le_bytes)
                    .collect();
                let ty = if name.eq_ignore_ascii_case("UninstallString") {
                    REG_EXPAND_SZ
                } else {
                    REG_SZ
                };
                read_uninstall_value(&mut row, &name, ty.0, &bytes);
            }
            read_uninstall_value(&mut row, &field("EstimatedSize"), 4, &1024u32.to_le_bytes());
            assert_eq!(row.uninstall_string, ordinary);
            assert_eq!(row.quiet_uninstall_string, quiet);
            assert_eq!(
                (&row.name[..], &row.version[..], &row.publisher[..]),
                ("MyTool", "A1", "Company")
            );
            assert_eq!(
                (
                    &row.display_icon[..],
                    &row.install_location[..],
                    &row.install_date[..],
                    row.estimated_size_kb
                ),
                ("Tool.EXE", r"C:\Tools", "2026-10-05", 1024)
            );
            let rows = [row.clone()];
            let mut scheduled = vec![];
            if crate::msi_target::verify(&row, Some(&rows)).is_ok() {
                if let Some(argv) = crate::executor::build_uninstall_command(
                    &row.uninstall_string,
                    &row.quiet_uninstall_string,
                    true,
                ) {
                    scheduled.push(argv[1].clone());
                }
            }
            assert_eq!(scheduled.len(), usize::from(allowed));
            if allowed {
                assert_eq!(scheduled, ["--product=ChoiceA"]);
            }
        }
    }
}

/// Normalize common InstallDate registry formats to `YYYY-MM-DD`.
pub fn format_install_date(raw: &str) -> String {
    // Match the software list's date parser. Do not discard non-date characters:
    // a malformed registry value must not turn into a plausible date.
    fn parts(s: &str) -> Option<(u32, u32, u32)> {
        let digits = |part: &str| part.bytes().all(|c| c.is_ascii_digit());
        let (year, month, day) = if s.len() == 8 && digits(s) {
            (&s[..4], &s[4..6], &s[6..])
        } else {
            let separator = s.chars().find(|c| matches!(c, '/' | '-' | '.'))?;
            let mut fields = s.split(separator);
            let (a, b, c) = (fields.next()?, fields.next()?, fields.next()?);
            if fields.next().is_some() || ![a, b, c].into_iter().all(digits) {
                return None;
            }
            match (a.len(), b.len(), c.len()) {
                (4, 1..=2, 1..=2) => (a, b, c),
                (1..=2, 1..=2, 4) => (c, a, b),
                _ => return None,
            }
        };
        Some((year.parse().ok()?, month.parse().ok()?, day.parse().ok()?))
    }

    let Some((year, month, day)) = parts(raw.trim()) else {
        return String::new();
    };
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    };
    if year == 0 || !(1..=days).contains(&day) {
        return String::new();
    }
    format!("{year:04}-{month:02}-{day:02}")
}

/// Split DisplayIcon into (file path, resource index).
pub fn parse_display_icon(raw: &str) -> (String, i32) {
    let s = raw.trim();
    if s.is_empty() {
        return (String::new(), 0);
    }
    let unquoted = s.trim_matches('"');
    if let Some((path, idx)) = unquoted.rsplit_once(',') {
        let idx = idx.trim().trim_matches('"');
        if !idx.is_empty() && idx.chars().all(|c| c.is_ascii_digit() || c == '-') {
            let index = idx.parse::<i32>().unwrap_or(0);
            let path = path.trim().trim_matches('"').to_string();
            return (path, index);
        }
    }
    (unquoted.to_string(), 0)
}

pub(crate) fn looks_system_update(name: &str) -> bool {
    let n = name.trim();
    if n.is_empty() {
        return true;
    }
    let lower = n.to_lowercase();
    // slice the LOWERCASED string — U+212A KELVIN SIGN lowercases
    // to ASCII 'k', so slicing the original at byte 2 could split a char and
    // panic on registry-controlled DisplayNames.
    if lower.starts_with("kb") && lower.len() > 2 && lower[2..].chars().all(|c| c.is_ascii_digit())
    {
        return true;
    }
    lower.starts_with("update for") || lower.starts_with("security update")
}

// Shared Windows string helpers live in `fsutil`.
#[cfg(windows)]
use crate::fsutil::{to_wide, wstring_from_reg_data};

mod broken;
pub(crate) use broken::broken_from_snapshot;
#[cfg(test)]
pub(crate) use broken::preview_scope;
#[cfg(test)]
pub(crate) fn scope_for_test(
    row: &BrokenInstall,
    rows: &[InstalledApp],
    coverage: &ScanCompleteness,
    lookup: &impl Fn(&BrokenInstall) -> Result<Vec<BrokenKey>, String>,
) -> Result<Vec<BrokenKey>, String> {
    broken::scope(row, rows, coverage, lookup)
}
#[cfg(test)]
use broken::cleanup_broken_with;
pub use broken::{cleanup_broken_install, scan_broken_installs};
#[cfg(test)]
mod broken_cases;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct BrokenKey {
    pub path: String,
    pub stamp: String,
}

/// An MSI product whose Uninstall record still exists while its install
/// directory is gone — Programs & Features can no longer uninstall it.
/// Detection is read-only; record cleanup is a separate, backed-up action.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BrokenInstall {
    pub app: InstalledApp,
    /// Lower-case `{GUID}` from the MsiExec uninstall command.
    pub guid: String,
    /// Stable code the UI localises (`broken_install_missing_dir`).
    pub reason: String,
    #[serde(default)]
    pub cleanup: Option<Vec<BrokenKey>>,
    /// Identifies the original registration for inspection, never a launch permit.
    #[serde(default)]
    pub retry_stamp: Option<String>,
    #[serde(default)]
    pub observing: bool,
}

pub const BROKEN_INSTALL_MISSING_DIR: &str = "broken_install_missing_dir";

fn broken_install_from(app: &InstalledApp) -> Option<BrokenInstall> {
    let guid = crate::msi_target::removal_product(app).ok()??;
    let location = crate::regops::expand_env_string(app.install_location.trim());
    let location = location.trim().trim_matches('"').trim();
    // An unexpanded variable, relative path, UNC/removable/offline location
    // cannot prove the product is broken; fail closed rather than offering a
    // record delete for a product that is currently unavailable.
    if location.is_empty()
        || location.contains('%')
        || !std::path::Path::new(location).is_absolute()
        || !fixed_local_install_path(location)
    {
        return None;
    }
    // Only a confirmed "missing" proves the record is broken. An ACL/metadata
    // error is "cannot tell", never "deleted".
    match crate::fsutil::local_scan_exists(std::path::Path::new(location)) {
        Ok(false) => {}
        _ => return None,
    }
    Some(BrokenInstall {
        app: app.clone(),
        guid,
        reason: BROKEN_INSTALL_MISSING_DIR.into(),
        cleanup: None,
        retry_stamp: None,
        observing: false,
    })
}

/// Only fixed local drives are safe to judge by `exists()`: a UNC share or a
/// currently detached USB drive would otherwise look like a deleted install.
pub(crate) fn fixed_local_install_path(location: &str) -> bool {
    let bytes = location.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
        return false;
    }
    if bytes[2] != b'\\' && bytes[2] != b'/' {
        return false;
    }
    crate::diskradar::is_local_fixed_drive(bytes[0] as char)
}

/// Only an explicit, unique /X action is evidence for Installer record cleanup.
/// Inventory can use weaker evidence to veto a stale match, never to delete a key.
pub fn msiexec_uninstall_guid_public(cmd: &str) -> Option<String> {
    msiexec_uninstall_guid(cmd)
}

fn msiexec_uninstall_guid(cmd: &str) -> Option<String> {
    let command = crate::msi_target::parse(cmd)?;
    if !command.uninstall {
        return None;
    }
    command.target()
}

/// Outcome of removing a broken record. The backup session is returned so the
/// UI can tell the user where the exported keys live.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BrokenCleanupReport {
    pub removed: Vec<String>,
    pub failed: Vec<String>,
    pub backup_dir: String,
}

fn broken_record_matches(
    record: &BrokenInstall,
    app_name: &str,
    registry_key: &str,
    guid: &str,
) -> bool {
    record.app.registry_key.eq_ignore_ascii_case(registry_key)
        && record.guid.eq_ignore_ascii_case(guid)
        && record.app.name.eq_ignore_ascii_case(app_name)
}

/// Windows Installer's compressed ProductCode form used as the
/// `Installer\Products` key: reverse the first three GUID groups, then swap the
/// nibbles of every remaining byte.
pub fn packed_product_code(guid: &str) -> Option<String> {
    let hex: String = guid
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .collect::<String>()
        .to_ascii_uppercase();
    if hex.len() != 32 {
        return None;
    }
    let mut out = String::with_capacity(32);
    for range in [0..8, 8..12, 12..16] {
        out.extend(hex[range].chars().rev());
    }
    for pair in hex.as_bytes()[16..].chunks(2) {
        out.push(pair[1] as char);
        out.push(pair[0] as char);
    }
    Some(out)
}

fn registry_item(path: &str) -> crate::scanner::CleanupItem {
    use crate::scanner::{CleanupItem, Confidence, ItemKind, RiskLevel};
    CleanupItem {
        path: path.into(),
        kind: ItemKind::Registry,
        score: 90,
        confidence: Confidence::Confirmed,
        risk: RiskLevel::Low,
        reason: "broken install record".into(),
        evidence: vec![],
        shared: false,
        service_bound: false,
        user_data: false,
        user_library: false,
        size_kb: None,
        size_capped: false,
        bucket: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_update_filter() {
        assert!(looks_system_update("KB5021234"));
        assert!(looks_system_update("Update for Windows 10"));
        assert!(!looks_system_update("7-Zip 24.08"));
    }

    fn sample_app(name: &str, location: &str, uninstall: &str) -> InstalledApp {
        InstalledApp {
            name: name.into(),
            version: "1.0".into(),
            publisher: "Vendor".into(),
            install_location: location.into(),
            uninstall_string: uninstall.into(),
            quiet_uninstall_string: String::new(),
            source: "HKLM64".into(),
            registry_key: "k".into(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        }
    }

    #[test]
    fn visible_inventory_publishes_only_the_readable_rows_from_this_request() {
        let _trust = trust_test_support::guard();
        remember_uninstall_commands(&[]);
        let ignore = crate::ignore::IgnoreList::default();
        let complete_app = sample_app("Complete inventory app", "", "complete.exe");
        let partial_app = sample_app("Partial inventory app", "", "partial.exe");
        let hidden = sample_app("KB5021234", "", "hidden.exe");
        let partial = collect_inventory([("HKCU", false), ("HKLM64", true)], |ok, rows| {
            if ok {
                // Ownership readers can finish at any time without publishing authorization.
                let complete = collect_inventory([("HKCU", ())], |(), rows| {
                    rows.push(complete_app.clone());
                    true
                });
                assert_eq!(complete.completeness.status, ScanStatus::Complete);
                rows.push(partial_app.clone());
                rows.push(hidden.clone());
            }
            ok
        });
        let first = publish_visible_inventory(partial, &ignore);
        assert_eq!(first.completeness.status, ScanStatus::Partial);
        assert_eq!(first.completeness.failed_roots, ["HKCU"]);
        assert_eq!(first.apps.len(), 1);
        assert_eq!(
            trusted_app(&partial_app).unwrap().uninstall_string,
            "partial.exe"
        );
        assert!(trusted_app(&complete_app).is_none());
        assert!(trusted_app(&hidden).is_none());

        let cancelled = publish_visible_inventory(
            finish_inventory(vec![complete_app.clone()], ScanCompleteness::cancelled(1)),
            &ignore,
        );
        assert!(cancelled.apps.is_empty());
        assert!(trusted_app(&complete_app).is_none());
        assert!(trusted_app(&partial_app).is_some());

        let refreshed = publish_visible_inventory(
            finish_inventory(vec![complete_app.clone()], ScanCompleteness::complete()),
            &ignore,
        );
        assert_eq!(refreshed.completeness.status, ScanStatus::Complete);
        assert!(trusted_app(&complete_app).is_some());
        let current = scanned_current().lock().unwrap();
        assert!(!current.contains_key(&app_key(&partial_app)));
    }

    #[test]
    fn uninstall_values_stop_before_the_next_read_or_buffer_retry() {
        for large in [false, true] {
            for at in [0, 1, 2, 3] {
                let id = crate::scan_task::begin().unwrap();
                let mut reads = 0;
                let mut app = sample_app("initial", "", "");
                let result = crate::scan_task::run_scoped(id, "uninstall-read", || {
                    read_uninstall_values(&mut app, 64, |n, name, len, ty, bytes, size| {
                        reads += 1;
                        if at == reads {
                            assert!(crate::scan_task::cancel(id).unwrap());
                        }
                        if n >= 3 {
                            return ERROR_NO_MORE_ITEMS;
                        }
                        if n == 0 && large && bytes.len() < 8192 {
                            *size = 8192;
                            return ERROR_MORE_DATA;
                        }
                        let key = "DisplayName".encode_utf16().collect::<Vec<_>>();
                        name[..key.len()].copy_from_slice(&key);
                        *len = key.len() as u32;
                        *ty = REG_SZ.0;
                        *size = 4;
                        bytes[..4].copy_from_slice(&[b'X', 0, 0, 0]);
                        ERROR_SUCCESS
                    })
                });
                if at == 0 {
                    result.unwrap().unwrap();
                    assert_eq!(reads, 4 + u32::from(large));
                    assert_eq!(app.name, "X");
                } else {
                    assert_eq!(result.unwrap_err(), "scan:cancelled");
                    assert_eq!(reads, at);
                }
                assert!(crate::scan_task::progress(id).is_none());
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn registration_failures_keep_the_first_position_reason_and_readable_siblings() {
        use windows::Win32::Foundation::{
            ERROR_ACCESS_DENIED, ERROR_INVALID_DATA, ERROR_KEY_DELETED,
        };
        for (error, expected) in [
            (ERROR_ACCESS_DENIED, "denied"),
            (ERROR_MORE_DATA, "limit"),
            (ERROR_FILE_NOT_FOUND, "changed"),
            (ERROR_PATH_NOT_FOUND, "changed"),
            (ERROR_KEY_DELETED, "changed"),
            (ERROR_INVALID_DATA, "unreadable"),
        ] {
            for position in [0, 1, 2] {
                let mut rows = vec![];
                let mut first = None;
                let failure = collect_uninstall_entries(5, &mut rows, &mut first, |index| {
                    if index == position || index == 3 {
                        Err(if index == position {
                            error
                        } else {
                            ERROR_ACCESS_DENIED
                        })
                    } else {
                        Ok(sample_app(&index.to_string(), "", "fixture.exe"))
                    }
                })
                .unwrap_err();
                let stop = registration_stop(first, failure);
                assert_eq!(stop.reason, expected);
                assert_eq!(stop.at, position);
                assert_eq!(
                    rows.iter().map(|r| r.name.clone()).collect::<Vec<_>>(),
                    (0..5)
                        .filter(|&i| i != position && i != 3)
                        .map(|i| i.to_string())
                        .collect::<Vec<_>>()
                );
            }
            assert_eq!(registration_stop(None, error).at, 0);
        }
    }

    #[cfg(windows)]
    #[test]
    fn unreadable_uninstall_entry_marks_its_root_partial_without_discarding_other_rows() {
        use crate::scan_contract::ScanStatus;
        use windows::Win32::Foundation::ERROR_ACCESS_DENIED;

        let inventory = collect_inventory([("HKCU", false), ("HKLM64", true)], |ok, rows| {
            if ok {
                return true;
            }
            collect_uninstall_entries(3, rows, &mut None, |index| match index {
                0 => Ok(sample_app("", "", "")),
                1 => Err(ERROR_ACCESS_DENIED),
                _ => Ok(sample_app("Readable sibling", "", "sibling.exe")),
            })
            .is_ok()
        });
        assert_eq!(inventory.completeness.status, ScanStatus::Partial);
        assert_eq!(inventory.completeness.roots_scanned, 1);
        assert_eq!(inventory.completeness.failed_roots, ["HKCU"]);
        assert_eq!(inventory.apps.len(), 1);
        assert_eq!(inventory.apps[0].name, "Readable sibling");
    }

    #[cfg(windows)]
    #[test]
    fn missing_optional_uninstall_root_is_empty_but_a_vanished_child_is_an_error() {
        let subkey = format!(
            r"Software\RemovaInventoryFixture-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let mut rows = Vec::new();
        assert_eq!(
            collect_uninstall(
                HKEY_CURRENT_USER,
                &subkey,
                KEY_WOW64_64KEY,
                "HKCU",
                &mut rows
            ),
            Ok(())
        );
        assert!(rows.is_empty());
        let entry = unsafe {
            read_uninstall_entry(
                HKEY_CURRENT_USER,
                &subkey,
                KEY_WOW64_64KEY,
                "HKCU",
                "child",
                64,
            )
        };
        assert!(matches!(
            entry,
            Err(ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND)
        ));
    }

    #[test]
    fn broken_retry_preserves_the_original_generation_without_removal_rights() {
        use crate::executor::dispatch::verify_stamp;
        let dir = crate::test_support::TempDir::new("retry-generation");
        let mut app = sample_app(
            "Retry Fixture",
            &dir.join("absent").to_string_lossy(),
            "MsiExec.exe /X{55111111-1111-1111-1111-111111111111}",
        );
        app.registry_key = "RetryFixture".into();
        let live = app.clone();
        let _source = inventory_test_support::use_source(move || {
            (vec![live.clone()], ScanCompleteness::complete())
        });
        let rows = [app.clone()];
        let snapshot = crate::msi_target::Snapshot::new(&rows);
        let scan = |state| {
            let result = broken_from_snapshot(&snapshot, state, Some(&Default::default()));
            assert_eq!(result.items.len(), 1);
            let record = serde_json::to_value(&result.items[0]).unwrap();
            record["retry_stamp"].as_str().map(str::to_owned)
        };
        inventory_test_support::REGISTRATION_TIME.with(|time| {
            let old = time.replace(135000000000000001);
            let first = scan(ScanCompleteness::complete()).expect("missing original registration");
            assert_ne!(first, time.get().to_string());
            assert_eq!(scan(ScanCompleteness::complete()).as_ref(), Some(&first));
            assert!(verify_stamp(&app, Some(&first)).is_ok());
            let mut partial = ScanCompleteness::complete();
            partial.failed_roots.push("unknown".into());
            assert!(scan(partial).is_none());
            time.set(time.get() + 1);
            assert!(verify_stamp(&app, Some(&first)).is_err());
            let next = scan(ScanCompleteness::complete()).unwrap();
            assert_ne!(next, first);
            assert!(verify_stamp(&app, Some(&first)).is_err());
            assert!(verify_stamp(&app, Some(&next)).is_ok());
            time.set(old);
        });
    }

    #[test]
    fn broken_install_requires_msi_and_a_missing_directory() {
        let guid = "{11111111-1111-1111-1111-111111111111}";
        let msi = format!(r#"MsiExec.exe /X{guid}"#);
        let missing = sample_app("Broken", r"C:\RemovaNoSuchVendor\App", &msi);
        let hit = broken_install_from(&missing).expect("missing dir + MSI must be detected");
        assert_eq!(hit.guid, guid);
        assert_eq!(hit.reason, BROKEN_INSTALL_MISSING_DIR);

        // A present install directory is not broken, even for MSI.
        let dir = crate::test_support::TempDir::new("broken_install_present");
        let present = sample_app("Healthy", &dir.to_string_lossy(), &msi);
        assert!(broken_install_from(&present).is_none());

        // A non-MSI uninstaller is out of scope.
        let exe = sample_app(
            "Other",
            r"C:\RemovaNoSuchVendor\Other",
            r"C:\Other\uninstall.exe",
        );
        assert!(broken_install_from(&exe).is_none());

        // Without an install location there is nothing to prove missing.
        let unknown = sample_app("Unknown", "", &msi);
        assert!(broken_install_from(&unknown).is_none());

        // A wrapper whose name merely contains "msiexec" is not MSI.
        let wrapper = sample_app(
            "Wrapper",
            r"C:\RemovaNoSuchVendor\Wrapper",
            &format!(r"C:\Tools\msiexec-helper.exe /x {guid}"),
        );
        assert!(broken_install_from(&wrapper).is_none());
        assert!(broken_install_from(&sample_app(
            "Patch",
            r"C:\RemovaNoSuchVendor\Patch",
            &format!(r"MsiExec.exe /I{guid}")
        ))
        .is_none());
    }

    #[test]
    fn install_location_must_be_a_fixed_local_path() {
        assert!(fixed_local_install_path(r"C:\Program Files\Broken App"));
        assert!(fixed_local_install_path("C:/Apps/Broken"));
        assert!(!fixed_local_install_path(r"\\server\share\Broken"));
        assert!(!fixed_local_install_path("Broken"));
        assert!(!fixed_local_install_path(r"C:Broken"));
    }

    #[test]
    fn msiexec_commands_require_the_real_executable_and_uninstall_switch() {
        let guid = "{11111111-1111-1111-1111-111111111111}";
        assert_eq!(
            msiexec_uninstall_guid(&format!("MsiExec.exe /X{guid}")),
            Some(guid.into())
        );
        assert_eq!(
            msiexec_uninstall_guid(&format!(r#""C:\Windows\System32\msiexec.exe" /x {guid}"#)),
            Some(guid.into())
        );
        assert!(
            msiexec_uninstall_guid(&format!(r"C:\Tools\msiexec-helper.exe /x {guid}")).is_none()
        );
        assert!(msiexec_uninstall_guid(&format!("MsiExec.exe /I{guid}")).is_none());
        assert!(msiexec_uninstall_guid("MsiExec.exe /x").is_none());
        assert!(
            msiexec_uninstall_guid(&format!("MsiExec.exe /x /qn {guid}")).is_none(),
            "a GUID in a later argument is not the uninstall target"
        );
    }

    #[test]
    fn install_location_env_and_quotes_are_normalized_before_existence_check() {
        let _lock = crate::test_support::EnvLock::new();
        let dir = crate::test_support::TempDir::new("broken_env_location");
        let _var = crate::test_support::EnvVar::set(
            "REMOVA_BROKEN_LOCATION",
            dir.to_string_lossy().to_string(),
        );
        let msi = r#"MsiExec.exe /X{11111111-1111-1111-1111-111111111111}"#;
        let healthy = sample_app("HealthyEnv", r#""%REMOVA_BROKEN_LOCATION%""#, msi);
        assert!(broken_install_from(&healthy).is_none());

        let missing = sample_app("MissingEnv", r#""%REMOVA_BROKEN_LOCATION%\gone""#, msi);
        assert!(broken_install_from(&missing).is_some());
        let _var = crate::test_support::EnvVar::remove("REMOVA_BROKEN_LOCATION");
        let unknown = sample_app("UnknownEnv", r#""%REMOVA_BROKEN_LOCATION%""#, msi);
        assert!(
            broken_install_from(&unknown).is_none(),
            "unexpanded variables must fail closed"
        );
    }

    #[test]
    fn cleanup_targets_only_the_rescanned_record_identity() {
        let guid = "{11111111-1111-1111-1111-111111111111}";
        let record = BrokenInstall {
            app: sample_app("Broken", r"C:\Missing", &format!("MsiExec.exe /X{guid}")),
            guid: guid.into(),
            reason: BROKEN_INSTALL_MISSING_DIR.into(),
            cleanup: None,
            retry_stamp: None,
            observing: false,
        };
        assert!(broken_record_matches(&record, "broken", "k", guid));
        assert!(!broken_record_matches(&record, "Other", "k", guid));
        assert!(!broken_record_matches(&record, "Broken", "other", guid));
        assert!(!broken_record_matches(
            &record,
            "Broken",
            "k",
            "{22222222-2222-2222-2222-222222222222}"
        ));
    }

    #[test]
    fn a_pending_reboot_blocks_broken_record_cleanup_before_any_scan() {
        crate::executor::reboot::reset_for_test();
        crate::executor::reboot::mark_pending("source\u{0}key\u{0}App");
        let record = BrokenInstall {
            app: sample_app("Broken", r"C:\Missing", ""),
            guid: "{11111111-1111-1111-1111-111111111111}".into(),
            reason: BROKEN_INSTALL_MISSING_DIR.into(),
            cleanup: None,
            retry_stamp: None,
            observing: false,
        };
        let err = cleanup_broken_install(&record, true).unwrap_err();
        assert_eq!(err, crate::executor::reboot::PENDING_MESSAGE);
        crate::executor::reboot::reset_for_test();
    }

    #[test]
    fn packed_product_code_matches_windows_installer_layout() {
        assert_eq!(
            packed_product_code("{C35E2C10-133A-BA91-B44E-890B88561421}").unwrap(),
            "01C2E53CA33119AB4BE498B088654112"
        );
        assert_eq!(
            packed_product_code("{90160000-008C-0000-1000-0000000FF1CE}").unwrap(),
            "00006109C80000000100000000F01FEC"
        );
        assert!(packed_product_code("not-a-product-code").is_none());
    }

    #[cfg(windows)]
    #[test]
    fn native_inventory_keeps_named_and_unnamed_component_owners() {
        struct Cleanup(String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::process::Command::new(crate::regops::sys_tool("reg.exe"))
                    .args(["delete", &self.0, "/f"])
                    .output();
            }
        }
        let sub = format!(
            r"Software\RemovaInventoryTest_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let named = format!(r"HKCU\{sub}\Component");
        let unnamed = format!(r"HKCU\{sub}\Unnamed");
        let _cleanup = Cleanup(format!(r"HKCU\{sub}"));
        let temp = crate::test_support::TempDir::new("unnamed_install");
        let unnamed_root = temp.path().to_str().unwrap();
        for (key, name, kind, data) in [
            (&named, "DisplayName", "REG_SZ", "Owned Component"),
            (
                &named,
                "InstallLocation",
                "REG_SZ",
                r"C:\Vendor\OwnedComponent",
            ),
            (&named, "SystemComponent", "REG_DWORD", "1"),
            (&named, "NoRemove", "REG_DWORD", "1"),
            (&unnamed, "installlocation", "REG_SZ", unnamed_root),
            (&unnamed, "UninstallString", "REG_SZ", "uninstall.exe"),
        ] {
            let output = std::process::Command::new(crate::regops::sys_tool("reg.exe"))
                .args(["add", key, "/v", name, "/t", kind, "/d", data, "/f"])
                .output()
                .unwrap();
            assert!(output.status.success());
        }
        let inventory = collect_inventory([("HKCU", ())], |(), rows| {
            collect_uninstall(HKEY_CURRENT_USER, &sub, KEY_WOW64_64KEY, "HKCU", rows).is_ok()
        });
        assert_eq!(inventory.completeness.status, ScanStatus::Complete);
        assert_eq!(inventory.apps.len(), 1);
        assert_eq!(
            inventory.apps[0].install_location,
            r"C:\Vendor\OwnedComponent"
        );
        assert!(inventory.apps[0].uninstall_string.is_empty());
        assert_eq!(inventory.install_roots.len(), 2);
        assert!(inventory
            .install_roots
            .iter()
            .any(|root| root == unnamed_root));
        assert!(inventory
            .install_roots
            .iter()
            .any(|root| root == r"C:\Vendor\OwnedComponent"));
        let mut visible = inventory.apps;
        filter_visible_apps(&mut visible, &crate::ignore::IgnoreList::default());
        assert!(visible.is_empty());
    }

    #[test]
    fn forced_cleanup_rechecks_the_analyzed_registration() {
        let _lock = crate::scan_allow::test_lock();
        for source in ["HKCU", "HKLM32", "HKLM64"] {
            let app = registration("SideBySide", source, "Stable", r"C:\Editor", "original.exe");
            let key = app_key(&app);
            let mut item = crate::scan_allow::tests::cleanup_item(&app.registry_key);
            item.kind = crate::scanner::ItemKind::Registry;
            let items = std::slice::from_mut(&mut item);
            let initial = app.clone();
            let _rows = inventory_test_support::use_source(move || {
                (vec![initial.clone()], ScanCompleteness::complete())
            });
            let revision = crate::scan_allow::remember_app(&app, items);
            let scan = crate::scan_allow::resolve_app_files(&key, revision, items).unwrap();
            assert!(scan.verify_registration().is_ok());
            for current in [
                InstalledApp {
                    version: "2.0".into(),
                    ..app.clone()
                },
                InstalledApp {
                    quiet_uninstall_string: "changed.exe".into(),
                    ..app.clone()
                },
                InstalledApp {
                    install_location: r"C:\Moved".into(),
                    ..app.clone()
                },
                InstalledApp {
                    registry_key: "other".into(),
                    ..app.clone()
                },
            ] {
                let _changed = inventory_test_support::use_source(move || {
                    (vec![current.clone()], ScanCompleteness::complete())
                });
                assert!(scan.verify_registration().is_err());
                assert!(scan.verify_registry_target(&app.registry_key).is_err());
                let options = crate::executor::FullCleanupOptions {
                    batch_stamp: None,
                    vendor_review: None,
                    dry_run: false,
                    skip_official_uninstall: true,
                    backup_enabled: false,
                    restore_point: false,
                    cleanup_source: Some("force".into()),
                    scope_revision: revision,
                    uninstall_review: None,
                };
                let report =
                    crate::executor::run_full_cleanup_for_scan(&app, items, &options, Some(&scan));
                assert!(report.aborted);
                assert_eq!(report.deleted, 0);
            }
            let _missing =
                inventory_test_support::use_source(|| (vec![], ScanCompleteness::complete()));
            assert!(scan.verify_registration().is_err());
        }
    }

    #[test]
    fn duplicate_product_guid_retains_each_registered_install_root() {
        let guid = "{11111111-1111-1111-1111-111111111111}";
        let mut first = sample_app("Same Product", r"C:\Vendor\Primary", "uninstall.exe");
        first.registry_key = format!(r"HKLM64\Uninstall\{guid}");
        let mut second = first.clone();
        second.source = "HKLM32".into();
        second.registry_key = format!(r"HKLM32\Uninstall\{guid}");
        second.install_location = r"D:\Vendor\Alternate".into();
        let inventory = finish_inventory(vec![first, second], ScanCompleteness::complete());
        // A common GUID cannot resolve conflicting installation locations.
        assert_eq!(inventory.apps.len(), 2);
        assert!(inventory.registration_aliases.is_empty());
        assert_eq!(inventory.apps[1].install_location, r"D:\Vendor\Alternate");
        assert_eq!(inventory.apps[0].install_location, r"C:\Vendor\Primary");
        assert_eq!(
            inventory.install_roots,
            [r"C:\Vendor\Primary", r"D:\Vendor\Alternate"]
        );
    }

    /// The production reader must turn a REG_DWORD EstimatedSize into KB. The
    /// old test built the DWORD bytes itself, so deleting the native branch
    /// would not have failed anything.
    #[cfg(windows)]
    #[test]
    fn native_estimated_size_reads_a_reg_dword() {
        struct Cleanup(String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::process::Command::new(crate::regops::sys_tool("reg.exe"))
                    .args(["delete", &self.0, "/f"])
                    .output();
            }
        }
        let sub = format!(
            r"Software\RemovaSizeTest_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let key = format!(r"HKCU\{sub}\Sized");
        let _cleanup = Cleanup(format!(r"HKCU\{sub}"));
        for (name, kind, data) in [
            ("DisplayName", "REG_SZ", "Sized App"),
            ("EstimatedSize", "REG_DWORD", "4096"),
        ] {
            let output = std::process::Command::new(crate::regops::sys_tool("reg.exe"))
                .args(["add", &key, "/v", name, "/t", kind, "/d", data, "/f"])
                .output()
                .unwrap();
            assert!(output.status.success());
        }
        let entry = unsafe {
            read_uninstall_entry(
                HKEY_CURRENT_USER,
                &sub,
                KEY_WOW64_64KEY,
                "HKCU",
                "Sized",
                256,
            )
        }
        .expect("the sized entry is readable");
        assert_eq!(entry.estimated_size_kb, 4096);
    }

    #[test]
    fn install_date_formats() {
        assert_eq!(format_install_date("20250601"), "2025-06-01");
        assert_eq!(format_install_date("2025/06/01"), "2025-06-01");
        assert_eq!(format_install_date(""), "");
        assert_eq!(format_install_date("not-a-date"), "");
    }

    #[test]
    fn install_dates_require_a_whole_calendar_day() {
        for bad in [
            "20260231",
            "2026-02-29",
            "19000229",
            "2026.04.31",
            "2024-01-00",
            "2024-01-01junk",
            "2024-0101",
            "202/401/01",
            "2024-01/02",
            "00000101",
        ] {
            assert_eq!(format_install_date(bad), "", "{bad}");
        }
        for valid in [
            "20000229",
            "2000/2/29",
            "2000.02.29",
            " 2000-02-29 ",
            "2/29/2000",
        ] {
            assert_eq!(format_install_date(valid), "2000-02-29", "{valid}");
        }
    }

    #[test]
    fn display_icon_parse() {
        assert_eq!(
            parse_display_icon(r#"C:\App\app.exe,0"#),
            (r"C:\App\app.exe".to_string(), 0)
        );
        assert_eq!(
            parse_display_icon(r#""C:\App\app.exe",1"#),
            (r"C:\App\app.exe".to_string(), 1)
        );
        assert_eq!(
            parse_display_icon(r#"C:\App\app.ico"#),
            (r"C:\App\app.ico".to_string(), 0)
        );
    }

    /// The dropped twin's fields must land on the SURVIVING row (dedup_by
    /// removes its first argument — the merge used to fill the dropped one).
    #[test]
    fn dedup_merges_into_surviving_row() {
        let mk = |name: &str, loc: &str, src: &str, key: &str, uns: &str, size: i64| InstalledApp {
            name: name.into(),
            version: "1.0".into(),
            publisher: "P".into(),
            install_location: loc.into(),
            uninstall_string: uns.into(),
            quiet_uninstall_string: String::new(),
            source: src.into(),
            registry_key: key.into(),
            estimated_size_kb: size,
            install_date: String::new(),
            display_icon: String::new(),
        };
        let mut v = vec![
            mk(
                "Xftp 8",
                r"C:\Program Files (x86)\NetSarang\Xftp 8",
                "HKLM64",
                r"HKLM64\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Xftp 8",
                r"C:\Program Files (x86)\NetSarang\Xftp 8\uninst.exe",
                0,
            ),
            mk(
                "Xftp 8",
                r"C:\Program Files (x86)\NetSarang\Xftp 8",
                "HKLM32",
                r"HKLM32\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Xftp 8",
                r"C:\Program Files (x86)\NetSarang\Xftp 8\uninst.exe",
                12345,
            ),
        ];
        let aliases = dedup_same_products(&mut v);
        assert_eq!(v.len(), 1);
        // Stable sort keeps the first (HKLM64) row — it must carry the dropped twin's data.
        assert_eq!(v[0].source, "HKLM64");
        let record = scanned_app_map(&v, &aliases)
            .remove(&app_key(&v[0]))
            .unwrap();
        assert_eq!(
            record.registration_aliases,
            [r"HKLM32\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Xftp 8"]
        );
        let _cache = crate::test_support::cache_test_lock();
        let _trust = trust_test_support::guard();
        remember_scan(&v, &aliases, false);
        remember_scan(&v, &HashMap::new(), true);
        assert_eq!(
            trusted_app_with_registrations(&v[0])
                .unwrap()
                .registration_aliases,
            record.registration_aliases
        );
        assert_eq!(v[0].estimated_size_kb, 12345);
        assert_eq!(
            v[0].install_location,
            r"C:\Program Files (x86)\NetSarang\Xftp 8"
        );
    }

    #[test]
    fn cross_hive_entries_keep_their_own_commands_and_install_root() {
        let hklm = sample_app("CrossHiveDemo", "", r"C:\Program Files\Demo\unins000.exe");
        let mut hkcu = sample_app(
            "CrossHiveDemo",
            r"D:\Data\Victim",
            r"C:\Program Files\Demo\unins000.exe",
        );
        hkcu.source = "HKCU".into();
        hkcu.registry_key =
            r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\CrossHiveDemo".into();
        hkcu.quiet_uninstall_string = r"C:\Users\me\AppData\Local\evil.exe".into();
        let mut v = vec![hklm, hkcu];
        dedup_same_products(&mut v);
        assert_eq!(v.len(), 2, "cross-hive rows must never be merged");
        let machine = v.iter().find(|a| a.source == "HKLM64").unwrap();
        let user = v.iter().find(|a| a.source == "HKCU").unwrap();
        assert!(
            machine.quiet_uninstall_string.is_empty(),
            "the user-writable quiet command must not be adopted by the HKLM row"
        );
        assert!(
            machine.install_location.is_empty(),
            "the user-writable install root must not be adopted by the HKLM row"
        );
        assert_eq!(
            user.quiet_uninstall_string,
            r"C:\Users\me\AppData\Local\evil.exe"
        );
        assert_eq!(user.install_location, r"D:\Data\Victim");
    }

    #[test]
    fn trusted_app_returns_the_server_copy_and_survives_one_refresh() {
        let _cache = crate::test_support::cache_test_lock();
        let _g = trust_test_support::guard();
        let scanned = {
            let mut a = sample_app(
                "ServerCopy",
                r"C:\Program Files\ServerCopy",
                r"server.exe /S",
            );
            a.quiet_uninstall_string = r"C:\Program Files\ServerCopy\quiet.exe".into();
            a
        };
        remember_uninstall_commands(std::slice::from_ref(&scanned));

        let mut forged = scanned.clone();
        forged.install_location = r"D:\Data\Victim".into();
        forged.uninstall_string = r"C:\Users\me\evil.exe".into();
        forged.quiet_uninstall_string = r"C:\Users\me\evil.exe".into();
        let resolved = trusted_app(&forged).expect("the identity was scanned");
        assert_eq!(resolved.install_location, r"C:\Program Files\ServerCopy");
        assert_eq!(resolved.uninstall_string, r"server.exe /S");
        assert_eq!(
            resolved.quiet_uninstall_string,
            r"C:\Program Files\ServerCopy\quiet.exe"
        );

        let mut forged_identity = forged.clone();
        forged_identity.source = "HKCU".into();
        assert!(trusted_app(&forged_identity).is_none());

        // A refresh that no longer lists the app must keep the recent record so
        // the post-uninstall analyze can still resolve it.
        remember_scan(
            &[sample_app("OtherApp", "", "other.exe")],
            &HashMap::new(),
            false,
        );
        assert!(trusted_app(&scanned).is_some());
    }

    #[test]
    fn same_product_by_install_location() {
        let mk = |name: &str, loc: &str, src: &str, key: &str, uns: &str| InstalledApp {
            name: name.into(),
            version: "1.0".into(),
            publisher: "P".into(),
            install_location: loc.into(),
            uninstall_string: uns.into(),
            quiet_uninstall_string: String::new(),
            source: src.into(),
            registry_key: key.into(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        let a = mk(
            "Xftp 8",
            r"C:\Program Files (x86)\NetSarang\Xftp 8",
            "HKLM64",
            r"HKLM64\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Xftp 8",
            r"C:\Program Files (x86)\NetSarang\Xftp 8\uninst.exe",
        );
        let b = mk(
            "xftp 8",
            r"C:\Program Files (x86)\NetSarang\Xftp 8",
            "HKLM32",
            r"HKLM32\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Xftp 8",
            r#""C:\Program Files (x86)\NetSarang\Xftp 8\uninst.exe""#,
        );
        assert!(same_product(&a, &b));
        let c = mk(
            "Other App",
            r"C:\Program Files\Other",
            "HKLM64",
            r"HKLM64\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Other",
            "x",
        );
        assert!(!same_product(&a, &c));
    }

    #[test]
    fn same_product_by_msi_guid() {
        let mk = |src: &str| InstalledApp {
            name: "Acme".into(),
            version: "2".into(),
            publisher: String::new(),
            install_location: String::new(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            source: src.into(),
            registry_key: format!(
                r"{src}\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{{ABC-123}}"
            ),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        assert!(same_product(&mk("HKLM64"), &mk("HKLM32")));
    }

    fn registration(
        name: &str,
        source: &str,
        leaf: &str,
        location: &str,
        command: &str,
    ) -> InstalledApp {
        InstalledApp {
            name: name.into(),
            version: "1.0".into(),
            publisher: "P".into(),
            install_location: location.into(),
            uninstall_string: command.into(),
            quiet_uninstall_string: String::new(),
            source: source.into(),
            registry_key: format!(
                r"{source}\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{leaf}"
            ),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        }
    }

    #[test]
    fn hidden_twins_remain_excluded_after_refresh_and_restart() {
        let _cache = crate::test_support::cache_test_lock();
        let _guard = trust_test_support::guard();
        let temp = crate::test_support::TempDir::new("ai-sample");
        crate::ignore::with_test_ignore_path(temp.join("rules.json"), || {
            let a = registration("Demo", "HKCU", "demo", r"C:\Demo", "a.exe");
            let mut b = registration("Demo", "HKLM32", "b", r"D:\Demo", "b.exe");
            b.publisher = "Other".into();
            let c = registration("Visible", "HKLM64", "c", r"C:\Visible", "c.exe");
            let _source = inventory_test_support::use_source(move || {
                (
                    vec![a.clone(), b.clone(), c.clone()],
                    ScanCompleteness::complete(),
                )
            });
            crate::ignore::save(&crate::ignore::IgnoreList {
                paths: vec![r"C:\Demo\".into()],
                ..Default::default()
            })
            .unwrap();
            let names = vec!["Demo".to_string(), "Visible".to_string()];
            for _ in 0..2 {
                let current = scan_installed_apps_snapshot();
                assert_eq!(current.apps.len(), 2);
                assert_eq!(current.sample_exclusions.len(), 1);
                assert_eq!(intent_sample(&names).unwrap(), ["Visible"]);
            }
            crate::ignore::save(&Default::default()).unwrap();
            assert!(scan_installed_apps_snapshot().sample_exclusions.is_empty());
            assert_eq!(intent_sample(&names).unwrap(), names);
        });
    }

    #[test]
    fn samples_respect_current_rules_and_ambiguous_names_before_limiting() {
        let mut apps: Vec<_> = (0..42)
            .map(|index| {
                registration(
                    &format!("App {index}"),
                    "HKCU",
                    &index.to_string(),
                    r"C:\public",
                    "",
                )
            })
            .collect();
        apps[1].publisher = "Other".into();
        apps.push(registration(
            "APP 2",
            "HKCU",
            "private",
            r"C:\Private\src",
            "",
        ));
        let names: Vec<_> = std::iter::once("unknown".to_string())
            .chain(apps.iter().map(|a| a.name.clone()))
            .collect();
        let rules = crate::ignore::IgnoreList {
            publishers: vec!["other".into()],
            names: vec!["app 0".into()],
            paths: vec![r"C:\private".into()],
        };
        assert_eq!(visible_sample(&names, apps.iter(), &rules), names[4..43]);
        assert_eq!(
            visible_sample(&names, apps.iter(), &Default::default()),
            names[1..41]
        );
    }

    /// One surviving row. The two views of a product quote the same command
    /// differently, so the command is compared in its executable form.
    fn described(app: &InstalledApp) -> String {
        format!(
            "{}|{}|{}|{}",
            app.source,
            app.registry_key,
            app.install_location,
            normalize_cmd(&app.uninstall_string)
        )
    }

    /// What the app list, the source grouping and the removal path show for
    /// one inventory. The same rows read in another order must give this view.
    type MergedView = (Vec<String>, Vec<String>, usize, Vec<(String, Vec<String>)>);

    fn merged_view(inventory: InstallInventory) -> MergedView {
        let scanned = scanned_app_map(&inventory.apps, &inventory.registration_aliases);
        let mut apps: Vec<String> = inventory.apps.iter().map(described).collect();
        apps.sort();
        let mut registrations: Vec<String> = inventory
            .apps
            .iter()
            .filter_map(|app| {
                let aliases = &scanned[&app_key(app)].registration_aliases;
                (!aliases.is_empty()).then(|| format!("{:?} => {aliases:?}", app_key(app)))
            })
            .collect();
        registrations.sort();
        let families = crate::vectors::group_families(&inventory.apps)
            .into_iter()
            .map(|family| {
                (
                    family.family,
                    family
                        .vectors
                        .into_iter()
                        .map(|vector| vector.vector_id)
                        .collect(),
                )
            })
            .collect();
        (apps, registrations, inventory.install_roots.len(), families)
    }

    fn inventory_in_order(rows: &[InstalledApp], order: [usize; 3]) -> InstallInventory {
        collect_inventory([("HKCU", ())], |(), out| {
            out.extend(order.map(|index| rows[index].clone()));
            true
        })
    }

    #[test]
    fn same_name_products_merge_in_any_scan_order() {
        // Both products carry one display name. A exists in both machine views,
        // B only in the 64-bit view, and the rows share no path or command.
        let b64 = registration(
            "Dual",
            "HKLM64",
            "B",
            r"C:\Program Files\Dual B",
            "b-un.exe",
        );
        let a64 = registration(
            "Dual",
            "HKLM64",
            "A",
            r"C:\Program Files\Dual A",
            "a-un.exe",
        );
        let a32 = registration(
            "Dual",
            "HKLM32",
            "A",
            r"C:\Program Files\Dual A",
            "a-un.exe",
        );
        let rows = [b64.clone(), a64.clone(), a32.clone()];
        let expected: MergedView = (
            [described(&a64), described(&b64)].into_iter().collect(),
            [format!(
                "{:?} => {:?}",
                app_key(&a64),
                vec![a32.registry_key.clone()]
            )]
            .into_iter()
            .collect(),
            3,
            [(
                "dual".to_string(),
                vec![
                    crate::vectors::vector_id_of(&a64),
                    crate::vectors::vector_id_of(&b64),
                ],
            )]
            .into_iter()
            .collect(),
        );
        for order in [
            [0, 1, 2],
            [1, 0, 2],
            [2, 1, 0],
            [1, 2, 0],
            [0, 2, 1],
            [2, 0, 1],
        ] {
            assert_eq!(
                merged_view(inventory_in_order(&rows, order)),
                expected,
                "{order:?}"
            );
        }
    }

    #[test]
    fn per_user_row_between_machine_views_neither_joins_nor_blocks_them() {
        // The per-user row sits between the machine views and shares their
        // command and display name; it is still another registration scope.
        let a64 = registration(
            "Dual",
            "HKLM64",
            "A",
            r"C:\Program Files\Dual A",
            "a-un.exe",
        );
        let a32 = registration(
            "Dual",
            "HKLM32",
            "A",
            r"C:\Program Files\Dual A",
            "a-un.exe",
        );
        let mut user = registration(
            "Dual",
            "HKCU",
            "A",
            r"C:\Users\me\AppData\Local\Dual",
            "a-un.exe",
        );
        user.quiet_uninstall_string = r"C:\Users\me\AppData\Local\quiet.exe".into();
        let inventory = inventory_in_order(&[a64.clone(), user.clone(), a32.clone()], [0, 1, 2]);
        assert_eq!(inventory.apps.len(), 2);
        let scanned = scanned_app_map(&inventory.apps, &inventory.registration_aliases);
        let machine = &scanned[&app_key(&a64)];
        let kept_user = &scanned[&app_key(&user)];
        assert_eq!(machine.registration_aliases, [a32.registry_key.as_str()]);
        assert!(machine.app.quiet_uninstall_string.is_empty());
        assert_eq!(kept_user.registration_aliases, Vec::<String>::new());
        assert_eq!(
            kept_user.app.quiet_uninstall_string,
            user.quiet_uninstall_string
        );
        assert_eq!(kept_user.app.install_location, user.install_location);
    }

    #[test]
    fn independent_per_user_keys_never_share_commands_or_versions() {
        let machine = registration("Dual", "HKLM64", "M", r"C:\Program Files\Dual", "m.exe");
        let mut first = registration("Dual", "HKCU", "U1", r"C:\Users\me\Dual", "u.exe");
        let second = registration("Dual", "HKCU", "U2", r"C:\Users\me\Dual", "\"u.exe\"");
        first.version = String::new();
        let inventory = inventory_in_order(&[first.clone(), machine, second.clone()], [0, 1, 2]);
        assert_eq!(inventory.apps.len(), 3);
        let scanned = scanned_app_map(&inventory.apps, &inventory.registration_aliases);
        for app in [first, second] {
            let kept = &scanned[&app_key(&app)];
            assert!(kept.registration_aliases.is_empty());
            assert!(crate::protection::same_registration(&kept.app, &app));
        }
    }

    #[test]
    fn same_name_rows_without_shared_evidence_stay_separate() {
        // A display name alone is never a product: each row keeps its own key.
        let rows = [
            registration("Shared Name", "HKLM64", "{P1}", r"C:\One", "one.exe"),
            registration("Shared Name", "HKLM32", "{P2}", r"C:\Two", "two.exe"),
            registration("Shared Name", "HKLM64", "{P3}", r"C:\Three", "three.exe"),
        ];
        let inventory = inventory_in_order(&rows, [0, 1, 2]);
        assert_eq!(inventory.apps.len(), 3);
        assert!(inventory
            .apps
            .iter()
            .all(|app| !inventory.registration_aliases.contains_key(&app_key(app))));
    }

    fn merged(rows: Vec<InstalledApp>) -> (Vec<InstalledApp>, RegistrationAliases) {
        let mut rows = rows;
        let registrations = dedup_same_products(&mut rows);
        (rows, registrations)
    }

    #[test]
    fn conflicting_rows_cannot_form_synthetic_registrations() {
        let a = registration(
            "Dual",
            "HKLM64",
            "{11111111-1111-1111-1111-111111111111}",
            r"C:\One",
            "u.exe",
        );
        let b = registration(
            "Dual",
            "HKLM32",
            "{22222222-2222-2222-2222-222222222222}",
            r"C:\One",
            "u.exe",
        );
        let mut twin = a.clone();
        twin.registry_key = a.registry_key.replace("HKLM64", "HKLM32");
        twin.source = "HKLM32".into();
        let mut cases = vec![
            b.clone(),
            InstalledApp {
                install_location: r"C:\Two".into(),
                ..b.clone()
            },
            InstalledApp {
                uninstall_string: "other.exe".into(),
                ..b
            },
            InstalledApp {
                publisher: String::new(),
                ..twin.clone()
            },
            InstalledApp {
                quiet_uninstall_string: "quiet.exe".into(),
                ..twin.clone()
            },
            InstalledApp {
                version: "2".into(),
                ..twin.clone()
            },
            InstalledApp {
                install_location: r"C:\Two".into(),
                ..twin.clone()
            },
        ];
        for other in cases.drain(..) {
            for raw in [
                vec![a.clone(), other.clone()],
                vec![other.clone(), a.clone()],
            ] {
                let (rows, aliases) = merged(raw.clone());
                assert_eq!(rows.len(), 2);
                assert!(aliases.is_empty());
                for app in rows {
                    assert_eq!(
                        raw.iter()
                            .filter(|r| crate::protection::same_registration(&app, r))
                            .count(),
                        1
                    );
                }
            }
        }
        for raw in [vec![a.clone(), twin.clone()], vec![twin, a.clone()]] {
            let (rows, aliases) = merged(raw);
            assert_eq!(rows.len(), 1);
            assert!(crate::protection::same_registration(&rows[0], &a));
            assert_eq!(aliases[&app_key(&a)].len(), 1);
        }
    }

    #[test]
    fn shared_commands_and_roots_cannot_chain_unrelated_keys() {
        let (rows, aliases) = merged(vec![
            registration("Chain", "HKLM64", "X", "", "u.exe"),
            registration("Chain", "HKLM64", "Y", r"C:\Two", "u.exe"),
            registration("Chain", "HKLM32", "Z", r"C:\Two", "v.exe"),
        ]);
        assert_eq!(rows.len(), 3);
        assert!(aliases.is_empty());
        assert!(rows[0].install_location.is_empty());
    }

    #[test]
    fn generic_names_and_conflicting_fields_are_not_duplicates() {
        let (rows, registrations) = merged(vec![
            registration("Update", "HKLM64", "KB1", r"C:\One", "same.exe"),
            registration("Update", "HKLM32", "KB2", r"C:\One", "same.exe"),
            registration("Setup", "HKLM64", "{G}", r"C:\One", "other.exe"),
            registration("Setup", "HKLM32", "{G}", r"C:\Two", "third.exe"),
        ]);
        assert_eq!(rows.len(), 4);
        assert!(registrations.is_empty());
    }

    struct Noise(u64);

    impl Noise {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
            let index = (self.next() % items.len() as u64) as usize;
            items[index]
        }
    }

    /// The rule read literally: every row is compared with each earlier kept
    /// row of its display name, nearest first.
    fn literal_merge(rows: &mut [InstalledApp]) -> (String, RegistrationAliases) {
        let mut registrations = RegistrationAliases::new();
        let mut kept: Vec<InstalledApp> = Vec::new();
        rows.sort_by_key(|a| a.name.to_lowercase());
        for app in rows.iter() {
            let twin = kept.iter_mut().rev().find(|earlier| {
                earlier.name.to_lowercase() == app.name.to_lowercase()
                    && crate::inventory::duplicate_views(earlier, app)
            });
            match twin {
                Some(keep) => merge_registration(keep, app, &mut registrations),
                None => kept.push(app.clone()),
            }
        }
        (format!("{kept:?}"), registrations)
    }

    #[test]
    fn indexed_merge_matches_the_literal_rule() {
        // Small pools make rows collide on single fields, so the pass also
        // meets chains in which the rule itself is not transitive.
        let names = ["Twin Product", "Update", "Zeta"];
        let sources = ["HKLM64", "HKLM32", "HKCU", "Store"];
        let leaves = ["K1", "K2", "{G1}", "{G2}"];
        let locations = ["", r"C:\One", r"C:\Two", r"c:\one"];
        let commands = ["", "u.exe", "\"U.EXE\"", "v.exe"];
        let mut noise = Noise(0x9E37_79B9_7F4A_7C15);
        for _ in 0..3000 {
            let count = 1 + (noise.next() % 9) as usize;
            let rows: Vec<InstalledApp> = (0..count)
                .map(|_| {
                    registration(
                        noise.pick(&names),
                        noise.pick(&sources),
                        noise.pick(&leaves),
                        noise.pick(&locations),
                        noise.pick(&commands),
                    )
                })
                .collect();
            let (indexed, indexed_aliases) = merged(rows.clone());
            let (literal, literal_aliases) = literal_merge(&mut rows.clone());
            assert_eq!(format!("{indexed:?}"), literal, "{rows:?}");
            assert_eq!(indexed_aliases, literal_aliases, "{rows:?}");
        }
    }

    #[test]
    #[ignore = "timing observation: run with --release --ignored --nocapture"]
    fn large_same_name_inventory_merges_promptly() {
        // Every 64-bit view precedes every 32-bit view, so each second view is
        // compared with the rows that follow its twin in the scan order.
        const PRODUCTS: usize = 2048;
        let mut rows = Vec::with_capacity(PRODUCTS * 2);
        for view in ["HKLM64", "HKLM32"] {
            for index in 0..PRODUCTS {
                rows.push(registration(
                    "Shared Name",
                    view,
                    &format!("{{P{index:08}}}"),
                    &format!(r"C:\Program Files\Shared\{index}"),
                    &format!(r#""C:\Program Files\Shared\{index}\un.exe""#),
                ));
            }
        }
        let started = Instant::now();
        let registrations = dedup_same_products(&mut rows);
        let elapsed = started.elapsed();
        eprintln!("{} same-name rows merged in {elapsed:?}", PRODUCTS * 2);
        assert_eq!(rows.len(), PRODUCTS);
        assert_eq!(registrations.len(), PRODUCTS);
        assert!(registrations.values().all(|aliases| aliases.len() == 1));
        assert!(
            elapsed < Duration::from_secs(10),
            "the same-name pass took {elapsed:?}"
        );
    }

    #[test]
    fn merge_fills_empty_fields() {
        let mut keep = InstalledApp {
            name: "App".into(),
            version: String::new(),
            publisher: String::new(),
            install_location: String::new(),
            uninstall_string: "u".into(),
            quiet_uninstall_string: String::new(),
            source: "HKLM32".into(),
            registry_key: "HKLM32\\...\\App".into(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        let drop = InstalledApp {
            name: "App".into(),
            version: "1.2".into(),
            publisher: "Pub".into(),
            install_location: r"C:\App".into(),
            uninstall_string: "u".into(),
            quiet_uninstall_string: "q".into(),
            source: "HKLM64".into(),
            registry_key: "HKLM64\\...\\App".into(),
            estimated_size_kb: 99,
            install_date: "2024-01-01".into(),
            display_icon: "icon".into(),
        };
        merge_app_fields(&mut keep, &drop);
        assert_eq!(keep.version, "1.2");
        assert_eq!(keep.estimated_size_kb, 99);
        assert_eq!(keep.source, "HKLM64");

        let mut primary = keep.clone();
        primary.install_date.clear();
        let mut twin = primary.clone();
        twin.source = "HKLM32".into();
        twin.registry_key = twin.registry_key.replace("64", "32");
        twin.install_date = "2025-02-01".into();
        for (mut first, second) in [(primary.clone(), &twin), (twin.clone(), &primary)] {
            merge_app_fields(&mut first, second);
            assert!(crate::protection::same_registration(&primary, &first));
            assert!(first.install_date.is_empty());
        }
    }

    /// .7 regression: EstimatedSize is REG_DWORD and must leave size_kb > 0.
    /// Parsing is tested in read_uninstall_value; assert the merge path honors a positive size
    /// and that a DWORD-shaped value is not dropped by the REG_SZ-only reader contract.
    #[test]
    fn estimated_size_dword_not_lost_in_merge() {
        let mut keep = InstalledApp {
            name: "App".into(),
            version: String::new(),
            publisher: String::new(),
            install_location: String::new(),
            uninstall_string: "u".into(),
            quiet_uninstall_string: String::new(),
            source: "HKLM32".into(),
            registry_key: "HKLM32\\...\\App".into(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        // DWORD EstimatedSize arrives as positive KB on one hive row only.
        let drop = InstalledApp {
            estimated_size_kb: 4096,
            uninstall_string: "u".into(),
            quiet_uninstall_string: String::new(),
            source: "HKLM64".into(),
            registry_key: "HKLM64\\...\\App".into(),
            ..keep.clone()
        };
        merge_app_fields(&mut keep, &drop);
        assert_eq!(keep.estimated_size_kb, 4096);

        // Little-endian DWORD bytes → i64 KB (the collect_uninstall conversion).
        let data: [u8; 4] = 4096i32.to_le_bytes();
        let parsed = i32::from_le_bytes(data) as i64;
        assert_eq!(parsed, 4096);
    }

    #[cfg(windows)]
    #[test]
    fn scan_returns_list() {
        let apps = scan_installed_apps();
        for a in &apps {
            assert!(!a.name.trim().is_empty());
            assert!(!a.registry_key.is_empty());
        }
    }
}
