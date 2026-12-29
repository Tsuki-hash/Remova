use super::tree::{Budget, Reason, Tree};
use super::{same_registration, Owners};
use crate::{
    apps::{self, InstalledApp},
    ignore, inventory, scanner,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};

pub(crate) const REVIEW: &str = "personal:review";
pub(crate) const STALE: &str = "personal:changed";
pub(crate) const IDENTITY: &str = "personal:identity";

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
struct OtherInstall {
    name: String,
    version: String,
    source: String,
    location: String,
    registration: String,
}

#[derive(PartialEq, Eq)]
struct State {
    target: String,
    registration: u64,
    rules: String,
    roots: BTreeMap<String, String>,
    reasons: BTreeSet<Reason>,
    siblings: BTreeSet<OtherInstall>,
}
struct Permit {
    id: String,
    since: Instant,
    state: State,
}
static PENDING: Mutex<Option<Permit>> = Mutex::new(None);

#[derive(serde::Serialize)]
pub(crate) struct Review {
    id: String,
    stamp: String,
    exportable: bool,
    reasons: BTreeSet<Reason>,
    locations: Vec<String>,
    siblings: BTreeSet<OtherInstall>,
}

fn identity(app: &InstalledApp) -> Result<String, String> {
    // Do not persist commands. This value is never returned over IPC.
    let data = serde_json::to_vec(&(
        &app.source,
        &app.registry_key,
        &app.name,
        &app.version,
        &app.publisher,
        &app.install_location,
        &app.uninstall_string,
        &app.quiet_uninstall_string,
    ))
    .map_err(|_| IDENTITY)?;
    let stamp = crate::path_seal::map_digest(&data);
    if stamp.is_empty() {
        return Err(IDENTITY.into());
    }
    Ok(stamp)
}

// A vendor check must never run the broad leftover scanner. Its fuzzy
// suggestions, sizes and shortcut/registry scans are outside this consent.
fn configuration_roots(
    app: &InstalledApp,
    roots: &mut BTreeSet<String>,
    reasons: &mut BTreeSet<Reason>,
) {
    use windows::Win32::UI::Shell::{
        FOLDERID_LocalAppData, FOLDERID_Profile, FOLDERID_ProgramData, FOLDERID_RoamingAppData,
    };
    let slugs = scanner::slugify(&app.name);
    let started = Instant::now();
    let stopped = || {
        started.elapsed() >= Duration::from_secs(1)
            || crate::scan_task::cancelled()
            || crate::executor::scoped_cleanup_cancelled() == Some(true)
    };
    for (folder, dot) in [
        (&FOLDERID_LocalAppData, false),
        (&FOLDERID_RoamingAppData, false),
        (&FOLDERID_ProgramData, false),
        (&FOLDERID_Profile, true),
    ] {
        let Some(base) = crate::sysops::known_folder(folder) else {
            reasons.insert(Reason::Unverified);
            continue;
        };
        let Ok(chain) = crate::fsutil::pin_local_scan_path(&base) else {
            reasons.insert(Reason::Unverified);
            continue;
        };
        let Some((entries, capped)) = chain
            .last()
            .and_then(|dir| crate::fsutil::read_pinned_directory_entries(dir, 4096, stopped).ok())
        else {
            reasons.insert(Reason::Unverified);
            continue;
        };
        if capped || stopped() {
            reasons.insert(Reason::Unverified);
        }
        for (name, attrs) in entries {
            if attrs & 0x10 == 0 {
                continue;
            }
            let Some(label) = name.to_str() else {
                reasons.insert(Reason::Unverified);
                continue;
            };
            if dot && !label.starts_with('.') {
                continue;
            }
            if scanner::matches_product_dir(label.trim_start_matches('.'), &slugs, &[])
                != Some("confirmed")
                && !scanner::fs_scans::webview_mask_matches(label, &slugs)
            {
                continue;
            }
            if attrs & 0x400 != 0 {
                reasons.insert(Reason::External);
                reasons.insert(Reason::Unverified);
            } else {
                roots.insert(base.join(name).to_string_lossy().into_owned());
            }
        }
    }
}

