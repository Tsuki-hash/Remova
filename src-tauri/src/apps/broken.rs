//! Broken registration removal is a separate, backup-only operation.
//! A read-only finding by itself never authorizes a registry change.
use super::*;

const STALE: &str = "broken install record no longer present";
const UNVERIFIED: &str = "broken:unverified";
const BACKUP: &str = "broken:backup_changed";

pub fn scan_broken_installs() -> crate::scan_contract::InventoryScan<BrokenInstall> {
    let (rows, completeness) = scan_install_registrations();
    broken_from_snapshot(
        &crate::msi_target::Snapshot::new(&rows),
        completeness,
        crate::ignore::load_checked().ok().as_ref(),
    )
}

pub(crate) fn broken_from_snapshot(
    snapshot: &crate::msi_target::Snapshot<'_>,
    completeness: ScanCompleteness,
    rules: Option<&crate::ignore::IgnoreList>,
) -> crate::scan_contract::InventoryScan<BrokenInstall> {
    use crate::scan_contract::InventoryScan;
    let Some(rules) = rules else {
        return InventoryScan {
            items: vec![],
            completeness: ScanCompleteness::failed("inventory:rules".into()),
        };
    };
    let observing = crate::executor::dispatch::waiting();
    // Keep hidden, unnamed and healthy rows for the ownership veto.
    let items = snapshot
        .rows
        .iter()
        .take_while(|_| !crate::scan_task::cancelled())
        .filter(|app| is_visible_registration(app, rules))
        .filter_map(broken_install_from)
        .map(|mut row| {
            row.observing = observing;
            if !observing
                && completeness.status == ScanStatus::Complete
                && completeness.failed_roots.is_empty()
            {
                // Retrying the vendor is independent of removing Installer keys.
                // Bind to the row being displayed even when removal is unavailable.
                row.retry_stamp = crate::executor::dispatch::bind_registration(&row.app);
                row.cleanup = preview_scope(&row, snapshot, &completeness, &products).ok();
            }
            row
        })
        .collect();
    if crate::scan_task::cancelled() {
        return InventoryScan {
            items: vec![],
            completeness: ScanCompleteness::failed("scan:cancelled".into()),
        };
    }
    InventoryScan {
        items,
        completeness,
    }
}

fn products(record: &BrokenInstall) -> Result<Vec<BrokenKey>, String> {
    if !crate::msi_target::record_context(&record.guid, &record.app) {
        return Err(UNVERIFIED.into());
    }
    product_scopes(record, |path| {
        if !crate::regops::key_present(path).ok_or(UNVERIFIED)? {
            return Ok(None);
        }
        let stamp = crate::regops::registration_time(path).ok_or(UNVERIFIED)?;
        if !crate::regscan::read_string(path, "ProductName")
            .is_some_and(|name| name.trim().eq_ignore_ascii_case(record.app.name.trim()))
            || crate::regops::registration_time(path) != Some(stamp)
        {
            return Err(UNVERIFIED.into());
        }
        Ok(Some(stamp))
    })
}

pub(super) fn product_scopes(
    record: &BrokenInstall,
    mut lookup: impl FnMut(&str) -> Result<Option<u64>, String>,
) -> Result<Vec<BrokenKey>, String> {
    let packed = packed_product_code(&record.guid).ok_or(UNVERIFIED)?;
    // Installer\Products inherits the shared Classes view on supported
    // Windows versions. This does not apply to the Uninstall registration.
    let path = format!(r"HKLM64\SOFTWARE\Classes\Installer\Products\{packed}");
    Ok(lookup(&path)?
        .map(|stamp| BrokenKey {
            path,
            stamp: stamp.to_string(),
        })
        .into_iter()
        .collect())
}

