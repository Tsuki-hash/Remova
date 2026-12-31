//! Per-process observations. A lost IPC response never becomes permission to run
//! the same operation a second time. No command lines or row data are persisted.
use super::{FullCleanupReport, OfficialUninstallResult};
use crate::{apps::InstalledApp, protection::same_registration};
use std::{
    cell::Cell,
    collections::BTreeMap,
    sync::{
        atomic::{AtomicU8, Ordering},
        Mutex,
    },
};

struct Record {
    target: InstalledApp,
    report: Option<FullCleanupReport>,
    late: Option<OfficialUninstallResult>,
}
static ENTRIES: Mutex<BTreeMap<u32, Record>> = Mutex::new(BTreeMap::new());
const IDLE: u8 = 0;
const WATCHING: u8 = 1;
const UNCONFIRMED: u8 = 2;
static OBSERVATION: AtomicU8 = AtomicU8::new(IDLE);
thread_local! { static CURRENT: Cell<Option<u32>> = const { Cell::new(None) }; }

pub(crate) fn start(id: u32, target: &InstalledApp) -> Result<(), String> {
    let mut entries = ENTRIES.lock().map_err(|_| "batch:state")?;
    while entries.len() >= 512 {
        let Some(key) = entries
            .iter()
            .find(|(_, entry)| entry.report.is_some() || entry.late.is_some())
            .map(|(&key, _)| key)
        else {
            return Err("batch:state".into());
        };
        entries.remove(&key);
    }
    entries.insert(
        id,
        Record {
            target: target.clone(),
            report: None,
            late: None,
        },
    );
    CURRENT.set(Some(id));
    Ok(())
}

pub(crate) fn finish(id: u32, report: &FullCleanupReport) {
    CURRENT.set(None);
    if let Ok(mut entries) = ENTRIES.lock() {
        if let Some(entry) = entries.get_mut(&id) {
            entry.report = Some(report.clone());
        }
    }
}
/// A separate review has no cleanup report. Keep its actual outcome for
/// read-only inspection, including when the renderer lost the reply.
pub(crate) fn single(
    id: u32,
    app: &InstalledApp,
    run: impl FnOnce() -> Result<OfficialUninstallResult, String>,
) -> Result<OfficialUninstallResult, String> {
    start(id, app)?;
    let result = run();
    CURRENT.set(None);
    let outcome = match &result {
        Ok(r) if super::uninstall::observing(&r.message) => return result,
        Ok(r) => r.clone(),
        Err(message) => OfficialUninstallResult {
            ok: false,
            had_command: false,
            message: message.clone(),
            uninstall_review: None,
            reboot_initiated: false,
            reboot_gate_persisted: true,
            review_record_failed: false,
        },
    };
    if let Ok(mut entries) = ENTRIES.lock() {
        if let Some(entry) = entries.get_mut(&id) {
            entry.late.get_or_insert(outcome);
        }
    }
    result
}
pub(super) fn begin_wait() -> Option<u32> {
    OBSERVATION.store(WATCHING, Ordering::Release);
    CURRENT.get()
}

pub(super) fn observed(id: Option<u32>, app: &InstalledApp, outcome: OfficialUninstallResult) {
    record_observation(id, app, outcome);
    OBSERVATION.store(IDLE, Ordering::Release);
}

pub(super) fn record_observation(
    id: Option<u32>,
    app: &InstalledApp,
    outcome: OfficialUninstallResult,
) {
    if let (Some(id), Ok(mut entries)) = (id, ENTRIES.lock()) {
        if let Some(entry) = entries
            .get_mut(&id)
            .filter(|entry| same_registration(app, &entry.target))
        {
            entry.late = Some(outcome);
        }
    }
}

pub(crate) fn waiting() -> bool {
    OBSERVATION.load(Ordering::Acquire) != IDLE
}

pub(super) fn unconfirmed() {
    OBSERVATION.store(UNCONFIRMED, Ordering::Release);
}

pub(crate) fn measurement_ready() -> Result<(), String> {
    match OBSERVATION.load(Ordering::Acquire) {
        IDLE => Ok(()),
        UNCONFIRMED => Err(super::uninstall::OBSERVER_UNAVAILABLE.into()),
        _ => Err("batch:running".into()),
    }
}

#[derive(serde::Serialize)]
pub(crate) struct Observation {
    operation_id: u32,
    report: Option<FullCleanupReport>,
    late: Option<OfficialUninstallResult>,
}