fn inspect(app: &InstalledApp) -> Result<(State, Vec<String>), String> {
    let (rules, marker) = inventory::visibility()?;
    ignore::require_visible_app(&rules, app)?;
    let registration = apps::registration_stamp(app).ok_or(IDENTITY)?;
    let (raw, c) = apps::scan_install_registrations();
    let same = raw
        .iter()
        .filter(|other| {
            other.registry_key.eq_ignore_ascii_case(&app.registry_key) && other.source == app.source
        })
        .collect::<Vec<_>>();
    if same.len() != 1 || !same_registration(same[0], app) {
        return Err(IDENTITY.into());
    }
    if c.status != crate::scan_contract::ScanStatus::Complete
        && !(app.source != "Store" && c.failed_roots == [apps::STORE_INVENTORY_ROOT])
    {
        return Err(IDENTITY.into());
    }
    crate::msi_target::verify(app, Some(&raw)).map_err(|_| IDENTITY)?;
    let mut state = State {
        target: identity(app)?,
        registration,
        rules: marker,
        roots: Default::default(),
        reasons: Default::default(),
        siblings: Default::default(),
    };
    let complete =
        c.status == crate::scan_contract::ScanStatus::Complete && c.failed_roots.is_empty();
    let owners = Owners::from_rows(&raw, Some(app), complete);
    if !complete {
        state.reasons.insert(Reason::Unverified);
    }
    for other in &raw {
        if same_registration(other, app) || inventory::duplicate_views(other, app) {
            continue;
        }
        let visible = !ignore::is_app_ignored(
            &rules,
            &other.name,
            &other.publisher,
            &other.install_location,
        );
        if other.name.eq_ignore_ascii_case(&app.name) && visible {
            state.siblings.insert(OtherInstall {
                name: other.name.clone(),
                version: other.version.clone(),
                source: other.source.clone(),
                location: other.install_location.clone(),
                registration: other
                    .registry_key
                    .rsplit('\\')
                    .next()
                    .unwrap_or_default()
                    .to_owned(),
            });
        }
    }
    if crate::scan_task::cancelled() {
        return Err(STALE.into());
    }
    let mut roots = BTreeSet::new();
    if !app.install_location.trim().is_empty() {
        roots.insert(app.install_location.clone());
    } else {
        state.reasons.insert(Reason::Unverified);
    }
    configuration_roots(app, &mut roots, &mut state.reasons);
    scanner::reg_scans::invalidate_service_snapshot();
    let services = scanner::reg_scans::service_snapshot();
    let mut locations = vec![];
    let mut budget = Budget::new();
    for root in roots {
        if crate::scan_task::cancelled()
            || crate::executor::scoped_cleanup_cancelled() == Some(true)
        {
            return Err(STALE.into());
        }
        let path = Path::new(&root);
        if ignore::should_skip_leftover_path(&rules, &root)
            || !crate::safety::is_safe_fs_for_delete(path)
        {
            state.reasons.insert(Reason::Unverified);
            continue;
        }
        if let Err(reason) = owners.verify(&root) {
            state.reasons.insert(if reason == super::tree::SHARED {
                Reason::Shared
            } else {
                Reason::Unverified
            });
            // A shared location is retained. Still check its metadata for
            // personal data that a separate vendor uninstaller could remove.
        }
        if scanner::reg_scans::service_uses_directory(path, &services)
            || crate::shared::is_hard_shared_item(&app.name, &root, "")
        {
            state.reasons.insert(Reason::Shared);
        }
        let tree = Tree::inspect(path, &mut budget);
        state.reasons.extend(tree.reasons.iter().copied());
        if tree.members.contains_key(path) && crate::fsutil::local_directory_id(path).is_ok() {
            locations.push(root.clone());
        }
        let stamp = tree.stamp();
        if stamp.is_empty() {
            return Err(STALE.into());
        }
        state.roots.insert(inventory::normalized(&root), stamp);
    }
    if inventory::visibility()?.1 != state.rules
        || apps::registration_stamp(app) != Some(registration)
    {
        return Err(STALE.into());
    }
    Ok((state, locations))
}