pub(super) fn scope(
    record: &BrokenInstall,
    rows: &[InstalledApp],
    coverage: &ScanCompleteness,
    lookup: &impl Fn(&BrokenInstall) -> Result<Vec<BrokenKey>, String>,
) -> Result<Vec<BrokenKey>, String> {
    let app = &record.app;
    if coverage.status != ScanStatus::Complete || !coverage.failed_roots.is_empty() {
        return Err(UNVERIFIED.into());
    }
    let mut matched = false;
    for row in rows {
        if crate::scan_task::cancelled() {
            return Err(UNVERIFIED.into());
        }
        if crate::protection::same_registration(app, row) {
            if matched {
                return Err(UNVERIFIED.into());
            }
            matched = true;
        } else if row.registry_key.eq_ignore_ascii_case(&app.registry_key)
            || crate::msi_target::claims_product(row, &record.guid)
        {
            return Err(UNVERIFIED.into());
        }
    }
    if !matched || crate::scan_task::cancelled() {
        return Err(UNVERIFIED.into());
    }
    scoped_keys(record, lookup)
}

pub(crate) fn preview_scope(
    record: &BrokenInstall,
    snapshot: &crate::msi_target::Snapshot<'_>,
    coverage: &ScanCompleteness,
    lookup: &impl Fn(&BrokenInstall) -> Result<Vec<BrokenKey>, String>,
) -> Result<Vec<BrokenKey>, String> {
    if coverage.status != ScanStatus::Complete
        || !coverage.failed_roots.is_empty()
        || !snapshot.permits_removal(&record.app, &record.guid)
    {
        return Err(UNVERIFIED.into());
    }
    scoped_keys(record, lookup)
}

fn scoped_keys(
    record: &BrokenInstall,
    lookup: &impl Fn(&BrokenInstall) -> Result<Vec<BrokenKey>, String>,
) -> Result<Vec<BrokenKey>, String> {
    let app = &record.app;
    let mut keys = lookup(record)?;
    if crate::scan_task::cancelled() {
        return Err(UNVERIFIED.into());
    }
    // A user-level entry can never authorize a machine Installer record.
    if !keys.is_empty() && !matches!(app.source.as_str(), "HKLM32" | "HKLM64") {
        return Err(UNVERIFIED.into());
    }
    // Keep the original registration until the last step. It is the
    // independent witness for each associated key.
    keys.push(BrokenKey {
        path: app.registry_key.clone(),
        stamp: registration_stamp(app).ok_or(STALE)?.to_string(),
    });
    for key in &keys {
        crate::safety::is_safe_to_delete_registry(&key.path)?;
    }
    Ok(keys)
}

fn recheck(
    reviewed: &BrokenInstall,
    remaining: &[BrokenKey],
    lookup: &impl Fn(&BrokenInstall) -> Result<Vec<BrokenKey>, String>,
) -> Result<BrokenInstall, String> {
    let (rows, coverage) = scan_install_registrations();
    let live = rows
        .iter()
        .find(|row| crate::protection::same_registration(row, &reviewed.app))
        .and_then(broken_install_from)
        .ok_or(STALE)?;
    if !broken_record_matches(
        &live,
        &reviewed.app.name,
        &reviewed.app.registry_key,
        &reviewed.guid,
    ) || scope(&live, &rows, &coverage, lookup)? != remaining
    {
        return Err(STALE.into());
    }
    Ok(live)
}

pub fn cleanup_broken_install(
    reviewed: &BrokenInstall,
    elevated: bool,
) -> Result<BrokenCleanupReport, String> {
    let _guard = crate::executor::CLEANUP_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    crate::executor::begin_cleanup_control();
    if crate::executor::reboot::any_pending() {
        return Err(crate::executor::reboot::PENDING_MESSAGE.into());
    }
    if crate::executor::dispatch::waiting() {
        return Err("vendor:wait".into());
    }
    cleanup_broken_with(reviewed, elevated, products, backup_keys)
}

type VerifiedBackup<V> = Result<(String, V), String>;