#[tauri::command]
pub(crate) fn inspect_cleanup_request(
    operation_id: u32,
    app: InstalledApp,
) -> Result<Observation, String> {
    let entries = ENTRIES.lock().map_err(|_| "batch:state")?;
    let entry = entries
        .get(&operation_id)
        .filter(|entry| same_registration(&entry.target, &app))
        .ok_or("batch:expired")?;
    Ok(Observation {
        operation_id,
        report: entry.report.clone(),
        late: entry.late.clone(),
    })
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Target {
    app: InstalledApp,
    receipt: Option<u64>,
}

#[derive(serde::Serialize)]
pub(crate) struct Preflight {
    account: String,
    rules: String,
    states: Vec<&'static str>,
    stamps: Vec<Option<String>>,
    handoffs: Vec<Option<String>>,
    exportable: Vec<bool>,
}

fn guard() -> Result<(), String> {
    if waiting() || super::cleanup_request::active() || crate::config_export::paused() {
        return Err("batch:running".into());
    }
    if !matches!(
        super::reboot::gate_status(),
        super::reboot::GateStatus::Clear
    ) {
        return Err(super::reboot::PENDING_MESSAGE.into());
    }
    Ok(())
}

fn prepare(targets: Vec<Target>) -> Result<Preflight, String> {
    let _guard = super::try_cleanup_lock("batch:running")?;
    guard()?;
    let (ignore, rules) = crate::inventory::visibility()?;
    let sid = crate::sysops::current_user_sid().ok_or("batch:state")?;
    let account = crate::path_seal::map_digest(sid.as_bytes());
    if account.is_empty() {
        return Err("batch:state".into());
    }
    let (states, stamps) = preflight_states(&targets, &ignore)?;
    guard()?;
    if crate::inventory::visibility()?.1 != rules {
        return Err("batch:state".into());
    }
    let handoffs = targets
        .iter()
        .zip(&stamps)
        .map(|(target, stamp)| {
            stamp
                .as_deref()
                .map(|s| issue_handoff(&target.app, s))
                .transpose()
        })
        .collect::<Result<_, _>>()?;
    let exportable = targets
        .iter()
        .zip(&stamps)
        .map(|(t, s)| s.is_some() && crate::config_export::supports(&t.app))
        .collect();
    Ok(Preflight {
        handoffs,
        exportable,
        account,
        rules,
        states,
        stamps,
    })
}

type Checks = (Vec<&'static str>, Vec<Option<String>>);

// Keep the original generation native. The UI can carry the opaque handle
// between confirmation, resumption and retry, but cannot supply a FILETIME.
struct Binding {
    app: InstalledApp,
    generation: u64,
    handle: String,
    handoff: Option<String>,
}

type RegistrationKey = (String, String);
static BINDINGS: Mutex<BTreeMap<RegistrationKey, Binding>> = Mutex::new(BTreeMap::new());

fn key(app: &InstalledApp) -> RegistrationKey {
    (app.source.clone(), app.registry_key.to_lowercase())
}

pub(crate) fn bind_registration(app: &InstalledApp) -> Option<String> {
    let generation = crate::apps::registration_stamp(app)?;
    let mut bindings = BINDINGS.lock().ok()?;
    let key = key(app);
    if let Some(previous) = bindings.get(&key) {
        if previous.generation == generation && same_registration(&previous.app, app) {
            return Some(previous.handle.clone());
        }
    }
    let handle = crate::inventory::token().ok()?;
    bindings.insert(
        key,
        Binding {
            app: app.clone(),
            generation,
            handle: handle.clone(),
            handoff: None,
        },
    );
    Some(handle)
}

pub(crate) fn verify_stamp(app: &InstalledApp, bound: Option<&str>) -> Result<(), String> {
    let Some(handle) = bound else {
        return Ok(());
    };
    let expected = BINDINGS
        .lock()
        .map_err(|_| "batch:state")?
        .get(&key(app))
        .filter(|entry| entry.handle == handle && same_registration(&entry.app, app))
        .map(|entry| entry.generation)
        .ok_or(crate::protection::vendor::IDENTITY)?;
    if crate::apps::registration_stamp(app) != Some(expected) {
        return Err(crate::protection::vendor::IDENTITY.into());
    }
    Ok(())
}

// Session rows retain only the registration handle. Every confirmation
// receives a fresh launch ticket, consumed at the process-creation boundary.
fn issue_handoff(app: &InstalledApp, stamp: &str) -> Result<String, String> {
    let mut bindings = BINDINGS.lock().map_err(|_| "batch:state")?;
    let binding = bindings
        .get_mut(&key(app))
        .filter(|b| b.handle == stamp && same_registration(&b.app, app))
        .ok_or("batch:state")?;
    let ticket = crate::inventory::token()?;
    binding.handoff = Some(ticket.clone());
    Ok(ticket)
}

pub(crate) fn revoke_handoffs() -> Result<(), String> {
    for binding in BINDINGS.lock().map_err(|_| "batch:state")?.values_mut() {
        binding.handoff = None;
    }
    Ok(())
}

pub(crate) fn check_handoff(
    app: &InstalledApp,
    ticket: Option<&str>,
    consume: bool,
) -> Result<(), String> {
    let Some(ticket) = ticket else {
        return Ok(());
    };
    let handle = {
        let mut bindings = BINDINGS.lock().map_err(|_| "batch:state")?;
        let binding = bindings
            .get_mut(&key(app))
            .filter(|b| b.handoff.as_deref() == Some(ticket) && same_registration(&b.app, app))
            .ok_or(crate::protection::vendor::STALE)?;
        if consume {
            binding.handoff = None;
        }
        binding.handle.clone()
    };
    verify_stamp(app, Some(&handle))
}

#[cfg(test)]
pub(crate) fn check_export_pause(app: &InstalledApp) {
    let stamp = bind_registration(app).unwrap();
    let first = issue_handoff(app, &stamp).unwrap();
    assert!(check_handoff(app, Some(&stamp), true).is_err());
    assert!(check_handoff(app, Some(&first), false).is_ok());
    revoke_handoffs().unwrap();
    assert!(check_handoff(app, Some(&first), true).is_err());
    assert_eq!(bind_registration(app).unwrap(), stamp);
    let fresh = issue_handoff(app, &stamp).unwrap();
    let calls = (0..2)
        .filter(|_| check_handoff(app, Some(&fresh), true).is_ok())
        .count();
    assert_eq!(calls, 1);
}

fn preflight_states(
    targets: &[Target],
    ignore: &crate::ignore::IgnoreList,
) -> Result<Checks, String> {
    let (raw, completeness) = crate::apps::scan_install_registrations();
    if completeness.status != crate::scan_contract::ScanStatus::Complete
        || !completeness.failed_roots.is_empty()
    {
        return Err("batch:partial".into());
    }
    let snapshot = crate::msi_target::Snapshot::new(&raw);
    let mut index: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for app in &raw {
        index.entry(key(app)).or_default().push(app);
    }
    // Only a complete inventory can retire entries for removed installations.
    if targets.iter().any(|t| t.receipt.is_none()) {
        BINDINGS
            .lock()
            .map_err(|_| "batch:state")?
            .retain(|k, _| index.contains_key(k));
    }
    let mut stamps = vec![None; targets.len()];
    let states = targets
        .iter()
        .enumerate()
        .map(|(i, target)| {
            let app = &target.app;
            if crate::ignore::require_visible_app(ignore, app).is_err() {
                return "ignored";
            }
            if let Some(receipt) = target.receipt {
                return match super::uninstall_review::verify_with_inventory(
                    app,
                    receipt,
                    Some(&raw),
                ) {
                    Ok(live) if same_registration(app, &live) => "ready",
                    Err(error) if super::uninstall_review::can_recheck(&error) => "unverified",
                    _ => "expired",
                };
            }
            if super::uninstall_review::has_review(app) {
                return "reviewed";
            }
            match index.get(&key(app)).map(Vec::as_slice) {
                Some([live]) if same_registration(live, app) => {
                    if !snapshot.permits_retry(live) {
                        return "changed";
                    }
                    let Some(stamp) = bind_registration(live) else {
                        return "changed";
                    };
                    stamps[i] = Some(stamp);
                    "ready"
                }
                _ => "changed",
            }
        })
        .collect();
    Ok((states, stamps))
}

#[tauri::command]
pub(crate) async fn prepare_batch(targets: Vec<Target>) -> Result<Preflight, String> {
    tauri::async_runtime::spawn_blocking(move || prepare(targets))
        .await
        .map_err(|_| "batch:state")?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::{inventory_test_support, ScannedApp};
    use crate::scan_contract::ScanCompleteness;
    use std::sync::{atomic::AtomicUsize, Arc};

    fn sample_app() -> InstalledApp {
        InstalledApp {
            name: "Preflight Sample".into(),
            source: "HKCU".into(),
            registry_key: r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\RemovaPreflightFixtureNeverInstalled".into(),
            version: "1".into(),
            publisher: "Fixture".into(),
            install_location: r"C:\PreflightFixture".into(),
            uninstall_string: "unused.exe".into(),
            quiet_uninstall_string: String::new(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        }
    }

    #[test]
    fn vendor_preflight_parses_each_nonempty_peer_command_once() {
        crate::test_support::isolated(|| {
            use crate::msi_target::lookup_probe::VENDOR_PARSED as COUNT;
            for (n, m) in [(32, 8), (2000, 200)] {
                let apps = (0..n)
                    .map(|i| InstalledApp {
                        registry_key: format!("HKCU\\Fixture{i}"),
                        name: format!("Owner {i}"),
                        uninstall_string: format!("ExampleTool.exe --product=Prod{i}"),
                        ..sample_app()
                    })
                    .collect::<Vec<_>>();
                let input = apps
                    .iter()
                    .take(m)
                    .map(|app| Target {
                        app: app.clone(),
                        receipt: None,
                    })
                    .collect::<Vec<_>>();
                let _guard = inventory_test_support::use_source(move || {
                    (apps.clone(), ScanCompleteness::complete())
                });
                COUNT.set(0);

                let (states, _) = preflight_states(&input, &Default::default()).unwrap();
                assert_eq!(COUNT.get(), n);
                assert_eq!(states, vec!["ready"; m]);
            }
        });
    }
    #[test]
    fn vendor_snapshot_rechecks_file_aliases_on_every_new_preflight() {
        crate::test_support::isolated(|| {
            let temp = crate::test_support::TempDir::new("vendor-preflight-identity");
            let selected = temp.join("A.exe");
            let other = temp.join("B.exe");
            std::fs::write(&selected, b"a").unwrap();
            std::fs::write(&other, b"b").unwrap();
            let command = |path: &std::path::Path, arg: &str| {
                format!(r#""{}" --product={arg}"#, path.display())
            };
            let app = InstalledApp {
                uninstall_string: command(&selected, "Alpha"),
                ..sample_app()
            };
            let queue = [Target {
                app: app.clone(),
                receipt: None,
            }];
            for (mode, alias) in [("distinct", false), ("alias", true), ("new", false)] {
                if mode != "distinct" {
                    std::fs::remove_file(&other).unwrap();
                    if alias {
                        std::fs::hard_link(&selected, &other).unwrap();
                    } else {
                        std::fs::write(&other, b"c").unwrap();
                    }
                }
                for variant in ["normal", "quiet", "case", "order"] {
                    let mut peer = InstalledApp {
                        name: "Hidden".into(),
                        registry_key: "HKCU\\Hidden".into(),
                        uninstall_string: command(&other, "Alpha"),
                        ..sample_app()
                    };
                    match variant {
                        "quiet" => {
                            peer.quiet_uninstall_string = format!("{} /S", peer.uninstall_string);
                            peer.uninstall_string = command(&other, "Other");
                        }
                        "case" => peer.uninstall_string = command(&other, "alpha"),
                        "order" => peer.uninstall_string.push_str(" --more"),
                        _ => {}
                    }
                    let mut rules = crate::ignore::IgnoreList::default();
                    rules.names.push(peer.name.clone());
                    for reverse in [false, true] {
                        let mut rows = vec![app.clone(), peer.clone()];
                        if reverse {
                            rows.reverse();
                        }
                        let _fixture = inventory_test_support::use_source(move || {
                            (rows.clone(), ScanCompleteness::complete())
                        });
                        let (states, stamps) = preflight_states(&queue, &rules).unwrap();
                        let allowed = !alias || matches!(variant, "case" | "order");
                        assert_eq!(
                            states,
                            if allowed { ["ready"] } else { ["changed"] },
                            "{mode} {variant}"
                        );
                        assert_eq!(stamps[0].is_some(), allowed);
                    }
                }
            }
        });
    }

    #[test]
    fn paired_preflight_counts_all_images_once() {
        crate::test_support::isolated(|| {
            for n in [4usize, 8] {
                let work = crate::test_support::TempDir::new("paired-registrations");
                let apps = (0..n)
                    .map(|i| {
                        let folder = work.subdir(&format!("sample-{i}"));
                        let uninstall = folder.join("remove.exe");
                        let silent = folder.join("helper.exe");
                        for p in [&uninstall, &silent] {
                            std::fs::write(p, b"inert").unwrap();
                        }
                        InstalledApp {
                            registry_key: format!("HKCU\\Fixture{i}"),
                            name: format!("Owner {i}"),
                            install_location: folder.display().to_string(),
                            uninstall_string: format!("\"{}\"", uninstall.display()),
                            quiet_uninstall_string: format!("\"{}\" /S", silent.display()),
                            ..sample_app()
                        }
                    })
                    .collect::<Vec<_>>();
                let targets = apps
                    .iter()
                    .map(|app| Target {
                        app: app.clone(),
                        receipt: None,
                    })
                    .collect::<Vec<_>>();

                for reverse in [false, true] {
                    let mut rows = apps.clone();
                    if reverse {
                        rows.reverse();
                    }
                    let _guard = inventory_test_support::use_source(move || {
                        (rows.clone(), ScanCompleteness::complete())
                    });
                    use crate::msi_target::lookup_probe::{PEER_IDENTITIES, VENDOR_PARSED};
                    VENDOR_PARSED.set(0);
                    PEER_IDENTITIES.set(0);
                    let (states, stamps) = preflight_states(&targets, &Default::default()).unwrap();
                    assert!(stamps.iter().all(Option::is_some));
                    assert_eq!(states, vec!["ready"; n]);
                    assert_eq!((VENDOR_PARSED.get(), PEER_IDENTITIES.get()), (2 * n, 2 * n));
                }
                let mut peer = apps[1].clone();
                let alias = work.join("other.exe");
                std::fs::hard_link(
                    std::path::Path::new(&apps[0].install_location).join("helper.exe"),
                    &alias,
                )
                .unwrap();
                peer.quiet_uninstall_string = format!("\"{}\" --different", alias.display());
                let mut rows = apps.clone();
                rows[1] = peer;
                let _guard = inventory_test_support::use_source(move || {
                    (rows.clone(), ScanCompleteness::complete())
                });
                let (states, _) = preflight_states(&targets[..1], &Default::default()).unwrap();
                assert_ne!(states[0], "ready");
                std::fs::remove_file(&alias).unwrap();
                std::fs::write(&alias, b"replacement").unwrap();
                let (states, _) = preflight_states(&targets[..1], &Default::default()).unwrap();
                assert_eq!(states[0], "ready");
            }
        });
    }

    fn msi_fixture(size: usize, count: usize) -> (Vec<InstalledApp>, Vec<Target>) {
        let rows = (0..size)
            .map(|i| {
                let code = format!("{{593674B6-8B0D-4E23-8413-{i:012}}}");
                InstalledApp {
                    name: format!("Example {i}"),
                    source: "HKLM64".into(),
                    registry_key: format!(r"HKLM64\Uninstall\{code}"),
                    uninstall_string: format!("msiexec /X{code}"),
                    quiet_uninstall_string: String::new(),
                    ..sample_app()
                }
            })
            .collect::<Vec<_>>();
        let targets = rows
            .iter()
            .take(count)
            .map(|row| Target {
                app: row.clone(),
                receipt: None,
            })
            .collect();
        (rows, targets)
    }

    #[test]
    fn msi_preflight_limits_shared_inventory_work_per_observation() {
        crate::test_support::isolated(|| {
            use crate::msi_target::lookup_probe;
            for (size, count) in [(32, 8), (2000, 200)] {
                let (rows, targets) = msi_fixture(size, count);
                let _fixture = inventory_test_support::use_source(move || {
                    (rows.clone(), ScanCompleteness::complete())
                });
                for _ in 0..2 {
                    lookup_probe::CALLS.set(Some(0));
                    lookup_probe::PARSED.set(0);
                    let (states, stamps) = preflight_states(&targets, &Default::default()).unwrap();
                    let parsed = lookup_probe::PARSED.get();
                    let calls = lookup_probe::CALLS.take();
                    assert_eq!(states, vec!["ready"; count]);
                    assert!(stamps.iter().all(Option::is_some));
                    assert_eq!(calls, Some(count));
                    assert_eq!(parsed, size);
                }
            }
        });
    }

    #[test]
    fn msi_preflight_cannot_reuse_earlier_owners_or_omit_hidden_competitors() {
        crate::test_support::isolated(|| {
            use crate::msi_target::lookup_probe;
            for mode in [
                "alone",
                "silent",
                "duplicate",
                "incomplete",
                "reinstalled",
                "alone",
            ] {
                let (mut rows, targets) = msi_fixture(2, 1);
                let selected = rows[0].clone();
                match mode {
                    "silent" => {
                        rows[1].quiet_uninstall_string = selected.uninstall_string.clone();
                    }
                    "duplicate" => rows.push(selected),
                    "reinstalled" => rows[0].version.push_str(".1"),
                    _ => {}
                }
                let mut rules = crate::ignore::IgnoreList::default();
                rules.names.push(rows[1].name.clone());
                let _fixture = inventory_test_support::use_source(move || {
                    let mut state = ScanCompleteness::complete();
                    if mode == "incomplete" {
                        state.failed_roots.push("hidden".into());
                    }
                    (rows.clone(), state)
                });
                lookup_probe::CALLS.set(Some(0));
                let result = preflight_states(&targets, &rules);
                let calls = lookup_probe::CALLS.take();
                if mode == "incomplete" {
                    assert_eq!(result.unwrap_err(), "batch:partial");
                } else {
                    let (states, stamps) = result.unwrap();
                    assert_eq!(
                        states,
                        if mode == "alone" {
                            ["ready"]
                        } else {
                            ["changed"]
                        },
                        "{mode}"
                    );
                    assert_eq!(stamps[0].is_some(), mode == "alone");
                }
                assert_eq!(calls, Some(usize::from(mode == "alone")));
            }
        });
    }

    #[test]
    fn preflight_requires_the_same_owner_for_single_and_paired_commands() {
        let temp = crate::test_support::TempDir::new("vendor-selection");
        let common = temp.join("ProductSetup.exe");
        std::fs::write(&common, b"inert test data").unwrap();
        let image = format!("\"{}\"", common.display());
        let first = format!("{image} --product=A");
        let second = format!("{image} --product=B");
        let mut a = InstalledApp {
            name: "Product A".into(),
            registry_key: "HKCU\\ProductA".into(),
            source: "HKCU".into(),
            publisher: "A".into(),
            version: "1".into(),
            install_date: String::new(),
            display_icon: String::new(),
            install_location: temp.subdir("product-a").display().to_string(),
            estimated_size_kb: 0,
            uninstall_string: first.clone(),
            quiet_uninstall_string: format!("{first} /S"),
        };
        let mut b = a.clone();
        b.name = "Product B".into();
        b.registry_key = "HKCU\\ProductB".into();
        b.publisher = "B".into();
        b.install_location = temp.subdir("product-b").display().to_string();
        b.uninstall_string = second.clone();
        b.quiet_uninstall_string = format!("{second} /S");
        for (label, normal, quiet) in [
            ("distinct", first.clone(), format!("{first} /S")),
            ("mixed", first.clone(), format!("{second} /S")),
            ("same-pair", second.clone(), format!("{second} /S")),
            ("same-normal-only", second.clone(), String::new()),
            ("same-quiet-only", String::new(), format!("{second} /S")),
            ("distinct-normal-only", first.clone(), String::new()),
            (
                "distinct-quiet-only",
                String::new(),
                format!("{first} /quiet"),
            ),
        ] {
            a.uninstall_string = normal;
            a.quiet_uninstall_string = quiet;
            let rows = vec![a.clone(), b.clone()];
            let _source = crate::apps::inventory_test_support::use_source(move || {
                (
                    rows.clone(),
                    crate::scan_contract::ScanCompleteness::complete(),
                )
            });
            let targets = [
                Target {
                    app: a.clone(),
                    receipt: None,
                },
                Target {
                    app: b.clone(),
                    receipt: None,
                },
            ];
            let (states, _) =
                preflight_states(&targets, &crate::ignore::IgnoreList::default()).unwrap();
            let admission = crate::msi_target::verify(&a, None).is_ok();
            let distinct = label.starts_with("distinct");
            assert_eq!(admission, distinct, "{label}");
            assert_eq!(
                states[0],
                if distinct { "ready" } else { "changed" },
                "{label}"
            );
            if distinct {
                assert_eq!(states[1], "ready");
            }
            if label.starts_with("same-") {
                assert_eq!(states[1], "changed");
            }
        }
        assert_eq!(std::fs::read(common).unwrap(), b"inert test data");
    }

    #[test]
    fn single_attempts_are_bound_to_the_request_and_registration() {
        use super::super::cleanup_request::{begin, CleanupRequest};
        let app = sample_app();
        let id = begin().unwrap();
        let outcome = |message: &str| OfficialUninstallResult {
            ok: message == "done",
            message: message.into(),
            had_command: true,
            uninstall_review: None,
            reboot_initiated: false,
            reboot_gate_persisted: true,
            review_record_failed: false,
        };
        CleanupRequest::claim(id)
            .unwrap()
            .run(|| {
                single(id, &app, || {
                    assert_eq!(CURRENT.get(), Some(id));
                    Ok(outcome("vendor:timeout"))
                })
            })
            .unwrap();
        assert!(CURRENT.get().is_none());
        let mut other = app.clone();
        other.version.push('2');
        assert!(inspect_cleanup_request(id, other).is_err());
        assert!(inspect_cleanup_request(id, app.clone())
            .unwrap()
            .late
            .is_none());
        record_observation(Some(id), &app, outcome("done"));
        let next = begin().unwrap();
        CleanupRequest::claim(next)
            .unwrap()
            .run(|| single(next, &app, || Ok(outcome("failed"))))
            .unwrap();
        assert_eq!(
            inspect_cleanup_request(next, app.clone())
                .unwrap()
                .late
                .unwrap()
                .message,
            "failed"
        );
        assert!(inspect_cleanup_request(id, app).unwrap().late.unwrap().ok);
    }

    #[test]
    fn preflight_binds_the_exact_generation_until_launch() {
        for source in ["HKCU", "HKLM32", "HKLM64"] {
            let mut app = sample_app();
            // Run concurrently with the pending-uninstall receipt tests.
            app.registry_key.push_str("Generation");
            app.source = source.into();
            let installed = app.clone();
            let _fixture = inventory_test_support::use_source(move || {
                (vec![installed.clone()], ScanCompleteness::complete())
            });
            let targets = [Target {
                app: app.clone(),
                receipt: None,
            }];
            inventory_test_support::REGISTRATION_TIME.with(|time| {
                let old = time.replace(133900000000000001);
                let (states, first) = preflight_states(&targets, &Default::default()).unwrap();
                assert_eq!(states, ["ready"]);
                let bound = first[0].as_deref();
                assert!(bound.is_some());
                assert!(verify_stamp(&app, Some("133900000000000001")).is_err());
                let mut other = app.clone();
                other.version.push('2');
                assert!(verify_stamp(&other, bound).is_err());
                assert_eq!(
                    preflight_states(&targets, &Default::default()).unwrap().1,
                    first
                );
                assert!(verify_stamp(&app, bound).is_ok());
                time.set(time.get() + 1);
                assert!(verify_stamp(&app, bound).is_err());
                let (_, latest) = preflight_states(&targets, &Default::default()).unwrap();
                assert_ne!(latest, first);
                assert!(verify_stamp(&app, bound).is_err());
                assert!(verify_stamp(&app, latest[0].as_deref()).is_ok());
                time.set(old);
            });
        }
    }

    #[cfg(windows)]
    #[test]
    fn review_reinstallations_use_live_location_evidence_before_preflight() {
        let _lock = crate::test_support::EnvLock::new();
        let dir = crate::test_support::TempDir::new("reinstalled-location");
        let fixture = dir.subdir("Installed Product");
        let _env =
            crate::test_support::EnvVar::set("REMOVA_REINSTALL_TEST", dir.path().as_os_str());
        let full = fixture.display().to_string();
        let short = crate::fsutil::short_path_form(&fixture).unwrap_or_else(|| full.clone());
        let variable = r"%REMOVA_REINSTALL_TEST%\Installed Product".to_owned();
        let neighbor = format!("{variable} Plus");
        let child = format!(r"{variable}\Data");
        let dot = format!(r"{}\.\Installed Product", dir.path().display());
        let quoted = format!("\"{variable}\"");
        let native = format!(r"\\?\{full}");
        let unresolved = dir.join("MISSING~").display().to_string();
        eprintln!("review has distinct short name: {}", full != short);
        let result = [
            (&full, &variable),
            (&variable, &full),
            (&full, &child),
            (&child, &full),
            (&full, &short),
            (&short, &full),
            (&short, &variable),
            (&full, &dot),
            (&native, &full),
            (&quoted, &full),
        ]
        .map(|(before, after)| {
            let mut app = sample_app();
            app.install_location = before.clone();
            let mut replacement = app.clone();
            replacement.registry_key.push_str("-replacement");
            replacement.version = "2".into();
            replacement.uninstall_string = "different.exe --new-product".into();
            replacement.install_location = after.clone();
            let ticket = super::super::uninstall_review::issue(
                ScannedApp {
                    app: app.clone(),
                    registration_aliases: vec![],
                },
                vec![],
            )
            .unwrap();
            let targets = [Target {
                app: app.clone(),
                receipt: Some(ticket),
            }];
            let state = |location: &str| {
                let mut live = replacement.clone();
                live.install_location = location.to_owned();
                let _source = inventory_test_support::use_source(move || {
                    (vec![live.clone()], ScanCompleteness::complete())
                });
                preflight_states(&targets, &Default::default())
                    .unwrap()
                    .0
                    .remove(0)
            };
            assert_eq!(state(&neighbor), "ready");
            let denied = state(after);
            (denied, state(&neighbor))
        });
        eprintln!("reinstall and subsequent unrelated row: {result:?}");
        assert_eq!(result, [("expired", "expired"); 10]);

        let mut app = sample_app();
        app.install_location = full;
        let ticket = super::super::uninstall_review::issue(
            ScannedApp {
                app: app.clone(),
                registration_aliases: vec![],
            },
            vec![],
        )
        .unwrap();
        let mut undecided = app.clone();
        undecided.install_location = unresolved;
        undecided.uninstall_string = "unknown.exe".into();
        undecided.registry_key.push_str("-uncertain");
        let check = super::super::uninstall_review::verify_with_inventory;
        assert_eq!(
            check(&app, ticket, Some(std::slice::from_ref(&undecided))).unwrap_err(),
            "uninstall review could not verify installation"
        );
        assert!(check(&app, ticket, Some(&[])).is_ok());
        let input = [Target {
            app: app.clone(),
            receipt: Some(ticket),
        }];
        let retry = |rows: Vec<InstalledApp>| {
            let _source = inventory_test_support::use_source(move || {
                (rows.clone(), ScanCompleteness::complete())
            });
            preflight_states(&input, &Default::default())
                .unwrap()
                .0
                .remove(0)
        };
        let first = retry(vec![undecided]);
        let recovered = retry(vec![]);
        super::super::uninstall_review::fail_next_verification();
        let delayed = retry(vec![]);
        let recovered_again = retry(vec![]);
        super::super::uninstall_review::retire(&app);
        let retired = retry(vec![]);
        assert_eq!(
            [first, recovered, delayed, recovered_again, retired],
            ["unverified", "ready", "unverified", "ready", "expired"]
        );
    }

    #[test]
    fn residual_receipts_share_only_the_current_preflight() {
        // Receipts are process-wide and keyed by registration, not location.
        // A concurrent reinstall fixture must never replace this ticket.
        let mut app = sample_app();
        app.registry_key.push_str("-preflight-batch");
        let ticket = super::super::uninstall_review::issue(
            ScannedApp {
                app: app.clone(),
                registration_aliases: vec![],
            },
            vec![],
        )
        .unwrap();
        let reads = Arc::new(AtomicUsize::new(0));
        let seen = reads.clone();
        let installed = app.clone();
        let _fixture = inventory_test_support::use_source(move || {
            let n = seen.fetch_add(1, Ordering::SeqCst);
            (
                if n == 4 {
                    vec![installed.clone()]
                } else {
                    vec![]
                },
                ScanCompleteness::complete(),
            )
        });
        let rules = Default::default();
        for (i, n) in [1, 5, 12, 64, 1].into_iter().enumerate() {
            let targets: Vec<_> = (0..n)
                .map(|_| Target {
                    app: app.clone(),
                    receipt: Some(ticket),
                })
                .collect();
            assert_eq!(
                preflight_states(&targets, &rules).unwrap().0,
                vec![if i == 4 { "expired" } else { "ready" }; n]
            );
            assert_eq!(reads.load(Ordering::SeqCst), i + 1);
        }
    }
}