// Carry a registration handle across pauses. The handle permits a fresh
// inspection only. A launch still requires a one-use permit and a final
// generation check at process creation.
fn inspect_bound(
    app: &InstalledApp,
    original: Option<&str>,
) -> Result<(State, Vec<String>, String), String> {
    use crate::executor::dispatch;
    let stamp = match original {
        Some(bound) => {
            dispatch::verify_stamp(app, Some(bound))?;
            bound.to_owned()
        }
        None => dispatch::bind_registration(app).ok_or(IDENTITY)?,
    };
    let (state, locations) = inspect(app)?;
    dispatch::verify_stamp(app, Some(&stamp))?;
    Ok((state, locations, stamp))
}

#[tauri::command]
pub(crate) async fn review_before_uninstall(
    app: InstalledApp,
    scan_id: u32,
    original_stamp: Option<String>,
) -> Result<Review, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::scan_task::run_scoped(scan_id, "uninstall-review", || {
            let revision = crate::config_export::revision()?;
            let current = apps::trusted_app(&app)
                .filter(|live| same_registration(&app, live))
                .ok_or(IDENTITY)?;
            let (state, locations, stamp) = inspect_bound(&current, original_stamp.as_deref())?;
            let id = inventory::token()?;
            let result = Review {
                stamp,
                exportable: crate::config_export::supports(&current),
                id: id.clone(),
                locations,
                reasons: state.reasons.clone(),
                siblings: state.siblings.clone(),
            };
            let mut pending = PENDING.lock().map_err(|_| STALE)?;
            if crate::config_export::revision()? != revision {
                return Err(STALE.into());
            }
            crate::scan_task::publish(|| {
                *pending = Some(Permit {
                    id,
                    since: Instant::now(),
                    state,
                })
            });
            Ok(result)
        })
    })
    .await
    .map_err(|_| STALE)??
}

pub(crate) fn retire_review() -> Result<(), String> {
    *PENDING.lock().map_err(|_| STALE)? = None;
    Ok(())
}