pub(super) fn cleanup_broken_with<V: Fn(&str) -> Result<bool, String>>(
    reviewed: &BrokenInstall,
    elevated: bool,
    lookup: impl Fn(&BrokenInstall) -> Result<Vec<BrokenKey>, String>,
    backup: impl FnOnce(&BrokenInstall, &[BrokenKey]) -> VerifiedBackup<V>,
) -> Result<BrokenCleanupReport, String> {
    if reviewed.observing {
        return Err("vendor:wait".into());
    }
    let keys = reviewed
        .cleanup
        .as_deref()
        .filter(|keys| !keys.is_empty())
        .ok_or(UNVERIFIED)?;
    let target = recheck(reviewed, keys, &lookup)?;
    if !elevated
        && keys
            .iter()
            .any(|k| k.path.to_ascii_uppercase().starts_with("HKLM"))
    {
        return Err("administrator privileges are required for machine-wide records".into());
    }
    let rules = crate::ignore::load_checked()?;
    if !is_visible_registration(&target.app, &rules) {
        return Err("app is ignored".into());
    }
    let policy = crate::ignore::WriteRules::new(rules);
    // The current process may have been relaunched with another user's
    // credentials. Do not let that switch the HKCU hive under review.
    let interactive = if target.app.source == "HKCU" {
        Some(crate::safe_copy::interactive_account().map_err(|_| UNVERIFIED)?)
    } else {
        None
    };
    let (backup_dir, verified) = backup(&target, keys)?;
    let mut report = BrokenCleanupReport {
        removed: vec![],
        failed: vec![],
        backup_dir,
    };
    for (index, item) in keys.iter().enumerate() {
        let remaining = &keys[index..];
        // Check every remaining key before the first mutation as well as
        // before subsequent ones. Never continue once the plan has diverged.
        let result = (|| -> Result<(), String> {
            recheck(reviewed, remaining, &lookup)?;
            for key in remaining {
                if !verified(&key.path)? {
                    return Err(BACKUP.into());
                }
            }
            let _rules = policy.hold()?;
            if crate::executor::reboot::any_pending() {
                return Err(crate::executor::reboot::PENDING_MESSAGE.into());
            }
            if interactive
                .as_ref()
                .is_some_and(|sid| crate::safe_copy::interactive_account().as_ref() != Ok(sid))
            {
                return Err(UNVERIFIED.into());
            }
            if !crate::regops::delete_key(&item.path)? {
                return Err(STALE.into());
            }
            Ok(())
        })();
        if let Err(reason) = result {
            report.failed.extend(
                remaining
                    .iter()
                    .map(|key| format!("{}: {reason}", key.path)),
            );
            break;
        }
        report.removed.push(item.path.clone());
    }
    Ok(report)
}

fn backup_keys(
    target: &BrokenInstall,
    keys: &[BrokenKey],
) -> VerifiedBackup<impl Fn(&str) -> Result<bool, String>> {
    use crate::regops::RegistrySource;
    // The registration itself is removed last. Until then an independent
    // change in any owner root invalidates the remaining plan.
    let watch = crate::regops::InstallationWatch::start().ok_or(UNVERIFIED)?;
    let mut sources = HashMap::new();
    for key in keys {
        let pin = RegistrySource::capture(&key.path)?.ok_or(STALE)?;
        if crate::regops::registration_time(&key.path)
            .map(|n| n.to_string())
            .as_ref()
            != Some(&key.stamp)
        {
            return Err(STALE.into());
        }
        sources.insert(key.path.clone(), pin);
    }
    if !watch.unchanged() {
        return Err(STALE.into());
    }
    let session = crate::backup::create_session(&target.app.name)
        .map_err(|e| format!("backup session failed: {e}"))?;
    let items: Vec<_> = keys.iter().map(|key| registry_item(&key.path)).collect();
    let (ok, fail, errors) = crate::backup::backup_items(&items, &session);
    if fail > 0 || ok as usize != items.len() {
        return Err(format!("backup failed; record kept: {}", errors.join("; ")));
    }
    let (seal, seal_pin) = crate::path_seal::hold_verified_seal(&session)?;
    let mut pins = vec![seal_pin];
    for (path, source) in &sources {
        let name = crate::backup::registry_restore_snapshot(path, false);
        let (bytes, pin) = crate::backup::read_backup_metadata(
            &session.join(&name),
            "seal:registry_snapshot_too_large",
            crate::executor::cleanup_cancelled,
        )?;
        let digest = crate::path_seal::map_digest(&bytes);
        if seal.reg_digests.get(&name) != Some(&digest) || !source.matches_backup(&digest) {
            return Err(BACKUP.into());
        }
        pins.push(pin);
    }
    Ok((session.to_string_lossy().into_owned(), move |path: &str| {
        let _keep_open = &pins;
        if !watch.unchanged() {
            return Err(STALE.into());
        }
        sources.get(path).ok_or(STALE)?.verify()
    }))
}