pub(crate) fn validate(app: &InstalledApp, id: Option<&str>, consume: bool) -> Result<u64, String> {
    if crate::config_export::paused() {
        return Err(STALE.into());
    }
    if crate::executor::reboot::any_pending() {
        return Err("reboot:pending".into());
    }
    if let Some(id) = id {
        let matches = |p: &Permit| p.id == id && p.since.elapsed() < Duration::from_secs(300);
        if !PENDING
            .lock()
            .map_err(|_| STALE)?
            .as_ref()
            .is_some_and(matches)
        {
            return Err(STALE.into());
        }
        let (now, _) = inspect(app)?;
        let mut slot = PENDING.lock().map_err(|_| STALE)?;
        let Some(permit) = slot.as_ref().filter(|p| matches(p)) else {
            return Err(STALE.into());
        };
        if now != permit.state {
            *slot = None;
            return Err(STALE.into());
        }
        if consume {
            *slot = None;
        }
        Ok(now.registration)
    } else {
        // A batch never borrows a single-item risk confirmation.
        let (now, _) = inspect(app)?;
        if !now.reasons.is_empty() {
            return Err(REVIEW.into());
        }
        Ok(now.registration)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_inspects_data_even_without_residue_and_permits_expire_on_change() {
        let tmp = crate::test_support::TempDir::new("personal-review");
        for source in ["HKLM64", "HKLM32", "HKCU"] {
            ignore::with_test_ignore_path(tmp.join("ignore.json"), || {
                let root = tmp.subdir(&format!("RemovaDataFixture837-{source}"));
                std::fs::write(root.join("id_rsa"), b"synthetic").unwrap();
                let app = InstalledApp {
                    name: "RemovaDataFixture837".into(),
                    version: "2".into(),
                    source: source.into(),
                    registry_key: format!(r"{source}\Fixture\RemovaDataFixture837"),
                    publisher: "Fixture".into(),
                    install_location: root.to_string_lossy().into_owned(),
                    uninstall_string: "unused.exe".into(),
                    quiet_uninstall_string: String::new(),
                    install_date: String::new(),
                    display_icon: String::new(),
                    estimated_size_kb: 0,
                };
                let mut sibling = app.clone();
                sibling.registry_key.push('2');
                sibling.version = "1".into();
                sibling.install_location = tmp.join("OtherRoot").to_string_lossy().into_owned();
                // Even confirmed personal data cannot make an ambiguous
                // vendor command safe to hand off.
                {
                    let rows = vec![app.clone(), sibling.clone()];
                    let _source = apps::inventory_test_support::use_source(move || {
                        (
                            rows.clone(),
                            crate::scan_contract::ScanCompleteness::complete(),
                        )
                    });
                    assert_eq!(validate(&app, None, true).unwrap_err(), IDENTITY);
                    assert_eq!(validate(&sibling, None, true).unwrap_err(), IDENTITY);
                }
                // Keep the same display name and shared installer but give
                // the other installation its own product selector.
                sibling.uninstall_string.push_str(" --product=other");
                let row = app.clone();
                let _source = apps::inventory_test_support::use_source(move || {
                    (
                        vec![row.clone(), sibling.clone()],
                        crate::scan_contract::ScanCompleteness::complete(),
                    )
                });
                assert_eq!(validate(&app, None, true).unwrap_err(), REVIEW);
                // A direct review and a row handed off from a batch must
                // retain the original installation across an export pause.
                let issue_for = |original: Option<&str>| {
                    inspect_bound(&app, original).map(|(state, _, _)| state.registration)
                };
                let (initial, _, saved) = inspect_bound(&app, None).unwrap();
                let before = initial.registration;
                assert_eq!(issue_for(Some("")).unwrap_err(), IDENTITY);
                assert_eq!(issue_for(Some(&before.to_string())).unwrap_err(), IDENTITY);
                assert_eq!(issue_for(Some(&saved)).unwrap(), before);
                apps::inventory_test_support::REGISTRATION_TIME.with(|v| v.set(v.get() + 1));
                assert_eq!(issue_for(Some(&saved)).unwrap_err(), IDENTITY);
                assert_ne!(issue_for(None).unwrap(), before);
                assert_eq!(issue_for(Some(&saved)).unwrap_err(), IDENTITY);

                let issue = || {
                    let (state, paths) = inspect(&app).unwrap();
                    assert_eq!(paths, std::slice::from_ref(&app.install_location));
                    assert!(state.reasons.contains(&Reason::Keys));
                    assert_eq!(state.siblings.len(), 1);
                    let id = inventory::token().unwrap();
                    *PENDING.lock().unwrap() = Some(Permit {
                        id: id.clone(),
                        since: Instant::now(),
                        state,
                    });
                    id
                };
                for consume in [false, true] {
                    let id = issue();
                    apps::inventory_test_support::REGISTRATION_TIME.with(|v| v.set(v.get() + 1));
                    assert_eq!(validate(&app, Some(&id), consume).unwrap_err(), STALE);
                    assert_eq!(validate(&app, Some(&id), true).unwrap_err(), STALE);
                }
                let id = issue();
                validate(&app, Some(&id), false).unwrap();
                std::fs::write(root.join("new.dat"), b"synthetic").unwrap();
                assert_eq!(validate(&app, Some(&id), true).unwrap_err(), STALE);
                let id = issue();
                validate(&app, Some(&id), true).unwrap();
                assert_eq!(validate(&app, Some(&id), true).unwrap_err(), STALE);
                let mut changed = app;
                changed.version.push('3');
                assert_eq!(validate(&changed, None, true).unwrap_err(), IDENTITY);
            });
        }
    }
}
