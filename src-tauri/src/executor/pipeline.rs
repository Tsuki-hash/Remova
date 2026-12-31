//! Backup →official uninstall →per-item delete.

use crate::scanner::{CleanupItem, ItemKind};
use std::path::Path;

pub(crate) mod app_cache;
mod backup_receipt;
mod revalidate;
use backup_receipt::{BackupReceipt, FilesystemDeleteError};

use super::preview::run_cleanup_dry_for_app_snapshot;
#[cfg(test)]
use super::uninstall::run_official_uninstall_locked;
use super::UninstallStatus;
use super::{cleanup_source_from_opts, FullCleanupOptions, FullCleanupReport, ItemDetail};

/// Stage 1: restore point + Safety Vault backup.
enum BackupOutcome {
    Ready {
        backup_dir: String,
        receipt: Option<Box<BackupReceipt>>,
        restore_point_ok: bool,
        restore_point_msg: String,
    },
    Abort(Box<FullCleanupReport>),
}

/// Confirmed ceiling for backup and deletion. Later checks can only remove items.
struct CleanupPlan {
    /// Items that passed the gate and can be considered for backup and deletion.
    allowed: Vec<CleanupItem>,
    /// Items the gate refused, with the reason, reported as `skipped`.
    refused: Vec<ItemDetail>,
    trees: crate::protection::Trees,
    protected: Vec<CleanupItem>,
}

/// One constructor for aborted reports: every abort has zero counters and no
/// item details, so copying 20 fields per branch only invited semantic drift.
#[allow(clippy::too_many_arguments)]
fn aborted_report(
    app: &crate::apps::InstalledApp,
    backup_dir: String,
    backup_verified: bool,
    uninstall_ok: bool,
    uninstall_message: String,
    reboot_pending: bool,
    restore_point_ok: bool,
    restore_point_msg: String,
    errors: Vec<String>,
) -> FullCleanupReport {
    FullCleanupReport {
        report_id: None,
        uninstall_status: UninstallStatus::NotRun,
        backup_cancelled: false,
        app_name: app.name.clone(),
        app_key: crate::apps::app_key(app),
        dry_run: false,
        backup_dir,
        backup_verified,
        uninstall_ok,
        uninstall_message,
        deleted: 0,
        failed: 0,
        skipped: 0,
        delayed: 0,
        processed: None,
        size_incomplete: Default::default(),
        reclaimed_kb: 0,
        kept_kb: 0,
        delayed_kb: 0,
        aborted: true,
        reboot_pending,
        reboot_gate_persisted: true,
        review_record_failed: false,
        uninstall_review: None,
        restore_point_ok,
        restore_point_msg,
        history_save_failed: false,
        errors,
        item_details: vec![],
    }
}

fn plan_cleanup_items(
    app: &crate::apps::InstalledApp,
    items: &[CleanupItem],
    source: crate::policy::CleanupSource,
    ignore: &crate::ignore::IgnoreList,
    scan: Option<&crate::scan_allow::AppFileSnapshot>,
) -> CleanupPlan {
    let mut allowed = Vec::new();
    let mut refused = Vec::new();
    let mut checks = crate::protection::Checks::default();
    let mut retention_budget = crate::protection::tree::Budget::new();
    let mut protected = vec![];
    let ownership = (source == crate::policy::CleanupSource::Orphan)
        .then(crate::orphans::CleanupOwnership::read);
    for it in items {
        if super::scoped_cleanup_cancelled() == Some(true) {
            break;
        }
        let decision = crate::policy::gate_cleanup_item(Some(app), it, source, ignore);
        let refused_reason = if !decision.is_allow() {
            Some(decision.message())
        } else {
            ownership
                .as_ref()
                .and_then(|owners| owners.verify(Path::new(&it.path)).err())
                .or_else(|| checks.check(app, it, source, scan).err())
        };
        if let Some(message) = refused_reason {
            if crate::protection::is_fs(it) && message != "path missing" {
                let mut kept = it.clone();
                if let Some(s) = scan {
                    if kept.size_kb.is_some()
                        && !s.retained_stamp(it).is_some_and(|original| {
                            crate::protection::tree::Tree::retained_stamp(
                                Path::new(&it.path),
                                &mut retention_budget,
                            )
                            .as_deref()
                                == Some(original)
                        })
                    {
                        kept.size_kb = None;
                    }
                }
                protected.push(kept);
            }
            refused.push(ItemDetail {
                disposition: (message != "path missing").then_some(super::Disposition::Unverified),
                scope: crate::scanner::path_scope(it).map(str::to_owned),
                path: it.path.clone(),
                kind: format!("{:?}", it.kind).to_lowercase(),
                status: "skipped".into(),
                message: message.to_string(),
            });
        } else {
            allowed.push(it.clone());
        }
    }
    CleanupPlan {
        allowed,
        refused,
        trees: checks.trees,
        protected,
    }
}

fn try_backup_phase(
    app: &crate::apps::InstalledApp,
    plan: &CleanupPlan,
    opts: &FullCleanupOptions,
    scan: Option<&crate::scan_allow::AppFileSnapshot>,
    create_point: impl FnOnce(&str) -> (bool, String),
) -> BackupOutcome {
    let interrupted = |ok, message| {
        BackupOutcome::Abort(Box::new(aborted_report(
            app,
            String::new(),
            false,
            false,
            "cleanup cancelled".into(),
            false,
            ok,
            message,
            vec![],
        )))
    };
    if super::cleanup_cancelled() {
        return interrupted(false, String::new());
    }
    let mut restore_point_ok = false;
    let mut restore_point_msg = String::new();
    if opts.restore_point {
        let (rp_ok, rp_msg) = create_point(&format!(
            "Remova: {}",
            app.name.chars().take(40).collect::<String>()
        ));
        restore_point_ok = rp_ok;
        restore_point_msg = rp_msg;
        if super::cleanup_cancelled() {
            return interrupted(restore_point_ok, restore_point_msg);
        }
    }
    // Backup session is optional (product opt-in). Restore point stays decoupled.
    if !opts.backup_enabled {
        return BackupOutcome::Ready {
            backup_dir: String::new(),
            receipt: None,
            restore_point_ok,
            restore_point_msg,
        };
    }
    // a run with nothing to back up (e.g. uninstall-only) must not leave
    // an empty sealed session in the Safety Vault.
    if plan.allowed.is_empty() {
        return BackupOutcome::Ready {
            backup_dir: String::new(),
            receipt: None,
            restore_point_ok,
            restore_point_msg,
        };
    }
    // Finish the read-only capture before creating any session directory.
    let Some(receipt) = BackupReceipt::capture(&plan.allowed) else {
        return interrupted(restore_point_ok, restore_point_msg);
    };
    match crate::backup::create_session(&app.name) {
        Ok(session) => {
            let backup_dir = session.to_string_lossy().to_string();
            // A backup is not ready until its published contents authenticate.
            // Observe both phases under the same stop classification.
            let (prepared, cancelled) = super::observe_cancellation(|| {
                let (_, fail, errors) = crate::backup::backup_reviewed(
                    &plan.allowed,
                    &session,
                    Some(&plan.trees),
                    scan,
                    &mut LiveOwnership::new(
                        owner_for(app, cleanup_source_from_opts(opts), false),
                        scan,
                    ),
                    &|| {
                        if let Some(snapshot) = scan {
                            snapshot.verify_registration()?;
                            snapshot.check_registry(&plan.allowed)?;
                        }
                        revalidate::for_backup(app, cleanup_source_from_opts(opts), plan)
                    },
                );
                if fail > 0 {
                    return Err((format!("backup failed for {fail} item(s); aborted"), errors));
                }
                receipt
                    .authenticate(&session)
                    .map_err(|error| ("backup session failed".to_owned(), vec![error]))
            });
            let receipt = match prepared {
                Ok(receipt) => receipt,
                Err((message, errors)) => {
                    let mut report = aborted_report(
                        app,
                        backup_dir,
                        false,
                        false,
                        if cancelled {
                            "cleanup cancelled".into()
                        } else {
                            message
                        },
                        false,
                        restore_point_ok,
                        restore_point_msg,
                        errors,
                    );
                    report.backup_cancelled = cancelled;
                    return BackupOutcome::Abort(Box::new(report));
                }
            };
            BackupOutcome::Ready {
                backup_dir,
                receipt: Some(Box::new(receipt)),
                restore_point_ok,
                restore_point_msg,
            }
        }
        Err(e) => BackupOutcome::Abort(Box::new(aborted_report(
            app,
            String::new(),
            false,
            false,
            "backup session failed".to_string(),
            false,
            restore_point_ok,
            restore_point_msg,
            vec![e.to_string()],
        ))),
    }
}

/// Full scheduled-task name from a TaskCache\Tree registry path.
pub fn task_full_name_from_reg_path(reg_path: &str) -> String {
    let slashed = reg_path.replace('/', "\\");
    let marker = r"\TaskCache\Tree\";
    // matching against a lowercased copy and reusing that byte offset on
    // the original string is wrong — `to_lowercase` can change byte lengths.
    if let Some(pos) = find_ascii_case_insensitive(&slashed, marker) {
        let rest = &slashed[pos + marker.len()..];
        let rest = rest.trim_matches('\\');
        if !rest.is_empty() {
            return format!(r"\{rest}");
        }
    }
    crate::regops::leaf_name(reg_path)
}

fn find_ascii_case_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() {
        return Some(0);
    }
    h.windows(n.len()).position(|w| w.eq_ignore_ascii_case(n))
}

/// Extract the SERVICE name from a `...\Services\<name>[\<subkey>]` registry
/// path (value names via `|` are stripped first). Subkeys like `Parameters`
/// are never service names — returning them would run `sc delete Parameters`.
pub fn service_name_from_reg_path(reg_path: &str) -> Option<String> {
    let key = reg_path.split('|').next().unwrap_or(reg_path);
    let segs: Vec<&str> = key.split(['\\', '/']).collect();
    let idx = segs
        .iter()
        .position(|s| s.eq_ignore_ascii_case("Services"))?;
    let name = segs.get(idx + 1)?;
    if name.is_empty() {
        return None;
    }
    Some((*name).to_string())
}

/// Native stop/delete note for service/task registry keys — anchored to the
/// canonical HKLM roots. A `contains`-style trigger would let a forged shape
/// like `HKCU\x\...\Services\Spooler` drive `sc delete` at a REAL service or
/// `schtasks /delete` at a system task; only normalized HKLM prefixes qualify.
/// Returns `(native_ok, note)` when a native path applies, else None.
#[cfg(test)]
fn native_delete_note(reg_path: &str) -> Option<(bool, String)> {
    native_delete_checked(reg_path, &|| true)
}

fn native_delete_checked(reg_path: &str, can_delete: &dyn Fn() -> bool) -> Option<(bool, String)> {
    // Native stop/delete is a KEY-shaped, TOP-LEVEL operation only:
    // - a value item (`Services\X|Start`) removes one value, never the whole
    //   service;
    // - a subkey item (`Services\X\Parameters`) is refused by the registry
    //   gate and must not widen into deleting the whole service;
    // - a multi-pipe shape can never resolve cleanly. All of them stay on the
    //   gated registry path below.
    if reg_path.contains('|') {
        return None;
    }
    let key_norm = crate::safety::normalize_hklm(reg_path);
    if key_norm.starts_with(r"HKLM\SYSTEM\CURRENTCONTROLSET\SERVICES\") {
        // The service name is the segment AFTER Services — a leaf like
        // `Parameters` is a subkey, never a service name; anything deeper
        // than the service key itself is not a whole-service deletion.
        let svc = service_name_from_reg_path(reg_path)?;
        let top_level = key_norm
            .eq_ignore_ascii_case(&format!(r"HKLM\SYSTEM\CURRENTCONTROLSET\SERVICES\{svc}"));
        if !top_level {
            return None;
        }
        let native_ok = crate::regops::sc_delete_service_checked(&svc, can_delete);
        return Some((
            native_ok,
            if native_ok {
                format!("sc delete {svc}: ok")
            } else {
                format!("sc delete {svc}: failed or not found")
            },
        ));
    }
    if crate::regops::is_task_cache_tree_item(reg_path) {
        let Some(tn) = crate::regops::registered_cleanup_task(reg_path) else {
            return Some((
                false,
                "scheduled task registration could not be confirmed".into(),
            ));
        };
        let native_ok = can_delete() && crate::regops::schtasks_delete(&tn);
        return Some((
            native_ok,
            if native_ok {
                format!("schtasks delete {tn}: ok")
            } else {
                format!("schtasks delete {tn}: failed or not found")
            },
        ));
    }
    None
}

struct DeleteOutcome {
    deleted: u32,
    failed: u32,
    skipped: u32,
    delayed: u32,
    backup_unavailable: bool,
    protected: Vec<CleanupItem>,
    errors: Vec<String>,
    details: Vec<ItemDetail>,
}

use crate::protection::{LiveOwnership, RemovalOwner};

fn owner_for(
    app: &crate::apps::InstalledApp,
    source: crate::policy::CleanupSource,
    after_vendor: bool,
) -> RemovalOwner<'_> {
    if source == crate::policy::CleanupSource::Orphan {
        RemovalOwner::Orphan
    } else {
        RemovalOwner::Registered((!source.is_scoped_scan() && !after_vendor).then_some(app))
    }
}

struct WriteReview<'a> {
    trees: &'a crate::protection::Trees,
    rules: Option<crate::ignore::WriteRules>,
}

impl WriteReview<'_> {
    fn hold(&self) -> Result<std::sync::MutexGuard<'static, ()>, &'static str> {
        self.rules.as_ref().ok_or("inventory:rules")?.hold()
    }
}

#[cfg(test)]
fn current_review(trees: &crate::protection::Trees) -> WriteReview<'_> {
    WriteReview {
        trees,
        rules: crate::ignore::load_checked()
            .ok()
            .map(crate::ignore::WriteRules::new),
    }
}

/// Delete only items the gate allowed.
///
/// Takes the pre-computed allowed set rather than gating again: the gate's answer
/// depends on mutable global state (the ignore list on disk, the scan
/// allow-lists), so a second decision after the uninstaller could let an item
/// through that was refused — and therefore never backed up — moments earlier.
fn delete_planned_items_with_native(
    items: &[CleanupItem],
    native_delete: &mut impl FnMut(&str, &dyn Fn() -> bool) -> Option<(bool, String)>,
    receipt: Option<&BackupReceipt>,
    specialty: Option<(crate::scan_allow::AllowScope, Option<u64>)>,
    scan: Option<&crate::scan_allow::AppFileSnapshot>,
    owner: RemovalOwner<'_>,
    reviewed: WriteReview<'_>,
) -> DeleteOutcome {
    let mut path_results = None;
    let mut live = LiveOwnership::new(
        owner,
        match owner {
            RemovalOwner::Registered(Some(_)) => scan,
            _ => None,
        },
    );
    // Keep the approval's own registration until all dependent writes
    // succeed. A failed or changed file must leave a route to a fresh scan.
    let primary = match owner {
        RemovalOwner::Registered(Some(app)) => Some(app.registry_key.as_str()),
        _ => None,
    };
    let order = |it: &&CleanupItem| {
        it.kind == ItemKind::Registry
            && primary.is_some_and(|key| it.path.eq_ignore_ascii_case(key))
    };
    let (last, first): (Vec<_>, Vec<_>) = items.iter().partition(order);
    let mut result = delete_planned_items_with_io(
        first.into_iter().chain(last),
        primary,
        &mut |item| {
            let path = Path::new(&item.path);
            let mut check = live.for_tree(&item.path);
            let verify_ownership = || {
                check().map_err(FilesystemDeleteError::Refused)?;
                reviewed.hold().map_err(FilesystemDeleteError::Refused)
            };
            let expected = reviewed.trees.get(&item.path);
            let scoped_id = specialty
                .map(|(scope, revision)| crate::scan_allow::scoped_file_id(scope, revision, path))
                .transpose()
                .map_err(FilesystemDeleteError::Unverified)?;
            let scanned_id = scan
                .map(|scan| {
                    scan.expected(item)
                        .ok_or(FilesystemDeleteError::ScanChanged)
                })
                .transpose()?;
            if let Some(receipt) = receipt {
                return receipt.delete(
                    path,
                    scanned_id.or(scoped_id),
                    item.kind == ItemKind::Dir,
                    expected,
                    verify_ownership,
                );
            }
            #[cfg(windows)]
            if let Some(id) = scanned_id.or(scoped_id) {
                let tree =
                    crate::fsutil::pin_scanned_object(path, id, Some(item.kind == ItemKind::Dir))
                        .map_err(|error| {
                        if error.kind() == std::io::ErrorKind::InvalidData {
                            FilesystemDeleteError::ScanChanged
                        } else {
                            FilesystemDeleteError::Inspection(error)
                        }
                    })?;
                // Re-read ownership with the exact tree held, before any
                // child is disposed. A matching root ID alone is insufficient.
                let expected = expected.ok_or(FilesystemDeleteError::ScanChanged)?;
                tree.check_reviewed(expected).map_err(|_| {
                    FilesystemDeleteError::Refused(crate::protection::tree::CHANGED)
                })?;
                return tree.remove_scanned_checked(verify_ownership);
            }
            if matches!(owner, RemovalOwner::Orphan) {
                return Err(FilesystemDeleteError::Refused(
                    crate::orphans::OWNER_UNVERIFIED,
                ));
            }
            if let Some(expected) = expected {
                let tree = crate::fsutil::PinnedLocalDeleteTree::with_entry_limit(
                    path,
                    expected.members.len(),
                )
                .map_err(FilesystemDeleteError::Inspection)?;
                tree.check_reviewed(expected).map_err(|_| {
                    FilesystemDeleteError::Refused(crate::protection::tree::CHANGED)
                })?;
                return tree.remove_scanned_checked(verify_ownership);
            }
            crate::fsutil::PinnedLocalDeleteTree::new(path)
                .map_err(FilesystemDeleteError::Inspection)?
                .remove_scanned_checked(verify_ownership)
        },
        // The Windows reboot queue stores paths and cannot revalidate identity.
        &mut |_| false,
        &mut |path| {
            let _rules = match reviewed.hold() {
                Ok(guard) => guard,
                Err(reason) => return RegistryDelete::Refused(reason),
            };
            delete_registry_target(
                path,
                |path| {
                    if let Some(snapshot) = scan {
                        if !snapshot.verify_registry_target(path)? {
                            return Ok(false);
                        }
                    }
                    receipt.map_or(Ok(true), |receipt| receipt.verify_registry(path))
                },
                &mut *native_delete,
                |key, value| match (value, receipt) {
                    (Some(_), Some(receipt)) => receipt
                        .delete_registry_value(path)
                        .ok_or("registry value receipt missing")?,
                    (Some(name), None) => crate::regops::delete_value(key, name),
                    (None, _) => crate::regops::delete_key(key),
                },
            )
        },
        &mut |item| {
            let selected = crate::scanner::path_scope(item);
            // A receipt applies all authorized PATH edits together. Already
            // committed results must still be reported after a later rule edit.
            let _rules = if path_results.is_none() {
                match reviewed.hold() {
                    Ok(guard) => Some(guard),
                    Err(reason) => {
                        return crate::regops::BackedPathResult {
                            kept: true,
                            refusal: Some(reason),
                            ..Default::default()
                        }
                    }
                }
            } else {
                None
            };
            if let Some(receipt) = receipt {
                let mut result = path_results
                    .get_or_insert_with(|| receipt.scrub_paths(items))
                    .get(item.path.trim())
                    .cloned()
                    .unwrap_or_default();
                if let Some(scope) = selected {
                    result.scopes.retain(|(s, _)| *s == scope);
                    result.errors.retain(|e| e.starts_with(scope));
                    result.removed = result.scopes.contains(&(scope, "deleted"));
                    result.kept = result.scopes.contains(&(scope, "skipped"));
                }
                return result;
            }
            crate::regops::scrub_path_scopes(&item.path, selected).unwrap_or_else(|error| {
                crate::regops::BackedPathResult {
                    errors: vec![error],
                    ..Default::default()
                }
            })
        },
    );
    if let Some(key) = primary {
        if let Some(index) = items
            .iter()
            .position(|it| it.kind == ItemKind::Registry && it.path.eq_ignore_ascii_case(key))
        {
            if let Some(pos) = result
                .details
                .iter()
                .position(|d| d.kind == "registry" && d.path.eq_ignore_ascii_case(key))
            {
                let row = result.details.remove(pos);
                result.details.insert(index.min(result.details.len()), row);
            }
        }
    }
    result
}

enum RegistryDelete {
    Deleted(String),
    Missing,
    Kept(String),
    Refused(&'static str),
    Failed(String),
}

fn delete_registry_target(
    path: &str,
    verify: impl Fn(&str) -> Result<bool, String>,
    native: impl FnOnce(&str, &dyn Fn() -> bool) -> Option<(bool, String)>,
    delete: impl FnOnce(&str, Option<&str>) -> Result<bool, String>,
) -> RegistryDelete {
    let check = || match verify(path) {
        Ok(true) => None,
        Ok(false) => Some(RegistryDelete::Missing),
        Err(reason) => Some(RegistryDelete::Kept(reason)),
    };
    // Verify before the native transport as well as before a fallback.
    if let Some(outcome) = check() {
        return outcome;
    }
    let (key, value_name) = if path.contains('|') {
        let Some((key, name)) = crate::regops::split_value_path(path) else {
            return RegistryDelete::Failed("registry value name must not be empty".into());
        };
        (key, Some(name))
    } else {
        (path, None)
    };
    let task_cache_item = crate::regops::is_task_cache_tree_item(key);
    if task_cache_item && value_name.is_some() {
        return RegistryDelete::Kept(
            "scheduled task cache values cannot be removed independently".into(),
        );
    }
    let note = match native(path, &|| matches!(verify(path), Ok(true))) {
        Some((true, note)) => return RegistryDelete::Deleted(note),
        Some((false, note)) => {
            if let Some(outcome) = check() {
                return outcome;
            }
            note
        }
        None => String::new(),
    };
    if task_cache_item {
        return RegistryDelete::Kept(format!("scheduled task left unchanged: {note}"));
    }
    if let Some(outcome) = check() {
        return outcome;
    }
    match delete(key, value_name) {
        Ok(true) => RegistryDelete::Deleted(note),
        Ok(false) => RegistryDelete::Missing,
        Err(_) if note.is_empty() => RegistryDelete::Failed("registry delete failed".into()),
        Err(_) => RegistryDelete::Failed(format!("{note}; registry delete failed")),
    }
}

// Re-open only verified local metadata. Access denied is not evidence of a lock.
fn file_failure_message(path: &Path, error: &std::io::Error) -> String {
    if error.kind() == std::io::ErrorKind::PermissionDenied
        && crate::fsutil::pin_local_scan_path(path)
            .ok()
            .and_then(|pins| crate::fsutil::pin_metadata(pins.last()?).ok())
            .is_some_and(|meta| meta.is_file() && meta.permissions().readonly())
    {
        return "access denied with read-only attribute".into();
    }
    error.to_string()
}

fn delete_planned_items_with_io<'a>(
    items: impl IntoIterator<Item = &'a CleanupItem>,
    primary: Option<&str>,
    delete_fs: &mut impl FnMut(&CleanupItem) -> Result<(), FilesystemDeleteError>,
    schedule: &mut impl FnMut(&str) -> bool,
    delete_registry: &mut impl FnMut(&str) -> RegistryDelete,
    scrub_path: &mut impl FnMut(&CleanupItem) -> crate::regops::BackedPathResult,
) -> DeleteOutcome {
    let mut deleted = 0u32;
    let mut failed = 0u32;
    let mut skipped = 0u32;
    let mut delayed = 0u32;
    let mut backup_unavailable = false;
    let mut protected = vec![];
    let mut errors = vec![];
    let mut details = vec![];
    let mut kept_dependency = false;

    for it in items {
        match it.kind {
            ItemKind::Path => {
                let mut result = scrub_path(it);
                kept_dependency |= result.kept;
                if result.scopes.is_empty() {
                    result.scopes.push((
                        crate::scanner::path_scope(it).unwrap_or(""),
                        if !result.errors.is_empty() {
                            "failed"
                        } else if result.removed {
                            "deleted"
                        } else {
                            "skipped"
                        },
                    ));
                }
                for (scope, status) in result.scopes {
                    let message = match status {
                        "deleted" => {
                            deleted += 1;
                            "PATH entry removed".to_string()
                        }
                        "failed" => {
                            failed += 1;
                            errors.push(format!("{}: path delete failed", it.path));
                            result
                                .errors
                                .iter()
                                .find(|msg| msg.starts_with(scope))
                                .cloned()
                                .unwrap_or_else(|| "path delete failed".into())
                        }
                        _ => {
                            skipped += 1;
                            if let Some(reason) = result.refusal {
                                reason.to_owned()
                            } else if result.kept {
                                "PATH scope could not be verified against backup; kept".into()
                            } else {
                                "not found in PATH".into()
                            }
                        }
                    };
                    details.push(ItemDetail {
                        disposition: (status == "failed" || (status == "skipped" && result.kept))
                            .then_some(super::Disposition::Unverified),
                        path: it.path.clone(),
                        kind: "path".into(),
                        scope: (!scope.is_empty()).then(|| scope.to_owned()),
                        status: status.into(),
                        message,
                    });
                }
            }
            ItemKind::Registry => {
                let is_primary = primary.is_some_and(|key| it.path.eq_ignore_ascii_case(key));
                let result = if is_primary
                    && (kept_dependency || !protected.is_empty() || failed != 0 || delayed != 0)
                {
                    RegistryDelete::Kept(crate::scan_allow::APP_OBJECT_CHANGED.into())
                } else {
                    delete_registry(&it.path)
                };
                let unverified = matches!(
                    &result,
                    RegistryDelete::Kept(_) | RegistryDelete::Refused(_)
                );
                let (status, message) = match result {
                    RegistryDelete::Deleted(note) => {
                        deleted += 1;
                        ("deleted", note)
                    }
                    RegistryDelete::Missing => {
                        skipped += 1;
                        ("skipped", "registry entry missing".into())
                    }
                    RegistryDelete::Refused(reason) => {
                        kept_dependency = true;
                        skipped += 1;
                        ("skipped", reason.to_owned())
                    }
                    RegistryDelete::Kept(reason) => {
                        kept_dependency = true;
                        skipped += 1;
                        if reason == crate::scan_allow::APP_OBJECT_CHANGED
                            || reason.starts_with("scheduled task")
                        {
                            ("skipped", reason)
                        } else {
                            ("skipped", format!("registry source could not be verified against backup; kept: {reason}"))
                        }
                    }
                    RegistryDelete::Failed(message) => {
                        failed += 1;
                        errors.push(format!("{}: {message}", it.path));
                        ("failed", message)
                    }
                };
                details.push(ItemDetail {
                    disposition: unverified.then_some(super::Disposition::Unverified),
                    scope: None,
                    path: it.path.clone(),
                    kind: "registry".into(),
                    status: status.into(),
                    message,
                });
            }
            _ => {
                let p = Path::new(&it.path);
                // Inspect the leaf without traversing links. Never serialize an
                // unverifiable location as an ordinary failure or a missing file.
                let observation = crate::fsutil::open_local_scan_leaf(p, 0x80, 7)
                    .and_then(|(_, pin)| crate::fsutil::pin_metadata(&pin));
                let refusal = match observation {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        Some(("skipped", "path missing".into(), None))
                    }
                    Ok(meta) if crate::fsutil::is_reparse_metadata(&meta) => Some((
                        "skipped",
                        "reparse point".into(),
                        Some(super::Disposition::Unverified),
                    )),
                    Err(e) => Some((
                        "failed",
                        format!("cannot stat path: {e}"),
                        Some(super::Disposition::Unverified),
                    )),
                    Ok(_) => None,
                };
                if let Some((status, message, disposition)) = refusal {
                    if disposition.is_some() {
                        protected.push(it.clone());
                    }
                    if status == "failed" {
                        failed += 1;
                        errors.push(message.clone());
                    } else {
                        skipped += 1;
                    }
                    details.push(ItemDetail {
                        disposition,
                        scope: None,
                        path: it.path.clone(),
                        kind: format!("{:?}", it.kind).to_lowercase(),
                        status: status.into(),
                        message,
                    });
                    continue;
                }
                // recursive delete that refuses to walk child reparse points
                // (std remove_dir_all can follow a junction swapped after the root check).
                let res = delete_fs(it);
                if matches!(
                    &res,
                    Err(FilesystemDeleteError::Refused(_)
                        | FilesystemDeleteError::Inspection(_)
                        | FilesystemDeleteError::ScanChanged
                        | FilesystemDeleteError::BackupUnavailable(_)
                        | FilesystemDeleteError::Unverified(_))
                ) {
                    protected.push(it.clone());
                }
                match res {
                    Ok(()) => {
                        deleted += 1;
                        details.push(ItemDetail {
                            disposition: None,
                            scope: None,
                            path: it.path.clone(),
                            kind: format!("{:?}", it.kind).to_lowercase(),
                            status: "deleted".into(),
                            message: String::new(),
                        });
                    }
                    // A metadata read is weaker than the identity-bound pin.
                    // Keep the diagnostic but withhold the unverified location.
                    Err(FilesystemDeleteError::Inspection(error)) => {
                        failed += 1;
                        let message = file_failure_message(p, &error);
                        errors.push(message.clone());
                        details.push(ItemDetail {
                            disposition: Some(super::Disposition::Unverified),
                            scope: None,
                            path: it.path.clone(),
                            kind: format!("{:?}", it.kind).to_lowercase(),
                            status: "failed".into(),
                            message,
                        });
                    }
                    Err(FilesystemDeleteError::Unverified(reason)) => {
                        skipped += 1;
                        details.push(ItemDetail {
                            disposition: Some(super::Disposition::Unverified),
                            scope: None,
                            path: it.path.clone(),
                            kind: format!("{:?}", it.kind).to_lowercase(),
                            status: "skipped".into(),
                            message: format!("backup source could not be verified: {reason}"),
                        });
                    }
                    Err(FilesystemDeleteError::ScanChanged) => {
                        skipped += 1;
                        details.push(ItemDetail {
                            disposition: Some(super::Disposition::Unverified),
                            scope: None,
                            path: it.path.clone(),
                            kind: format!("{:?}", it.kind).to_lowercase(),
                            status: "skipped".into(),
                            message: crate::scan_allow::APP_OBJECT_CHANGED.into(),
                        });
                    }
                    Err(FilesystemDeleteError::Refused(reason)) => {
                        skipped += 1;
                        details.push(ItemDetail {
                            disposition: Some(super::Disposition::Unverified),
                            scope: None,
                            path: it.path.clone(),
                            kind: format!("{:?}", it.kind).to_lowercase(),
                            status: "skipped".into(),
                            message: reason.into(),
                        });
                    }
                    Err(FilesystemDeleteError::BackupUnavailable(error)) => {
                        backup_unavailable = true;
                        skipped += 1;
                        let message = format!("backup copy could not be verified: {error}");
                        errors.push(format!("{}: {message}", it.path));
                        details.push(ItemDetail {
                            disposition: Some(super::Disposition::Unverified),
                            scope: None,
                            path: it.path.clone(),
                            kind: format!("{:?}", it.kind).to_lowercase(),
                            status: "skipped".into(),
                            message,
                        });
                    }
                    Err(FilesystemDeleteError::PartialRemoval(_)) => {
                        failed += 1;
                        let message = crate::fsutil::RemovalInterrupted::MESSAGE;
                        errors.push(format!("{}: {message}", it.path));
                        details.push(ItemDetail {
                            disposition: Some(super::Disposition::Partial),
                            scope: None,
                            path: it.path.clone(),
                            kind: format!("{:?}", it.kind).to_lowercase(),
                            status: "failed".into(),
                            message: message.into(),
                        });
                    }
                    Err(FilesystemDeleteError::Io(error)) => {
                        // try schedule delete on reboot for locked files
                        if schedule(&it.path) {
                            delayed += 1;
                            details.push(ItemDetail {
                                disposition: None,
                                scope: None,
                                path: it.path.clone(),
                                kind: format!("{:?}", it.kind).to_lowercase(),
                                status: "delayed".into(),
                                message: "reboot delete".into(),
                            });
                        } else {
                            failed += 1;
                            let message = file_failure_message(p, &error);
                            errors.push(format!("{}: delete failed: {message}", it.path));
                            details.push(ItemDetail {
                                disposition: None,
                                scope: None,
                                path: it.path.clone(),
                                kind: format!("{:?}", it.kind).to_lowercase(),
                                status: "failed".into(),
                                message,
                            });
                        }
                    }
                }
            }
        }
    }
    DeleteOutcome {
        deleted,
        failed,
        skipped,
        delayed,
        backup_unavailable,
        protected,
        errors,
        details,
    }
}

// Keep the refusal reason, but do not count an absent or replaced object
// as space protected by us. A vendor's own removals are never reclaimed here.
type Retained = std::collections::HashMap<String, String>;

fn verified_stamp(tree: &crate::protection::tree::Tree) -> Option<String> {
    use crate::protection::tree::Reason;
    if tree.members.is_empty()
        || tree.reasons.contains(&Reason::Unverified)
        || tree.reasons.contains(&Reason::External)
    {
        return None;
    }
    let stamp = tree.stamp();
    (!stamp.is_empty()).then_some(stamp)
}

fn retained_identities(items: &[CleanupItem]) -> Retained {
    use crate::protection::tree::{Budget, Tree};
    let mut budget = Budget::new();
    items
        .iter()
        .filter_map(|it| {
            Some((
                it.path.clone(),
                Tree::retained_stamp(Path::new(&it.path), &mut budget)?,
            ))
        })
        .collect()
}

// The final set also contains late refusals and changes seen during deletion.
// A directory ID alone says nothing about the contents left by an uninstaller.
fn refresh_retained(items: &mut Vec<CleanupItem>, previous: Retained) {
    use crate::protection::tree::{Budget, Tree};
    let mut budget = Budget::new();
    items.retain_mut(|item| {
        let path = Path::new(&item.path);
        if crate::fsutil::scan_path_metadata(path)
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            return false;
        }
        if !previous
            .get(&item.path)
            .is_some_and(|old| Tree::retained_stamp(path, &mut budget).as_ref() == Some(old))
        {
            item.size_kb = None;
        }
        true
    });
}

/// Only final filesystem dispositions can release space. PATH rows often
/// contain exactly the same text as a selected directory.
fn storage_totals(
    selected: &[CleanupItem],
    details: &[ItemDetail],
    protected: &[CleanupItem],
) -> ((u64, u64, u64), super::IncompleteSizes) {
    let outcomes: std::collections::HashMap<_, _> = details
        .iter()
        .filter(|d| matches!(d.kind.as_str(), "file" | "dir"))
        .map(|d| ((d.kind.as_str(), d.path.as_str()), d.status.as_str()))
        .collect();
    let mut freed = Vec::new();
    let mut delayed = Vec::new();
    for item in selected {
        let kind = match item.kind {
            ItemKind::File => "file",
            ItemKind::Dir => "dir",
            _ => continue,
        };
        match outcomes.get(&(kind, item.path.as_str())).copied() {
            Some("deleted") => freed.push(item),
            Some("delayed") => delayed.push(item),
            _ => {}
        }
    }
    let incomplete = |item: &&CleanupItem| item.size_kb.is_none() || item.size_capped;
    let interrupted = details
        .iter()
        .any(|row| row.disposition == Some(super::Disposition::Partial));
    let partial = super::IncompleteSizes {
        reclaimed: interrupted || freed.iter().any(incomplete),
        kept: interrupted || protected.iter().any(|item| incomplete(&item)),
        delayed: delayed.iter().any(incomplete),
    };
    let totals = (
        sum_sizes_without_nested(freed.into_iter()),
        sum_sizes_without_nested(protected.iter()),
        sum_sizes_without_nested(delayed.into_iter()),
    );
    (totals, partial)
}

/// Sum item sizes without double-counting a child when its parent is also in
/// the set (both can be selected from different scan phases). Registry/path
/// rows have no size and never contribute.
fn sum_sizes_without_nested<'a>(items: impl Iterator<Item = &'a CleanupItem>) -> u64 {
    let mut rows: Vec<&CleanupItem> = items.filter(|it| it.size_kb.is_some()).collect();
    rows.sort_by_key(|it| it.path.len());
    let mut roots: Vec<String> = Vec::new();
    let mut sum = 0u64;
    for item in rows {
        let key = crate::fsutil::path_key(std::path::Path::new(&item.path))
            .unwrap_or_else(|| item.path.to_lowercase());
        if roots
            .iter()
            .any(|root| key == *root || key.starts_with(&format!("{root}\\")))
        {
            continue;
        }
        roots.push(key);
        sum = sum.saturating_add(item.size_kb.unwrap_or(0));
    }
    sum
}

/// Full cleanup: optional backup →official uninstall →residual delete.
fn ignore_read_abort(
    app: &crate::apps::InstalledApp,
    dry_run: bool,
    error: String,
) -> FullCleanupReport {
    FullCleanupReport {
        report_id: None,
        uninstall_status: UninstallStatus::NotRun,
        backup_cancelled: false,
        app_name: app.name.clone(),
        app_key: crate::apps::app_key(app),
        dry_run,
        backup_dir: String::new(),
        backup_verified: false,
        uninstall_ok: false,
        uninstall_message: error.clone(),
        deleted: 0,
        failed: 0,
        skipped: 0,
        delayed: 0,
        processed: None,
        size_incomplete: Default::default(),
        reclaimed_kb: 0,
        kept_kb: 0,
        delayed_kb: 0,
        aborted: true,
        reboot_pending: false,
        reboot_gate_persisted: true,
        review_record_failed: false,
        uninstall_review: None,
        restore_point_ok: false,
        restore_point_msg: String::new(),
        history_save_failed: false,
        errors: vec![error],
        item_details: vec![],
    }
}

#[cfg(test)]
pub fn run_full_cleanup(
    app: &crate::apps::InstalledApp,
    items: &[CleanupItem],
    opts: &FullCleanupOptions,
) -> FullCleanupReport {
    run_full_cleanup_before_delete(app, items, opts, || {})
}

#[cfg(test)]
pub(crate) fn run_full_cleanup_before_delete(
    app: &crate::apps::InstalledApp,
    items: &[CleanupItem],
    opts: &FullCleanupOptions,
    before_delete: impl FnOnce(),
) -> FullCleanupReport {
    run_full_cleanup_with_preflight(app, items, opts, None, before_delete, |app, elevated, _| {
        run_official_uninstall_locked(app, elevated)
    })
}

pub(crate) fn run_full_cleanup_for_scan(
    app: &crate::apps::InstalledApp,
    items: &[CleanupItem],
    opts: &FullCleanupOptions,
    scan: Option<&crate::scan_allow::AppFileSnapshot>,
) -> FullCleanupReport {
    let source = cleanup_source_from_opts(opts);
    if (!source.is_scoped_scan() || source == crate::policy::CleanupSource::Orphan)
        && scan.is_none()
    {
        return ignore_read_abort(app, opts.dry_run, "analysis must run before cleanup".into());
    }
    run_full_cleanup_with_preflight(
        app,
        items,
        opts,
        scan,
        || {},
        |live, elevated, generation| {
            super::uninstall::run_bound_uninstall(
                live,
                elevated,
                opts.batch_stamp.as_deref(),
                generation,
            )
        },
    )
}

fn run_full_cleanup_with_preflight(
    app: &crate::apps::InstalledApp,
    items: &[CleanupItem],
    opts: &FullCleanupOptions,
    scan: Option<&crate::scan_allow::AppFileSnapshot>,
    before_delete: impl FnOnce(),
    run_uninstaller: impl FnOnce(
        &crate::apps::InstalledApp,
        bool,
        Option<u64>,
    ) -> super::OfficialUninstallResult,
) -> FullCleanupReport {
    let cancelled = || super::scoped_cleanup_cancelled() == Some(true);
    let guard = match super::wait_for_cleanup_lock(cancelled) {
        Ok(Some(guard)) if !cancelled() => guard,
        Ok(_) => return ignore_read_abort(app, opts.dry_run, "cleanup cancelled".into()),
        Err(reason) => return ignore_read_abort(app, opts.dry_run, reason.into()),
    };
    super::begin_cleanup_control();
    if super::dispatch::waiting() && !opts.dry_run {
        return ignore_read_abort(app, false, "batch:running".into());
    }
    let source = cleanup_source_from_opts(opts);
    let originals;
    let mut scoped_scan = None;
    let items = if let Some(scope) = source.specialty_scope() {
        if !opts.skip_official_uninstall && !opts.dry_run {
            return ignore_read_abort(
                app,
                false,
                "specialty cleanup cannot run an uninstaller".into(),
            );
        }
        originals =
            match crate::scan_allow::resolve_scoped_snapshot(scope, opts.scope_revision, items) {
                Ok((items, authorized)) => {
                    scoped_scan = Some(authorized);
                    items
                }
                Err(error) => return ignore_read_abort(app, opts.dry_run, error),
            };
        originals.as_slice()
    } else {
        items
    };
    let scan = scoped_scan.as_ref().or(scan);
    let ignore = match crate::ignore::load_checked() {
        Ok(ignore) => ignore,
        Err(e) => return ignore_read_abort(app, opts.dry_run, e),
    };
    if !source.is_scoped_scan() {
        if let Err(error) = crate::ignore::require_visible_app(&ignore, app) {
            return ignore_read_abort(app, opts.dry_run, error);
        }
    }
    if opts.dry_run {
        if let Some(id) = opts.uninstall_review {
            if let Err(error) = super::uninstall_review::verify(app, id) {
                return ignore_read_abort(app, true, error);
            }
        }
        let dry = run_cleanup_dry_for_app_snapshot(app, items, source, scan);
        return FullCleanupReport {
            report_id: None,
            uninstall_status: UninstallStatus::NotRun,
            backup_cancelled: false,
            app_name: dry.app_name,
            app_key: dry.app_key,
            dry_run: true,
            backup_dir: String::new(),
            backup_verified: false,
            uninstall_ok: false,
            uninstall_message: dry.uninstall_message,
            deleted: dry.deleted_planned,
            failed: 0,
            skipped: dry.skipped,
            delayed: 0,
            processed: None,
            size_incomplete: Default::default(),
            reclaimed_kb: 0,
            kept_kb: 0,
            delayed_kb: 0,
            aborted: false,
            reboot_pending: false,
            reboot_gate_persisted: true,
            review_record_failed: false,
            uninstall_review: None,
            restore_point_ok: false,
            restore_point_msg: String::new(),
            history_save_failed: false,
            errors: dry.errors,
            item_details: dry.item_details,
        };
    }

    // A 1641 in this session has already started a reboot. Deleting anything
    // before that reboot finishes can leave a half-completed state, so every
    // cleanup fails closed, regardless of which app reported the 1641.
    if super::reboot::any_pending() {
        return aborted_report(
            app,
            String::new(),
            false,
            // This app's uninstaller was never launched. Reporting success here
            // made the batch summary claim the app was uninstalled.
            false,
            super::reboot::BLOCKED_MESSAGE.into(),
            true,
            false,
            String::new(),
            vec![],
        );
    }
    if let Some(id) = opts.uninstall_review {
        if let Err(error) = super::uninstall_review::verify(app, id) {
            return ignore_read_abort(app, false, error);
        }
    }

    if let Some(snapshot) = scan {
        if let Err(error) = snapshot.verify_registration() {
            return ignore_read_abort(app, false, error);
        }
    }
    if let Err(error) = super::dispatch::check_handoff(app, opts.batch_stamp.as_deref(), false) {
        return ignore_read_abort(app, false, error);
    }
    let selected: Vec<&CleanupItem> = items
        .iter()
        .filter(|it| !it.path.trim().is_empty())
        .collect();
    // Empty leftover set is valid when the user asked for official uninstall only
    // (batch "no default-selectable residue" — should still remove the app).
    if selected.is_empty() && opts.skip_official_uninstall {
        return aborted_report(
            app,
            String::new(),
            false,
            false,
            "no items".into(),
            false,
            false,
            String::new(),
            vec![],
        );
    }

    // A new cleanup replaces the lock-end authorization; stale failed paths
    // must never remain valid across reports.
    if cancelled() {
        return ignore_read_abort(app, false, "cleanup cancelled".into());
    }
    crate::locks::remember_failed_lock_roots(
        &guard,
        &app.install_location,
        &[],
        Default::default(),
    );
    let owned_selected: Vec<CleanupItem> = selected.iter().map(|it| (*it).clone()).collect();
    // The single gate decision, shared by the backup phase and the delete phase.
    let mut plan = plan_cleanup_items(
        app,
        &owned_selected,
        cleanup_source_from_opts(opts),
        &ignore,
        scan,
    );

    if cancelled() {
        return ignore_read_abort(app, false, "cleanup cancelled".into());
    }
    let vendor = !opts.skip_official_uninstall && scan.is_some();
    if vendor && opts.backup_enabled {
        if let Err(error) =
            crate::protection::vendor::validate(app, opts.vendor_review.as_deref(), false)
        {
            return ignore_read_abort(app, false, error);
        }
    }

    if cancelled() {
        return ignore_read_abort(app, false, "cleanup cancelled".into());
    }
    let before = crate::space_meter::Volumes::start(plan.trees.keys().map(Path::new));
    let (backup_dir, receipt, restore_point_ok, restore_point_msg) =
        match try_backup_phase(app, &plan, opts, scan, crate::sysops::create_restore_point) {
            BackupOutcome::Ready {
                backup_dir,
                receipt,
                restore_point_ok,
                restore_point_msg,
            } => (backup_dir, receipt, restore_point_ok, restore_point_msg),
            BackupOutcome::Abort(report) => return *report,
        };
    let backup_verified = receipt.is_some();
    if super::cleanup_cancelled() {
        return aborted_report(
            app,
            backup_dir,
            backup_verified,
            false,
            "cleanup cancelled".into(),
            false,
            restore_point_ok,
            restore_point_msg,
            vec!["cleanup cancelled before the official uninstaller".into()],
        );
    }

    if !source.is_scoped_scan() {
        // The backup can run long enough for the user's ignore rules to change.
        if let Err(error) = crate::ignore::load_checked()
            .and_then(|list| crate::ignore::require_visible_app(&list, app))
        {
            return aborted_report(
                app,
                backup_dir,
                backup_verified,
                false,
                error.clone(),
                false,
                restore_point_ok,
                restore_point_msg,
                vec![error],
            );
        }
    }

    let mut status = UninstallStatus::Skipped;
    // Do not pair the scan's estimate with a more recent baseline.
    let mut retained = match scan {
        Some(s) => plan
            .protected
            .iter()
            .filter_map(|it| Some((it.path.clone(), s.retained_stamp(it)?.to_owned())))
            .collect(),
        None => retained_identities(&plan.protected),
    };
    retained.extend(
        plan.trees
            .iter()
            .filter_map(|(path, tree)| Some((path.clone(), verified_stamp(tree)?))),
    );
    let mut uninstall_ok = false;
    let mut uninstall_message = "skipped".into();
    let mut uninstall_had_command = false;
    let mut reboot_gate_persisted = true;
    let mut review_record_failed = false;
    let mut uninstall_review = opts.uninstall_review;
    if !opts.skip_official_uninstall {
        let mut generation = None;
        if vendor {
            let valid =
                crate::protection::vendor::validate(app, opts.vendor_review.as_deref(), true)
                    .and_then(|stamp| {
                        generation = Some(stamp);
                        revalidate::for_backup(app, source, &plan)
                    })
                    .and_then(|_| crate::protection::verify_all(&plan.trees).map_err(String::from))
                    .and_then(|_| {
                        super::dispatch::check_handoff(app, opts.batch_stamp.as_deref(), false)
                    });
            if let Err(error) = valid {
                return aborted_report(
                    app,
                    backup_dir,
                    backup_verified,
                    false,
                    error.clone(),
                    false,
                    restore_point_ok,
                    restore_point_msg,
                    vec![error],
                );
            }
        }
        let official = run_uninstaller(app, crate::sysops::is_elevated_for_gate(), generation);
        status = if official.reboot_initiated {
            UninstallStatus::RebootInitiated
        } else if super::uninstall::restart_required(&official.message) {
            UninstallStatus::RebootRequired
        } else if official.message == super::uninstall::OBSERVER_UNAVAILABLE {
            UninstallStatus::Unknown
        } else if super::uninstall::observing(&official.message) {
            UninstallStatus::Observing
        } else if official.message == "cleanup cancelled" {
            UninstallStatus::NotRun
        } else if !official.had_command {
            UninstallStatus::Skipped
        } else if official.ok {
            UninstallStatus::Ok
        } else {
            UninstallStatus::Failed
        };
        uninstall_ok = official.ok;
        uninstall_message = official.message.clone();
        uninstall_had_command = official.had_command;
        reboot_gate_persisted = official.reboot_gate_persisted;
        review_record_failed = official.review_record_failed;
        uninstall_review = official.uninstall_review;
        // MSI 1641 means the uninstaller initiated a reboot. Postpone further
        // cleanup until restart so a shutdown cannot interrupt deletion.
        if super::uninstall::restart_required(&official.message) {
            let mut report = aborted_report(
                app,
                backup_dir,
                backup_verified,
                official.ok,
                official.message,
                false,
                restore_point_ok,
                restore_point_msg,
                vec![],
            );
            report.uninstall_status = status;
            report.review_record_failed = review_record_failed;
            return report;
        }
        if official.reboot_initiated {
            // Distinct from the 3010 "reboot required" message: this one
            // tells the user residual deletion was skipped on purpose.
            let mut errors = vec![];
            if !official.reboot_gate_persisted {
                errors.push("reboot gate state could not be persisted".into());
            }
            let mut report = aborted_report(
                app,
                backup_dir,
                backup_verified,
                true,
                super::reboot::INITIATED_MESSAGE.into(),
                true,
                restore_point_ok,
                restore_point_msg,
                errors,
            );
            report.reboot_gate_persisted = official.reboot_gate_persisted;
            report.uninstall_status = status;
            report.review_record_failed = review_record_failed;
            return report;
        }
    }
    let with_review_status = |mut report: FullCleanupReport| {
        report.uninstall_status = status;
        report.review_record_failed = review_record_failed;
        report
    };
    // The requested official uninstall must be confirmed before deleting
    // selected leftovers. Explicit residual-only cleanup remains available.
    if uninstall_had_command && !uninstall_ok {
        return with_review_status(aborted_report(
            app,
            backup_dir,
            backup_verified,
            uninstall_ok,
            uninstall_message,
            false,
            restore_point_ok,
            restore_point_msg,
            vec!["official uninstaller failed; leftover cleanup skipped".into()],
        ));
    }
    if super::cleanup_cancelled() {
        let mut report = aborted_report(
            app,
            backup_dir,
            backup_verified,
            uninstall_ok,
            "cleanup cancelled".into(),
            false,
            restore_point_ok,
            restore_point_msg,
            vec!["cleanup cancelled before deleting leftovers".into()],
        );
        report.uninstall_review = uninstall_review;
        return with_review_status(report);
    }

    before_delete();
    if let Some(id) = uninstall_review {
        if let Err(error) = super::uninstall_review::verify(app, id) {
            let retryable = super::uninstall_review::can_recheck(&error);
            let mut report = aborted_report(
                app,
                backup_dir,
                backup_verified,
                uninstall_ok,
                error,
                false,
                restore_point_ok,
                restore_point_msg,
                vec![],
            );
            if retryable {
                report.uninstall_review = Some(id);
            }
            return with_review_status(report);
        }
    }
    if let Some(scope) = source.specialty_scope() {
        if let Err(error) =
            crate::scan_allow::resolve_scoped_items(scope, opts.scope_revision, &plan.allowed)
        {
            return with_review_status(aborted_report(
                app,
                backup_dir,
                backup_verified,
                false,
                error,
                false,
                restore_point_ok,
                restore_point_msg,
                vec![],
            ));
        }
    }
    // An official removal may legitimately retire the registration. A
    // residual-only request may not silently inherit a replacement.
    if opts.skip_official_uninstall {
        if let Some(snapshot) = scan {
            if let Err(error) = snapshot.verify_registration() {
                return aborted_report(
                    app,
                    backup_dir,
                    backup_verified,
                    false,
                    error,
                    false,
                    restore_point_ok,
                    restore_point_msg,
                    vec![],
                );
            }
        }
    }
    let rules = revalidate::before_delete(
        app,
        source,
        &mut plan,
        vendor && uninstall_ok,
        uninstall_review,
    );
    if !super::enter_cleanup_deletion() {
        let mut report = aborted_report(
            app,
            backup_dir,
            backup_verified,
            uninstall_ok,
            "cleanup cancelled".into(),
            false,
            restore_point_ok,
            restore_point_msg,
            vec!["cleanup cancelled before deleting leftovers".into()],
        );
        report.uninstall_review = uninstall_review;
        return with_review_status(report);
    }
    let (mut del, files) = crate::locks::capture_conflicts(&plan.trees, || {
        delete_planned_items_with_native(
            &plan.allowed,
            &mut native_delete_checked,
            receipt.as_deref(),
            source
                .specialty_scope()
                .map(|scope| (scope, opts.scope_revision)),
            scan,
            owner_for(app, source, vendor && uninstall_ok),
            WriteReview {
                trees: &plan.trees,
                rules,
            },
        )
    });
    // An empty parent is deletable only as a separately authorized directory.
    // It goes through the identical pinned-tree path and gets its own report row.
    plan.protected.append(&mut del.protected);
    refresh_retained(&mut plan.protected, retained);
    let ((reclaimed_kb, kept_kb, delayed_kb), size_incomplete) =
        storage_totals(&owned_selected, &del.details, &plan.protected);
    del.skipped += plan.refused.len() as u32;
    del.details.extend(plan.refused);
    let failed_lock_paths: Vec<(String, bool)> = del
        .details
        .iter()
        .filter(|d| {
            d.status == "failed"
                && (!app.install_location.trim().is_empty()
                    || matches!(d.kind.as_str(), "file" | "dir"))
        })
        .map(|d| (d.path.clone(), d.kind == "dir"))
        .collect();
    crate::locks::remember_failed_lock_roots(
        &guard,
        &app.install_location,
        &failed_lock_paths,
        files,
    );
    // Only invalidate what this cleanup actually touched. Clearing every
    // registry enumeration after each app made a 30-app batch re-walk ~33k
    // subkeys per app (+72% analyze time) even when it deleted no registry row.
    let registry_touched = del
        .details
        .iter()
        .any(|d| d.kind == "registry" && matches!(d.status.as_str(), "deleted" | "delayed"));
    if registry_touched {
        crate::regscan::invalidate_subkey_cache();
        crate::scanner::reg_scans::invalidate_muicache_cache();
    }
    let service_touched = del.details.iter().any(|d| {
        d.kind == "registry"
            && matches!(d.status.as_str(), "deleted" | "delayed")
            && d.path.to_ascii_uppercase().contains("\\SERVICES\\")
    });
    if service_touched {
        crate::scanner::reg_scans::invalidate_service_snapshot();
    }

    FullCleanupReport {
        report_id: None,
        uninstall_status: status,
        backup_cancelled: false,
        app_name: app.name.clone(),
        app_key: crate::apps::app_key(app),
        dry_run: false,
        backup_dir,
        backup_verified: backup_verified && !del.backup_unavailable,
        uninstall_ok,
        uninstall_message,
        deleted: del.deleted,
        failed: del.failed,
        skipped: del.skipped,
        delayed: del.delayed,
        processed: Some(crate::space_meter::processed(&plan.trees, &del.details).observed(before)),
        size_incomplete,
        reclaimed_kb,
        kept_kb,
        delayed_kb,
        aborted: false,
        reboot_pending: false,
        reboot_gate_persisted,
        review_record_failed,
        uninstall_review,
        restore_point_ok,
        restore_point_msg,
        history_save_failed: false,
        errors: del.errors,
        item_details: del.details,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(windows)]
    fn distinguish_exclusive_read_lock_from_attributes_and_access_denied() {
        use std::os::windows::fs::OpenOptionsExt;
        let temp = crate::test_support::TempDir::new("file-diagnostics");
        let path = temp.join("independent.bin");
        std::fs::write(&path, b"preserved").unwrap();
        let denied = std::io::Error::from_raw_os_error(5);
        assert_eq!(file_failure_message(&path, &denied), denied.to_string());
        let handle = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        let lock = std::fs::File::open(&path).unwrap_err();
        assert_eq!(lock.raw_os_error(), Some(32));
        assert_eq!(file_failure_message(&path, &lock), lock.to_string());
        drop(handle);
        let original = std::fs::metadata(&path).unwrap().permissions();
        let mut readonly = original.clone();
        readonly.set_readonly(true);
        std::fs::set_permissions(&path, readonly).unwrap();
        let message = file_failure_message(&path, &denied);
        assert!(std::fs::metadata(&path).unwrap().permissions().readonly());
        std::fs::set_permissions(&path, original).unwrap();
        assert_eq!(message, "access denied with read-only attribute");
        assert_eq!(std::fs::read(&path).unwrap(), b"preserved");
    }

    #[test]
    fn a_failed_scheduled_task_removal_never_falls_back_to_registry() {
        let path = format!(r"{}\Tree\Fixture", crate::regops::TASK_CACHE_ROOT);
        let outcome = delete_registry_target(
            &path,
            |_| Ok(true),
            |_, _| Some((false, "task not found".into())),
            |_, _| panic!("task cleanup reached registry deletion"),
        );
        assert!(matches!(outcome, RegistryDelete::Kept(_)));
        let outcome = delete_registry_target(
            &format!("{path}|Id"),
            |_| Ok(true),
            |_, _| panic!("task metadata reached task removal"),
            |_, _| panic!("task metadata reached registry deletion"),
        );
        assert!(matches!(outcome, RegistryDelete::Kept(_)));
    }

    #[test]
    fn changed_registry_target_never_reaches_either_delete_transport() {
        let path = r"HKLM64\SYSTEM\CurrentControlSet\Services\VendorFixture";
        let result = delete_registry_target(
            path,
            |_| Err("registry key or subtree changed".into()),
            |_, _| panic!("native delete reached"),
            |_, _| panic!("registry fallback reached"),
        );
        assert!(matches!(result, RegistryDelete::Kept(_)));
        let changed = std::cell::Cell::new(false);
        let result = delete_registry_target(
            path,
            |_| {
                if changed.get() {
                    Err("registry key was replaced".into())
                } else {
                    Ok(true)
                }
            },
            |_, recheck| {
                changed.set(true);
                assert!(!recheck());
                Some((false, "native cleanup stopped".into()))
            },
            |_, _| panic!("registry fallback reached"),
        );
        assert!(matches!(result, RegistryDelete::Kept(_)));
    }

    #[test]
    fn a_retained_estimate_belongs_to_the_original_observation() {
        let _lock = crate::scan_allow::test_lock();
        let fixture = crate::test_support::TempDir::new("estimate-before-review");
        let root = fixture.subdir("Shared");
        let file = root.join("data.bin");
        std::fs::write(&file, [7; 1024]).unwrap();
        let mut items = [crate::scan_allow::test_item(root.to_str().unwrap())];
        items[0].shared = true;
        items[0].size_kb = Some(1);
        let subject = crate::apps::InstalledApp {
            name: "Fixture".into(),
            publisher: "Publisher".into(),
            version: "1".into(),
            install_location: root.to_string_lossy().into_owned(),
            source: "HKLM64".into(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            registry_key: "fixture".into(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        crate::ignore::with_test_ignore_path(fixture.join("ignore.json"), || {
            let rev = crate::scan_allow::remember_for_display("estimate", &mut items);
            let scan = crate::scan_allow::resolve_app_files("estimate", rev, &items).unwrap();
            let plan = || {
                plan_cleanup_items(
                    &subject,
                    &items,
                    crate::policy::CleanupSource::Uninstall,
                    &Default::default(),
                    Some(&scan),
                )
            };
            assert_eq!(plan().protected[0].size_kb, Some(1));
            std::fs::rename(&file, fixture.join("kept.bin")).unwrap();
            let protected = plan().protected;
            assert_eq!(protected[0].size_kb, None);
            assert!(storage_totals(&[], &[], &protected).1.kept);
            assert_eq!(std::fs::read(fixture.join("kept.bin")).unwrap(), [7; 1024]);
        });
    }

    #[test]
    fn a_lock_before_identity_verification_preserves_diagnostics_without_authorizing_export() {
        use std::os::windows::fs::OpenOptionsExt;
        let _allow = crate::scan_allow::test_lock();
        let dir = crate::test_support::TempDir::new("before-pin");
        let path = dir.join("source.bin");
        std::fs::write(&path, b"unchanged").unwrap();
        let mut items = [crate::scan_allow::test_item(path.to_str().unwrap())];
        items[0].kind = ItemKind::File;
        let rev = crate::scan_allow::remember_for_display("locked", &mut items);
        let scan = crate::scan_allow::resolve_app_files("locked", rev, &items).unwrap();
        let handle = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        let out = delete_planned_items_with_native(
            &items,
            &mut |_, _| panic!(),
            None,
            None,
            Some(&scan),
            RemovalOwner::Registered(None),
            current_review(&Default::default()),
        );
        drop(handle);
        assert_eq!((out.deleted, out.failed, out.delayed), (0, 1, 0));
        assert!(matches!(
            out.details[0].disposition,
            Some(super::super::Disposition::Unverified)
        ));
        assert!(!out.details[0].message.is_empty());
        assert!(out.errors.iter().all(|e| !e.contains("source.bin")));
        assert_eq!(std::fs::read(path).unwrap(), b"unchanged");
    }

    #[test]
    fn a_late_unreadable_or_linked_target_is_always_withheld() {
        let dir = crate::test_support::TempDir::new("last-check");
        let file = dir.join("ordinary");
        std::fs::write(&file, b"unchanged").unwrap();
        let link = dir.join("linked");
        let target = dir.subdir("outside");
        let status = std::process::Command::new(crate::regops::sys_tool("cmd.exe"))
            .args(["/D", "/C", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .status()
            .unwrap();
        assert!(status.success());
        let items = [dir.join("invalid?name"), link.clone(), dir.join("absent")]
            .map(|p| crate::scan_allow::test_item(p.to_str().unwrap()));
        let result = delete_planned_items_with_io(
            &items,
            None,
            &mut |_| panic!("delete"),
            &mut |_| panic!(),
            &mut |_| panic!(),
            &mut |_| panic!(),
        );
        std::fs::remove_dir(link).unwrap();
        assert!(target.exists());
        assert_eq!(std::fs::read(file).unwrap(), b"unchanged");
        assert_eq!(result.deleted, 0);
        assert_eq!(result.details.len(), 3);
        for detail in &result.details[..2] {
            assert!(
                matches!(
                    detail.disposition,
                    Some(super::super::Disposition::Unverified)
                ),
                "{}",
                detail.message
            );
        }
        assert_eq!(result.details[2].message, "path missing");
    }

    #[test]
    fn missing_path_retains_its_selected_scope() {
        for scope in ["User", "Machine"] {
            let mut item = crate::scan_allow::tests::cleanup_item(r"C:\Apps\Shared");
            item.kind = ItemKind::Path;
            item.reason = format!("PATH entry ({scope})");
            for kept in [false, true] {
                let out = delete_planned_items_with_io(
                    std::slice::from_ref(&item),
                    None,
                    &mut |_| panic!(),
                    &mut |_| panic!(),
                    &mut |_| panic!(),
                    &mut |_| crate::regops::BackedPathResult {
                        kept,
                        ..Default::default()
                    },
                );
                assert_eq!(out.details[0].scope.as_deref(), Some(scope));
                assert_eq!(out.details[0].message.contains("backup"), kept);
                assert_eq!(out.details[0].disposition.is_some(), kept);
                assert_eq!((out.skipped, out.deleted), (1, 0));
            }
            let out = delete_planned_items_with_io(
                std::slice::from_ref(&item),
                None,
                &mut |_| panic!(),
                &mut |_| panic!(),
                &mut |_| panic!(),
                &mut |_| crate::regops::BackedPathResult {
                    errors: vec![format!("{scope}: unexpected type for Path {scope}")],
                    scopes: vec![(scope, "failed")],
                    ..Default::default()
                },
            );
            assert_eq!(out.failed, 1);
            let wire = serde_json::to_value(&out.details[0]).unwrap();
            assert_eq!(wire["disposition"], "unverified");
        }
    }

    #[test]
    fn report_totals_do_not_double_count_nested_paths() {
        let mk = |path: &str, kb: Option<u64>| CleanupItem {
            path: path.into(),
            kind: ItemKind::Dir,
            score: 90,
            confidence: crate::scanner::Confidence::Confirmed,
            risk: crate::scanner::RiskLevel::Low,
            reason: "t".into(),
            evidence: vec![],
            shared: false,
            service_bound: false,
            user_data: false,
            user_library: false,
            size_kb: kb,
            size_capped: false,
            bucket: None,
        };
        let items = [
            mk(r"C:\Apps\Demo", Some(100)),
            mk(r"C:\Apps\Demo\cache", Some(40)),
            mk(r"C:\Apps\Other", Some(10)),
            mk(r"HKCU\Software\Demo", None),
        ];
        assert_eq!(super::sum_sizes_without_nested(items.iter()), 110);
        let mut entry = items[0].clone();
        entry.kind = ItemKind::Path;
        let selected = [items[0].clone(), entry];
        let mut details = vec![ItemDetail {
            disposition: None,
            path: items[0].path.clone(),
            kind: "path".into(),
            status: "deleted".into(),
            scope: Some("User".into()),
            message: String::new(),
        }];
        assert_eq!(storage_totals(&selected, &details, &[]).0, (0, 0, 0));
        let mut limited = items[2].clone();
        limited.size_capped = true;
        let (counts, partial) = storage_totals(&selected, &details, &[limited]);
        assert_eq!(counts, (0, 10, 0));
        assert!(partial.kept && !partial.reclaimed && !partial.delayed);
        let (counts, partial) = storage_totals(&selected, &details, &[mk(r"C:\Unknown", None)]);
        assert_eq!(counts, (0, 0, 0));
        assert!(partial.kept);
        assert_eq!(
            storage_totals(&selected, &details, &items[0..2]).0,
            (0, 100, 0)
        );
        for (status, expected) in [
            ("skipped", (0, 0, 0)),
            ("failed", (0, 0, 0)),
            ("delayed", (0, 0, 100)),
            ("deleted", (100, 0, 0)),
        ] {
            details.push(ItemDetail {
                disposition: None,
                kind: "dir".into(),
                status: status.into(),
                scope: None,
                ..details[0].clone()
            });
            assert_eq!(storage_totals(&selected, &details, &[]).0, expected);
            details.pop();
        }
    }

    #[test]
    fn task_full_name_from_taskcache_tree() {
        assert_eq!(
            task_full_name_from_reg_path(
                r"HKLM64\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Schedule\TaskCache\Tree\Vendor\Foo\MyTask"
            ),
            r"\Vendor\Foo\MyTask"
        );
        assert_eq!(
            task_full_name_from_reg_path(r"HKLM\...\TaskCache\Tree\Simple"),
            r"\Simple"
        );
        // `İ` grows under to_lowercase, so an offset measured in the
        // lowercased copy used to slice the original string at the wrong byte.
        assert_eq!(
            task_full_name_from_reg_path("HKLM64\\İ\\TaskCache\\Tree\\Vendor\\Foo\\MyTask"),
            r"\Vendor\Foo\MyTask"
        );
    }

    /// `sc delete` must target the segment after Services — subkeys like
    /// Parameters are service configuration, never a service name.
    #[test]
    fn service_name_taken_from_services_segment() {
        assert_eq!(
            service_name_from_reg_path(
                r"HKLM64\SYSTEM\CurrentControlSet\Services\VendorSvc\Parameters"
            )
            .as_deref(),
            Some("VendorSvc")
        );
        assert_eq!(
            service_name_from_reg_path(r"HKLM\SYSTEM\CurrentControlSet\Services\VendorSvc")
                .as_deref(),
            Some("VendorSvc")
        );
        // value items keep the key part only.
        assert_eq!(
            service_name_from_reg_path(r"HKLM\SYSTEM\CurrentControlSet\Services\VendorSvc|Start")
                .as_deref(),
            Some("VendorSvc")
        );
        // The Services root itself carries no service name.
        assert_eq!(
            service_name_from_reg_path(r"HKLM\SYSTEM\CurrentControlSet\Services"),
            None
        );
    }

    /// Prefix regressions must fail without ever spawning a native command.
    #[test]
    fn native_delete_requires_canonical_hklm_prefix() {
        let spy = crate::test_support::native_commands::Spy::new();
        assert_eq!(
            native_delete_note(r"HKCU\Software\x\SYSTEM\CURRENTCONTROLSET\SERVICES\RemovaFakeSvc"),
            None,
            "forged service shape must not trigger sc delete"
        );
        assert_eq!(
            native_delete_note(r"HKCU\Software\x\Schedule\TaskCache\Tree\Vendor\Foo"),
            None,
            "forged task shape must not trigger schtasks delete"
        );
        // The leaf gate refuses this real name; the test transport independently
        // prevents a host mutation even if that gate regresses.
        let note = native_delete_note(r"HKLM64\SYSTEM\CurrentControlSet\Services\Spooler");
        assert!(
            spy.calls().is_empty(),
            "protected service reached native commands"
        );
        assert_eq!(
            note,
            Some((false, "sc delete Spooler: failed or not found".to_string()))
        );
        // A VALUE item removes one value, never the whole service — the native
        // arm must not fire for it (over-reach fixed in this round).
        assert_eq!(
            native_delete_note(r"HKLM\SYSTEM\CurrentControlSet\Services\Spooler|Start"),
            None
        );
        // A subkey item is gated to a registry refusal, not a whole-service
        // native deletion.
        assert_eq!(
            native_delete_note(r"HKLM64\SYSTEM\CurrentControlSet\Services\Spooler\Parameters"),
            None
        );
        assert!(
            spy.calls().is_empty(),
            "refused shapes reached native commands"
        );
    }

    /// Spy success makes a missing guard fail assertions; no command can spawn.
    #[test]
    fn native_tools_refuse_critical_and_system_targets() {
        let spy = crate::test_support::native_commands::Spy::new();
        for name in ["Spooler", "RpcSs", "MicrosoftEdgeUpdate"] {
            let deleted = crate::regops::sc_delete_service(name);
            assert!(
                spy.calls().is_empty(),
                "protected service reached native commands: {name}"
            );
            assert!(!deleted);
        }
        let running = crate::regops::sc_set_service_running("MicrosoftEdgeUpdate", false);
        assert!(
            spy.calls().is_empty(),
            "protected service state reached native commands"
        );
        assert!(running.is_err());
        assert!(crate::safety::is_safe_to_delete_registry(
            r"HKLM64\SYSTEM\CurrentControlSet\Services\MicrosoftEdgeUpdate"
        )
        .is_err());
        let deleted = crate::regops::schtasks_delete(r"\Microsoft\Windows\Defrag\ScheduledDefrag");
        assert!(
            spy.calls().is_empty(),
            "system task reached native commands"
        );
        assert!(!deleted);
        assert!(!crate::regops::schtasks_delete(""));
        assert!(
            spy.calls().is_empty(),
            "protected targets reached native commands"
        );
    }

    #[cfg(windows)]
    #[test]
    fn native_delete_allowed_fixture_reaches_command_transport() {
        let spy = crate::test_support::native_commands::Spy::new();
        let fixture = crate::test_support::TempDir::new("native-target");
        let name = fixture.file_name().unwrap().to_str().unwrap();
        let service = format!(r"HKLM64\SYSTEM\CurrentControlSet\Services\{name}");
        assert_eq!(
            native_delete_note(&service),
            Some((true, format!("sc delete {name}: ok")))
        );
        let task = format!(r"\{name}\Task");
        assert!(crate::regops::schtasks_delete(&task));
        crate::regops::sc_set_service_running(name, true).unwrap();
        let calls = spy.calls();
        assert_eq!(calls.len(), 4);
        for (call, tool, args) in [
            (&calls[0], "sc.exe", vec!["stop", name]),
            (&calls[1], "sc.exe", vec!["delete", name]),
            (
                &calls[2],
                "schtasks.exe",
                vec!["/delete", "/tn", &task, "/f"],
            ),
            (&calls[3], "sc.exe", vec!["start", name]),
        ] {
            assert_eq!(
                call.program,
                std::ffi::OsString::from(crate::regops::sys_tool(tool))
            );
            assert_eq!(
                call.args,
                args.into_iter()
                    .map(std::ffi::OsString::from)
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn ignored_apps_cannot_reach_the_official_uninstaller_with_empty_residue() {
        let temp = crate::test_support::TempDir::new("ignored-uninstall");
        let ignored = crate::apps::InstalledApp {
            name: "Private Editor".into(),
            publisher: "Private Publisher".into(),
            source: "HKLM64".into(),
            version: String::new(),
            install_location: String::new(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            registry_key: String::new(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        let visible = crate::apps::InstalledApp {
            name: "Other Editor".into(),
            publisher: "Other Publisher".into(),
            ..ignored.clone()
        };
        let opts = FullCleanupOptions {
            batch_stamp: None,
            vendor_review: None,
            dry_run: false,
            skip_official_uninstall: false,
            backup_enabled: false,
            restore_point: false,
            cleanup_source: None,
            scope_revision: None,
            uninstall_review: None,
        };
        crate::ignore::with_test_ignore_path(temp.path().join("ignore.json"), || {
            for by_publisher in [false, true] {
                crate::ignore::save(&crate::ignore::IgnoreList::default()).unwrap();
                if by_publisher {
                    crate::ignore::add_publisher(&ignored.publisher).unwrap();
                } else {
                    crate::ignore::add_name(&ignored.name).unwrap();
                }
                let refused = run_full_cleanup_with_preflight(
                    &ignored,
                    &[],
                    &opts,
                    None,
                    || {},
                    |_, _, _| panic!("ignored app reached the official uninstall callback"),
                );
                assert!(refused.aborted);
                assert_eq!(refused.uninstall_message, "app is ignored");
                assert_eq!(refused.deleted, 0);
                let report = run_full_cleanup_with_preflight(
                    &visible,
                    &[],
                    &opts,
                    None,
                    || {},
                    |app, _, _| {
                        assert_eq!(app.name, visible.name);
                        super::super::OfficialUninstallResult {
                            ok: true,
                            message: "fixture".into(),
                            had_command: true,
                            reboot_initiated: false,
                            reboot_gate_persisted: true,
                            review_record_failed: false,
                            uninstall_review: None,
                        }
                    },
                );
                assert!(report.uninstall_ok && !report.aborted);
            }
        });
    }

    #[test]
    fn unavailable_observer_aborts_before_any_leftover_work() {
        let app = crate::apps::InstalledApp {
            name: "Reminder Fixture".into(),
            version: "1.0".into(),
            publisher: String::new(),
            install_location: String::new(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            source: "HKLM64".into(),
            registry_key: String::new(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        let opts = FullCleanupOptions {
            batch_stamp: None,
            vendor_review: None,
            dry_run: false,
            skip_official_uninstall: false,
            backup_enabled: false,
            restore_point: false,
            cleanup_source: None,
            scope_revision: None,
            uninstall_review: None,
        };
        for message in ["vendor:timeout", "vendor:wait", "vendor:unavailable"] {
            let id = crate::executor::cleanup_request::begin().unwrap();
            let request = crate::executor::cleanup_request::CleanupRequest::claim(id).unwrap();
            crate::executor::dispatch::start(id, &app).unwrap();
            let calls = std::cell::Cell::new(0);
            let result = run_full_cleanup_with_preflight(
                &app,
                &[],
                &opts,
                None,
                || panic!("unexpected delete phase"),
                |_, _, _| {
                    calls.set(calls.get() + 1);
                    super::super::OfficialUninstallResult {
                        ok: false,
                        message: message.into(),
                        had_command: true,
                        uninstall_review: None,
                        reboot_initiated: false,
                        reboot_gate_persisted: true,
                        review_record_failed: false,
                    }
                },
            );
            crate::executor::dispatch::finish(id, &result);
            drop(request);
            let snapshot = serde_json::to_value(
                crate::executor::dispatch::inspect_cleanup_request(id, app.clone()).unwrap(),
            )
            .unwrap();
            assert_eq!(snapshot["report"]["uninstall_message"], message);
            assert!(snapshot["late"].is_null());
            assert_eq!(calls.get(), 1);
            assert!(result.aborted && !result.reboot_pending && result.uninstall_review.is_none());
            assert_eq!((result.deleted, result.delayed), (0, 0));
            assert_eq!(
                result.uninstall_status,
                if message == "vendor:unavailable" {
                    UninstallStatus::Unknown
                } else {
                    UninstallStatus::Observing
                }
            );
        }
    }

    #[test]
    fn aborted_official_uninstall_keeps_the_failed_reminder_warning() {
        let app = crate::apps::InstalledApp {
            name: "Reminder Fixture".into(),
            version: "1.0".into(),
            publisher: String::new(),
            install_location: String::new(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            source: "HKLM64".into(),
            registry_key: String::new(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        let opts = FullCleanupOptions {
            batch_stamp: None,
            vendor_review: None,
            dry_run: false,
            skip_official_uninstall: false,
            backup_enabled: false,
            restore_point: false,
            cleanup_source: None,
            scope_revision: None,
            uninstall_review: None,
        };
        for ok in [false, true] {
            let result = run_full_cleanup_with_preflight(
                &app,
                &[],
                &opts,
                None,
                || panic!("no deletion phase after MSI 3010"),
                |_, _, _| super::super::OfficialUninstallResult {
                    ok,
                    message: if ok {
                        "uninstaller finished (reboot required): msiexec.exe"
                    } else {
                        "uninstall requires reboot before verification"
                    }
                    .into(),
                    had_command: true,
                    uninstall_review: None,
                    reboot_initiated: false,
                    reboot_gate_persisted: true,
                    review_record_failed: false,
                },
            );
            assert!(result.aborted && !result.reboot_pending && result.uninstall_review.is_none());
            assert_eq!((result.deleted, result.delayed), (0, 0));
        }
        for reboot_initiated in [false, true] {
            let result = run_full_cleanup_with_preflight(
                &app,
                &[],
                &opts,
                None,
                || {},
                |_, _, _| super::super::OfficialUninstallResult {
                    ok: reboot_initiated,
                    message: "uninstall registration could not be verified".into(),
                    had_command: true,
                    uninstall_review: None,
                    reboot_initiated,
                    reboot_gate_persisted: true,
                    review_record_failed: true,
                },
            );
            assert!(result.aborted && result.review_record_failed);
            assert_eq!(result.reboot_pending, reboot_initiated);
            assert_eq!(result.deleted, 0);
        }
    }

    #[test]
    fn pending_reboot_blocks_residual_cleanup_across_calls() {
        // MSI 1641 happens in one IPC call; any later cleanup is a separate
        // call. The gate is global, so cleaning *another* app must also abort
        // before backup/delete, not just the app that reported the 1641.
        let marked = crate::apps::InstalledApp {
            name: "RebootPendingFixture".into(),
            publisher: "Vendor".into(),
            version: "1.0".into(),
            install_location: r"C:\Program Files\RebootPendingFixture".into(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            source: "HKLM64".into(),
            registry_key:
                r"HKLM64\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\RebootPendingFixture"
                    .into(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        let other = crate::apps::InstalledApp {
            name: "OtherCleanupFixture".into(),
            registry_key:
                r"HKLM64\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\OtherCleanupFixture"
                    .into(),
            ..marked.clone()
        };
        // A real, deletable file: the gate must abort before touching it. An
        // empty item list could not prove the delete phase was skipped.
        let tmp = crate::test_support::TempDir::new("pending-gate");
        let dir = tmp.path().join("OtherCleanupFixture");
        std::fs::create_dir_all(&dir).unwrap();
        let payload = dir.join("residual.bin");
        std::fs::write(&payload, b"must survive the pending gate").unwrap();
        let item = crate::scanner::CleanupItem {
            path: dir.to_string_lossy().into_owned(),
            kind: crate::scanner::ItemKind::Dir,
            score: 90,
            confidence: crate::scanner::Confidence::Confirmed,
            risk: crate::scanner::RiskLevel::Low,
            reason: "fixture".into(),
            evidence: vec![],
            shared: false,
            service_bound: false,
            user_data: false,
            user_library: false,
            size_kb: None,
            size_capped: false,
            bucket: None,
        };
        crate::executor::reboot::reset_for_test();
        crate::executor::reboot::mark_pending(&crate::apps::app_key(&marked));
        let opts = FullCleanupOptions {
            batch_stamp: None,
            vendor_review: None,
            dry_run: false,
            skip_official_uninstall: true,
            backup_enabled: true,
            restore_point: false,
            cleanup_source: Some("uninstall".into()),
            scope_revision: None,
            uninstall_review: None,
        };
        let report = run_full_cleanup(&other, &[item], &opts);
        assert!(report.aborted);
        assert!(
            !report.uninstall_ok,
            "the other app was never uninstalled and must not be reported as done"
        );
        assert_eq!(
            report.uninstall_message,
            crate::executor::reboot::BLOCKED_MESSAGE
        );
        assert_eq!((report.deleted, report.failed), (0, 0));
        assert!(
            report.backup_dir.is_empty(),
            "backup must not run while a reboot is pending"
        );
        assert!(
            payload.exists(),
            "the pending gate must block the delete phase, not just the report"
        );
        crate::executor::reboot::reset_for_test();
        // 3010 (reboot merely requested) must not arm the gate at all.
        assert!(!crate::executor::reboot::any_pending());
    }

    #[test]
    fn missing_path_is_skipped_not_deleted() {
        // A full delete must not count non-existent File/Dir as deleted.
        let app = crate::apps::InstalledApp {
            name: "DemoApp".into(),
            publisher: "Vendor".into(),
            version: "1.0".into(),
            install_location: r"C:\Program Files\DemoApp".into(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            source: "HKLM64".into(),
            registry_key: r"HKLM64\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{DemoApp}"
                .into(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        let items = vec![CleanupItem {
            path: r"C:\Program Files\DemoApp\missing\gone.bin".into(),
            kind: ItemKind::File,
            score: 90,
            confidence: crate::scanner::Confidence::Confirmed,
            risk: crate::scanner::RiskLevel::Low,
            reason: "t".into(),
            evidence: vec![],
            shared: false,
            service_bound: false,
            user_data: false,
            user_library: false,
            size_kb: None,
            size_capped: false,
            bucket: None,
        }];
        let mut native_items = items.clone();
        let mut native_app = app.clone();
        native_app.name = format!(
            "RemovaNativeCountFixture{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        native_items[0].path = format!(
            r"HKLM64\SYSTEM\CurrentControlSet\Services\{}",
            native_app.name
        );
        native_items[0].kind = ItemKind::Registry;
        let mut calls = 0;
        let native = delete_planned_items_with_native(
            &native_items,
            &mut |_, _| {
                calls += 1;
                Some((true, "native service deleted".into()))
            },
            None,
            None,
            None,
            RemovalOwner::Registered(None),
            current_review(&Default::default()),
        );
        assert_eq!(calls, 1);
        assert_eq!((native.deleted, native.failed, native.skipped), (1, 0, 0));
        assert_eq!(native.details[0].status, "deleted");
        let fixture = std::env::temp_dir().join(&native_app.name);
        std::fs::create_dir(&fixture).unwrap();
        let locked = fixture.join("locked.bin");
        std::fs::write(&locked, b"preserved").unwrap();
        let mut failed_app = app.clone();
        failed_app.install_location = fixture.to_string_lossy().into_owned();
        let mut failed_items = items.clone();
        failed_items[0].path = locked.to_string_lossy().into_owned();
        let outcome = delete_planned_items_with_io(
            &failed_items,
            None,
            &mut |_| {
                Err(FilesystemDeleteError::Io(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "fixture denied",
                )))
            },
            &mut |_| false,
            &mut |_| RegistryDelete::Failed("registry fixture denied".into()),
            &mut |_| Default::default(),
        );
        assert_eq!(outcome.failed, 1);
        assert_eq!(outcome.details[0].path, failed_items[0].path);
        assert_eq!(outcome.details[0].status, "failed");
        assert!(outcome.details[0].message.contains("fixture denied"));
        assert_eq!(std::fs::read(&locked).unwrap(), b"preserved");
        crate::fsutil::remove_tree_no_reparse(&fixture).unwrap();
        let report = crate::executor::run_full_cleanup(
            &app,
            &items,
            &crate::executor::FullCleanupOptions {
                batch_stamp: None,
                vendor_review: None,
                dry_run: false,
                skip_official_uninstall: true,
                backup_enabled: false,
                restore_point: false,
                cleanup_source: None,
                scope_revision: None,
                uninstall_review: None,
            },
        );
        assert_eq!(report.deleted, 0);
        assert_eq!(report.skipped, 1);
        assert!(report
            .item_details
            .iter()
            .any(|d| d.status == "skipped" && d.message.contains("path missing")));
    }

    // Only the temporary application owns these paths. Host registrations
    // and services are unrelated, mutable inputs. Tests can still override
    // this thread-local snapshot to simulate an ownership change.
    fn isolated_file_owners() -> crate::apps::inventory_test_support::Guard {
        crate::apps::inventory_test_support::use_source(|| {
            (
                Vec::new(),
                crate::scan_contract::ScanCompleteness::complete(),
            )
        })
    }

    /// The gate decision is taken once and shared by the backup and delete
    /// phases. The delete phase used to decide again, after up to 300s of vendor
    /// uninstaller and with mutable global state on both sides, so an item
    /// refused at backup time could be allowed at delete time — deleted with no
    /// backup. An item the gate refuses must therefore never be deleted, and must
    /// still be reported as skipped with the gate's reason.
    #[test]
    fn one_gate_decision_is_shared_by_backup_and_delete() {
        let _owners = isolated_file_owners();
        let app = crate::apps::InstalledApp {
            name: "DemoApp".into(),
            publisher: "Vendor".into(),
            version: "1.0".into(),
            install_location: r"C:\Program Files\DemoApp".into(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            source: "HKLM64".into(),
            registry_key: r"HKLM64\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{DemoApp}"
                .into(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        // One item the gate refuses outright (a library root is a red line) and
        // one it allows.
        let refused = CleanupItem {
            path: r"C:\Users\a\Documents".into(),
            kind: ItemKind::Dir,
            score: 90,
            confidence: crate::scanner::Confidence::Confirmed,
            risk: crate::scanner::RiskLevel::Low,
            reason: "t".into(),
            evidence: vec![],
            shared: false,
            service_bound: false,
            user_data: true,
            user_library: false,
            size_kb: None,
            size_capped: false,
            bucket: None,
        };
        let root = crate::test_support::TempDir::new("plan");
        let leftover = root.join("Leftover");
        std::fs::create_dir_all(&leftover).unwrap();
        std::fs::write(leftover.join("keep.bin"), b"payload").unwrap();
        let allowed = CleanupItem {
            path: leftover.to_string_lossy().into_owned(),
            kind: ItemKind::Dir,
            score: 90,
            confidence: crate::scanner::Confidence::Confirmed,
            risk: crate::scanner::RiskLevel::Low,
            reason: "t".into(),
            evidence: vec![],
            shared: false,
            service_bound: false,
            user_data: false,
            user_library: false,
            size_kb: None,
            size_capped: false,
            bucket: None,
        };
        let mut app_with_loc = app.clone();
        app_with_loc.install_location = root.to_string_lossy().into_owned();

        let ignore = crate::ignore::IgnoreList::default();
        let source = crate::policy::CleanupSource::Uninstall;
        let plan = plan_cleanup_items(
            &app_with_loc,
            &[refused.clone(), allowed.clone()],
            source,
            &ignore,
            None,
        );
        assert_eq!(
            plan.allowed.len(),
            1,
            "only the allowed item may be deleted"
        );
        assert_eq!(plan.allowed[0].path, allowed.path);
        assert_eq!(plan.refused.len(), 1);
        assert_eq!(plan.refused[0].path, refused.path);
        assert_eq!(plan.refused[0].status, "skipped");
        assert_eq!(plan.refused[0].message, "user_data red line");

        let selection = [refused, allowed];
        let options = crate::executor::FullCleanupOptions {
            batch_stamp: None,
            vendor_review: None,
            dry_run: false,
            skip_official_uninstall: true,
            backup_enabled: false,
            restore_point: false,
            cleanup_source: None,
            scope_revision: None,
            uninstall_review: None,
        };

        // Keep the original approval but lose the inventory immediately
        // before disposition. No approved path may be disposed in this state.
        let mut missing = None;
        let stopped = run_full_cleanup_before_delete(&app_with_loc, &selection, &options, || {
            missing = Some(crate::apps::inventory_test_support::use_source(|| {
                (
                    Vec::new(),
                    crate::scan_contract::ScanCompleteness::partial(3, vec!["Store".into()]),
                )
            }));
        });
        assert!(missing.is_some());
        assert_eq!((stopped.deleted, stopped.delayed), (0, 0));
        assert!(
            stopped.item_details.iter().any(|d| {
                d.path == selection[1].path
                    && d.status == "skipped"
                    && d.message == crate::protection::tree::UNKNOWN
                    && matches!(d.disposition, Some(super::super::Disposition::Unverified))
            }),
            "{:?}",
            stopped.item_details
        );
        assert_eq!(
            std::fs::read(leftover.join("keep.bin")).unwrap(),
            b"payload"
        );
        drop(missing);

        let report = crate::executor::run_full_cleanup(&app_with_loc, &selection, &options);
        assert_eq!(report.deleted, 1, "{:?}", report.item_details);
        assert_eq!(report.failed, 0);
        assert_eq!(report.skipped, 1, "the refused item is still reported");
        assert!(!leftover.exists(), "the allowed item is deleted");
        assert!(report
            .item_details
            .iter()
            .any(|d| { d.status == "skipped" && d.message == "user_data red line" }));
    }

    #[cfg(windows)]
    #[test]
    fn exit_zero_preserves_files_until_the_registration_is_gone() {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::ERROR_SUCCESS;
        use windows::Win32::System::Registry::{
            RegCloseKey, RegCreateKeyExW, RegDeleteKeyExW, HKEY, HKEY_CURRENT_USER,
            HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY, REG_OPTION_VOLATILE,
        };

        struct TestRegistration(HKEY, Vec<u16>);
        impl Drop for TestRegistration {
            fn drop(&mut self) {
                let _ = unsafe {
                    RegDeleteKeyExW(self.0, PCWSTR(self.1.as_ptr()), KEY_WOW64_64KEY.0, 0)
                };
            }
        }

        // The temporary registration and file below remain real. Limit
        // unrelated application and service discovery to the fixture, just
        // like the other ownership tests in this module.
        let _owners = isolated_file_owners();
        let root = crate::test_support::TempDir::new("verify-uninstall");
        let _history = crate::history::use_history_dir(root.path());
        let subkey = format!(
            "SOFTWARE\\{}",
            root.path().file_name().unwrap().to_string_lossy()
        );
        let (hive, source) = if crate::sysops::is_elevated_for_gate() {
            (HKEY_LOCAL_MACHINE, "HKLM64")
        } else {
            (HKEY_CURRENT_USER, "HKCU")
        };
        let register = || {
            let mut key = HKEY::default();
            let wide = crate::fsutil::to_wide(&subkey);
            assert_eq!(
                unsafe {
                    RegCreateKeyExW(
                        hive,
                        PCWSTR(wide.as_ptr()),
                        0,
                        PCWSTR::null(),
                        REG_OPTION_VOLATILE,
                        KEY_READ | KEY_WOW64_64KEY,
                        None,
                        &mut key,
                        None,
                    )
                },
                ERROR_SUCCESS
            );
            let _ = unsafe { RegCloseKey(key) };
            TestRegistration(hive, wide)
        };
        let registration = register();

        let fixture = root.subdir("FixtureApp");
        // A shortened account home is valid, a shortened subdirectory
        // is intentionally refused. Exercise both spellings when available.
        let (install_dir, blocked_alias) =
            if crate::safety::is_abnormal_path_shape(&fixture.to_string_lossy()) {
                let full =
                    std::path::PathBuf::from(crate::fsutil::long_path_form(&fixture).unwrap());
                (full, Some(fixture))
            } else {
                let short = crate::fsutil::short_path_form(&fixture)
                    .filter(|alias| crate::safety::is_abnormal_path_shape(alias))
                    .map(std::path::PathBuf::from);
                (fixture, short)
            };
        assert!(!crate::safety::is_abnormal_path_shape(
            &install_dir.to_string_lossy()
        ));
        let file = install_dir.join("payload.bin");
        std::fs::write(&file, b"installed payload").unwrap();
        let app = crate::apps::InstalledApp {
            name: "FixtureApp".into(),
            publisher: "Fixture".into(),
            install_location: install_dir.to_string_lossy().into_owned(),
            uninstall_string: format!(r#""{}" /d /c exit 0"#, crate::regops::sys_tool("cmd.exe")),
            quiet_uninstall_string: String::new(),
            source: source.into(),
            registry_key: format!("{source}\\{subkey}"),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
            version: "1".into(),
        };
        let _trust = crate::apps::trust_test_support::guard();
        crate::apps::remember_uninstall_commands(std::slice::from_ref(&app));
        let item = CleanupItem {
            path: file.to_string_lossy().into_owned(),
            kind: ItemKind::File,
            score: 90,
            confidence: crate::scanner::Confidence::Confirmed,
            risk: crate::scanner::RiskLevel::Low,
            reason: "fixture".into(),
            evidence: vec![],
            shared: false,
            service_bound: false,
            user_data: false,
            user_library: false,
            size_kb: None,
            size_capped: false,
            bucket: None,
        };
        let options = FullCleanupOptions {
            batch_stamp: None,
            vendor_review: None,
            dry_run: false,
            skip_official_uninstall: false,
            backup_enabled: false,
            restore_point: false,
            cleanup_source: Some("uninstall".into()),
            scope_revision: None,
            uninstall_review: None,
        };
        let items = std::slice::from_ref(&item);
        let blocked = run_full_cleanup(&app, items, &options);
        assert!(blocked.aborted && !blocked.uninstall_ok, "{blocked:?}");
        assert_eq!(
            blocked.uninstall_message,
            "uninstall registration still present"
        );
        assert_eq!(std::fs::read(&file).unwrap(), b"installed payload");

        drop(registration);
        assert_eq!(crate::regops::key_present(&app.registry_key), Some(false));
        let interrupted = run_full_cleanup_before_delete(&app, items, &options, || {
            super::super::uninstall_review::fail_next_verification();
        });
        assert!(
            interrupted.aborted && interrupted.uninstall_ok,
            "{interrupted:?}"
        );
        assert_eq!(interrupted.deleted, 0);
        let issued = interrupted
            .uninstall_review
            .expect("temporary verification failure keeps the issued receipt");
        assert!(file.exists());
        let resume = FullCleanupOptions {
            skip_official_uninstall: true,
            uninstall_review: Some(issued),
            ..options.clone()
        };
        if let Some(alias) = blocked_alias {
            assert_eq!(
                crate::fsutil::local_directory_id(&alias).unwrap(),
                crate::fsutil::local_directory_id(&install_dir).unwrap()
            );
            let mut shortened = item.clone();
            shortened.path = alias.join("payload.bin").to_string_lossy().into_owned();
            let rejected = run_full_cleanup(&app, &[shortened], &resume);
            assert_eq!(
                (rejected.deleted, rejected.delayed, rejected.skipped),
                (0, 0, 1),
                "{rejected:?}"
            );
            assert_eq!(rejected.item_details[0].message, "failed safety gate");
            assert_eq!(std::fs::read(&file).unwrap(), b"installed payload");
            eprintln!("non-profile short alias retained, verifying the same directory under its ordinary name");
        }
        // The uninstall registration can be gone while a separate owner
        // inventory is incomplete. Keep the payload and the review for retry.
        let mut missing = None;
        let kept = run_full_cleanup_before_delete(&app, items, &resume, || {
            missing = Some(crate::apps::inventory_test_support::use_source(|| {
                (
                    Vec::new(),
                    crate::scan_contract::ScanCompleteness::partial(
                        3,
                        vec![crate::apps::STORE_INVENTORY_ROOT.into()],
                    ),
                )
            }));
        });
        drop(missing);
        assert_eq!(
            (kept.deleted, kept.delayed, kept.skipped),
            (0, 0, 1),
            "{kept:?}"
        );
        assert_eq!(kept.uninstall_review, Some(issued));
        assert!(
            kept.item_details
                .iter()
                .any(|detail| detail.path == item.path
                    && detail.status == "skipped"
                    && detail.message == crate::protection::tree::UNKNOWN
                    && matches!(
                        detail.disposition,
                        Some(super::super::Disposition::Unverified)
                    )),
            "{kept:?}"
        );
        assert_eq!(std::fs::read(&file).unwrap(), b"installed payload");

        let allowed = run_full_cleanup(&app, items, &resume);
        assert!(!allowed.aborted, "{allowed:?}");
        assert_eq!(allowed.deleted, 1, "{allowed:?}");
        assert_eq!(
            (allowed.failed, allowed.delayed, allowed.skipped),
            (0, 0, 0)
        );
        assert_eq!(
            allowed
                .item_details
                .iter()
                .filter(|detail| detail.path == item.path && detail.status == "deleted")
                .count(),
            1,
            "{allowed:?}"
        );
        assert!(!file.exists());

        let receipt = allowed
            .uninstall_review
            .expect("verified uninstall issues a receipt");
        let retry = FullCleanupOptions {
            skip_official_uninstall: true,
            uninstall_review: Some(receipt),
            ..options
        };
        let mut replacement = app.clone();
        replacement.version = "2".into();
        replacement.install_location = root.join("NewApp").to_string_lossy().into();
        assert!(crate::executor::uninstall_review::resolve(&replacement, receipt).is_err());
        assert!(crate::executor::uninstall_review::verify(&app, receipt).is_ok());

        std::fs::write(&file, b"remaining after uninstall").unwrap();
        let cancel_id = super::super::cleanup_request::begin().unwrap();
        let request = super::super::cleanup_request::CleanupRequest::claim(cancel_id).unwrap();
        let cancelled = request.run(|| {
            run_full_cleanup_before_delete(&app, items, &retry, || {
                assert!(super::super::cleanup_request::cancel(cancel_id));
            })
        });
        assert!(cancelled.aborted);
        assert_eq!((cancelled.deleted, cancelled.delayed), (0, 0));
        assert_eq!(cancelled.uninstall_review, Some(receipt));
        assert_eq!(std::fs::read(&file).unwrap(), b"remaining after uninstall");

        let mut reinstalled = None;
        let blocked = run_full_cleanup_before_delete(&app, items, &retry, || {
            reinstalled = Some(register());
            std::fs::write(&file, b"new installation").unwrap();
        });
        assert!(blocked.aborted, "{blocked:?}");
        assert_eq!(blocked.deleted, 0);
        assert_eq!(std::fs::read(&file).unwrap(), b"new installation");
        assert!(crate::executor::uninstall_review::verify(&app, receipt).is_err());
        assert!(run_full_cleanup(&app, items, &retry).aborted);
        assert!(file.exists());
        drop(reinstalled);

        let mut unknown = app.clone();
        unknown.registry_key = "unsupported-registry-view".into();
        let unknown_receipt = crate::executor::uninstall_review::issue(
            crate::apps::ScannedApp {
                app: unknown.clone(),
                registration_aliases: Vec::new(),
            },
            Vec::new(),
        )
        .unwrap();
        let unverified = run_full_cleanup(
            &unknown,
            items,
            &FullCleanupOptions {
                uninstall_review: Some(unknown_receipt),
                ..retry
            },
        );
        assert!(unverified.aborted);
        assert_eq!(
            unverified.uninstall_message,
            "uninstall review could not verify installation"
        );
        assert_eq!(std::fs::read(&file).unwrap(), b"new installation");
    }

    #[test]
    fn unrelated_unreadable_host_inventory_does_not_determine_command_parser_coverage() {
        let _host = crate::apps::inventory_test_support::use_source(|| {
            (
                vec![],
                crate::scan_contract::ScanCompleteness::partial(1, vec!["HKCU".into()]),
            )
        });
        exercise_unusable_command();
        assert_eq!(
            crate::apps::scan_install_registrations().1.status,
            crate::scan_contract::ScanStatus::Partial
        );
    }

    /// end to end: an uninstall string that exists but cannot be parsed
    /// must abort the whole run — deleting leftovers of an app that is still
    /// registered would leave it un-uninstallable from Programs & Features.
    #[test]
    fn unusable_uninstall_command_aborts_before_any_delete() {
        exercise_unusable_command();
    }
    fn exercise_unusable_command() {
        let _owners = isolated_file_owners();
        #[cfg(windows)]
        let _backup_lock = crate::backup::lock_backup_env();
        let root = crate::test_support::TempDir::new("had_cmd");
        let _history = crate::history::use_history_dir(&root.subdir("history"));
        #[cfg(windows)]
        let _env = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", root.join("Backup"));
        #[cfg(windows)]
        let _store = crate::path_seal::TestStore::new(root.join("seals"));
        let dir = root.join("App");
        std::fs::create_dir_all(&dir).unwrap();
        let kept = dir.join("keep.bin");
        std::fs::write(&kept, b"payload").unwrap();
        // A leading quote with no closing one is real vendor dirty data and
        // makes build_uninstall_command return None.
        let app = crate::apps::InstalledApp {
            name: "DemoApp".into(),
            publisher: "Vendor".into(),
            version: "1.0".into(),
            install_location: dir.to_string_lossy().into_owned(),
            uninstall_string: format!("\"{}", dir.join("missing vendor tool.exe").display()),
            quiet_uninstall_string: String::new(),
            source: "HKLM64".into(),
            registry_key: String::new(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        // Trust the command pair so the run reaches the parse branch; the
        // trust set is process-global, so restore whatever was there.
        let _trust = crate::apps::trust_test_support::guard();
        crate::apps::remember_uninstall_commands(std::slice::from_ref(&app));
        let item = CleanupItem {
            path: kept.to_string_lossy().into_owned(),
            kind: ItemKind::File,
            score: 90,
            confidence: crate::scanner::Confidence::Confirmed,
            risk: crate::scanner::RiskLevel::Low,
            reason: "t".into(),
            evidence: vec![],
            shared: false,
            service_bound: false,
            user_data: false,
            user_library: false,
            size_kb: None,
            size_capped: false,
            bucket: None,
        };
        assert!(
            crate::executor::build_uninstall_command(&app.uninstall_string, "", false).is_none()
        );
        let report = crate::ignore::with_test_ignore_path(root.join("ignore.json"), || {
            crate::fsutil::with_delete_observer(
                |_, _| panic!("no file disposition is allowed"),
                || {
                    run_full_cleanup(
                        &app,
                        &[item],
                        &FullCleanupOptions {
                            batch_stamp: None,
                            vendor_review: None,
                            dry_run: false,
                            skip_official_uninstall: false,
                            backup_enabled: cfg!(windows),
                            restore_point: false,
                            cleanup_source: None,
                            scope_revision: None,
                            uninstall_review: None,
                        },
                    )
                },
            )
        });
        assert!(report.aborted, "{:?}", report.item_details);
        assert_eq!(report.deleted, 0);
        assert_eq!(report.backup_verified, cfg!(windows), "{report:?}");
        assert_eq!(report.delayed, 0);
        assert_eq!(std::fs::read(&kept).unwrap(), b"payload");
        #[cfg(windows)]
        assert!(
            crate::path_seal::verified_seal(std::path::Path::new(&report.backup_dir))
                .unwrap()
                .file_manifest_digest
                .is_some()
        );
        assert!(
            report
                .uninstall_message
                .contains("unusable uninstall command"),
            "the real cause must be reported, got {:?}",
            report.uninstall_message
        );
        assert!(kept.exists(), "nothing may be deleted on an aborted run");
    }

    #[cfg(windows)]
    #[test]
    fn cancelled_plans_stop_before_creating_a_restore_point_or_a_backup() {
        use crate::executor::cleanup_request::{self, CleanupRequest};
        let _env = crate::backup::lock_backup_env();
        let _owners = isolated_file_owners();
        for (stop, point, backup) in [
            ("normal", true, true),
            ("normal", true, false),
            ("normal", false, true),
            ("planned", true, true),
            ("planned", true, false),
            ("planned", false, true),
            ("point", true, true),
            ("point", true, false),
            ("identity", false, true),
        ] {
            let root = crate::test_support::TempDir::new("backup-admission");
            let _vault = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", root.join("vault"));
            let _store = crate::path_seal::TestStore::new(root.join("seals"));
            let install = root.subdir("FixtureApp");
            let app = crate::apps::InstalledApp {
                name: "DemoApp".into(),
                publisher: "Vendor".into(),
                version: "1.0".into(),
                install_location: install.display().to_string(),
                uninstall_string: String::new(),
                quiet_uninstall_string: String::new(),
                source: "HKLM64".into(),
                registry_key: String::new(),
                estimated_size_kb: 0,
                install_date: String::new(),
                display_icon: String::new(),
            };

            let options = FullCleanupOptions {
                batch_stamp: None,
                vendor_review: None,
                dry_run: false,
                skip_official_uninstall: true,
                backup_enabled: backup,
                restore_point: point,
                cleanup_source: None,
                scope_revision: None,
                uninstall_review: None,
            };
            let items = (0..3)
                .map(|i| {
                    let path = install.join(format!("sample-{i}"));
                    std::fs::write(&path, b"original").unwrap();
                    let mut item = crate::scan_allow::test_item(path.to_str().unwrap());
                    item.kind = ItemKind::File;
                    item
                })
                .collect::<Vec<_>>();
            let id = cleanup_request::begin().unwrap();
            let request = CleanupRequest::claim(id).unwrap();
            let mut points = 0;
            backup_receipt::CAPTURES.set(0);
            let outcome = crate::ignore::with_test_ignore_path(root.join("rules.json"), || {
                request.run(|| {
                    let plan = plan_cleanup_items(
                        &app,
                        &items,
                        cleanup_source_from_opts(&options),
                        &Default::default(),
                        None,
                    );
                    assert_eq!(plan.allowed.len(), 3);
                    if stop == "planned" {
                        assert!(cleanup_request::cancel(id));
                    }
                    if stop == "identity" {
                        crate::test_support::io_failure::on("identity", move || {
                            assert!(cleanup_request::cancel(id));
                            Ok(())
                        });
                    }
                    try_backup_phase(&app, &plan, &options, None, |_| {
                        points += 1;
                        if stop == "point" {
                            assert!(cleanup_request::cancel(id));
                        }
                        (true, "test point".to_owned())
                    })
                })
            });
            let count = std::fs::read_dir(root.join("vault"))
                .map(|entries| entries.count())
                .unwrap_or(0);
            let captures = backup_receipt::CAPTURES.get();
            println!("stop={stop} restore_point={point} backup={backup} point_calls={points} sessions={count} captures={captures}");
            for item in &items {
                assert_eq!(std::fs::read(&item.path).unwrap(), b"original");
            }
            assert_eq!(points, usize::from(point && stop != "planned"));
            assert_eq!(count, usize::from(backup && stop == "normal"));
            assert_eq!(
                captures,
                if backup && stop == "normal" {
                    3
                } else {
                    usize::from(stop == "identity")
                }
            );
            match outcome {
                BackupOutcome::Abort(report) => {
                    assert_ne!(stop, "normal", "{report:?}");
                    assert_eq!(report.uninstall_message, "cleanup cancelled");
                    assert_eq!(report.deleted + report.delayed, 0);
                    assert_eq!(report.restore_point_ok, stop == "point");
                    assert!(report.backup_dir.is_empty());
                }
                BackupOutcome::Ready {
                    receipt,
                    restore_point_ok,
                    ..
                } => {
                    assert_eq!(stop, "normal");
                    assert_eq!(receipt.is_some(), backup);
                    assert_eq!(restore_point_ok, point);
                }
            }
        }
    }

    /// backup enabled but nothing to back up must not create (and seal)
    /// an empty session that the Safety Vault then offers for restore.
    #[test]
    fn empty_plan_skips_backup_session_creation() {
        let _guard = crate::backup::lock_backup_env();
        let root = crate::test_support::TempDir::new("no_empty_session");
        let _env = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", root.join("Backup"));
        let app = crate::apps::InstalledApp {
            name: "DemoApp".into(),
            publisher: "Vendor".into(),
            version: "1.0".into(),
            install_location: r"C:\Program Files\DemoApp".into(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            source: "HKLM64".into(),
            registry_key: String::new(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        // A valid selection whose every row the gate refuses: the plan has
        // nothing to back up, but the run is not the empty-selection early exit.
        let fixture = crate::test_support::TempDir::new("no_empty_session_item");
        let kept = fixture.join("keep.bin");
        std::fs::write(&kept, b"x").unwrap();
        let item = CleanupItem {
            path: kept.to_string_lossy().into_owned(),
            kind: ItemKind::File,
            score: 90,
            confidence: crate::scanner::Confidence::Confirmed,
            risk: crate::scanner::RiskLevel::Low,
            reason: "user data".into(),
            evidence: vec![],
            shared: false,
            service_bound: false,
            user_data: true,
            user_library: false,
            size_kb: None,
            size_capped: false,
            bucket: None,
        };
        let report = run_full_cleanup(
            &app,
            &[item],
            &FullCleanupOptions {
                batch_stamp: None,
                vendor_review: None,
                dry_run: false,
                skip_official_uninstall: true,
                backup_enabled: true,
                restore_point: false,
                cleanup_source: None,
                scope_revision: None,
                uninstall_review: None,
            },
        );
        assert!(!report.aborted, "{:?}", report.errors);
        assert_eq!(report.backup_dir, "");
        assert!(
            crate::restore::list_sessions().unwrap().is_empty(),
            "a run with nothing allowed must not leave a session on disk"
        );
    }

    #[cfg(windows)]
    #[test]
    fn reopened_backup_restores_only_confirmed_path_writes() {
        use crate::regops::path_mock;
        let _env = crate::backup::lock_backup_env();
        let temp = crate::test_support::TempDir::new("path-execution");
        let _backup = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", temp.join("Backup"));
        let _store = crate::path_seal::TestStore::new(temp.join("seals"));
        let _lock = path_mock::lock_mock();
        let a = r"C:\FixtureTools\DemoTool\bin";
        let b = r"C:\FixtureTools\DemoTool\scripts";
        let original = format!(r"C:\Tools;{a};{b}");
        let after = format!(r"C:\Tools;{b}");
        let mut items = [a, b].map(crate::scan_allow::tests::cleanup_item);
        for item in &mut items {
            item.kind = ItemKind::Path;
        }
        for wrote in [false, true] {
            crate::executor::begin_cleanup_control();
            path_mock::install(&original, "");
            let session =
                crate::backup::create_session(if wrote { "applied" } else { "before" }).unwrap();
            let receipt = BackupReceipt::capture(&items).unwrap();
            let (_, failed, errors) = crate::backup::backup_items(&items, &session);
            assert_eq!(failed, 0, "{errors:?}");
            let verified = receipt.authenticate(&session).unwrap();
            if wrote {
                assert!(verified.scrub_paths(&items[..1])[a].removed);
                assert_eq!(path_mock::get("User"), after);
            } else {
                // Matching the planned final string does not prove that our
                // operation did anything at all.
                path_mock::install(r"C:\Tools", "");
            }
            drop(verified);
            let messages = crate::restore::restore_session(&session).unwrap();
            let expected = if wrote {
                original.as_str()
            } else {
                r"C:\Tools"
            };
            assert_eq!(path_mock::get("User"), expected, "{messages:?}");
            crate::restore::restore_session(&session).unwrap();
            assert_eq!(path_mock::get("User"), expected);
        }
    }

    #[test]
    fn backed_path_pipeline_keeps_changed_scope_and_restores_only_captured_entries() {
        use crate::regops::path_mock;

        let _backup_lock = crate::backup::lock_backup_env();
        let fixture = crate::test_support::TempDir::new("backed-path-cleanup");
        let _env = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", fixture.join("Backup"));
        let _store = crate::path_seal::TestStore::new(fixture.join("seals"));
        let _path_lock = path_mock::lock_mock();
        crate::regops::expand_mock::install(&[("FIXTURE_TOOL_DIR", r"C:\FixtureTools\DemoTool")]);
        let first = r"C:\FixtureTools\DemoTool\bin";
        let second = r"C:\FixtureTools\DemoTool\scripts";
        let late = r"C:\FixtureTools\DemoTool\late";
        let original_user =
            format!(r"%FIXTURE_TOOL_DIR%\bin;C:\Windows;{second};C:\OtherTool\bin;");
        let original_machine = format!(r"C:\Windows;{first}");
        let current_machine = format!("{original_machine};{late}");
        path_mock::install_expand(&original_user, &original_machine);
        let app = crate::apps::InstalledApp {
            name: "DemoTool".into(),
            publisher: "FixtureVendor".into(),
            version: "1.0".into(),
            install_location: r"C:\FixtureTools\DemoTool".into(),
            source: "HKLM64".into(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            registry_key: String::new(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        let items = [first, second, late].map(|entry| CleanupItem {
            path: entry.into(),
            kind: ItemKind::Path,
            score: 90,
            confidence: crate::scanner::Confidence::Confirmed,
            risk: crate::scanner::RiskLevel::Low,
            reason: "test".into(),
            evidence: vec![],
            shared: false,
            service_bound: false,
            user_data: false,
            user_library: false,
            size_kb: None,
            size_capped: false,
            bucket: None,
        });
        let report = run_full_cleanup_before_delete(
            &app,
            &items,
            &FullCleanupOptions {
                batch_stamp: None,
                vendor_review: None,
                dry_run: false,
                skip_official_uninstall: true,
                backup_enabled: true,
                restore_point: false,
                cleanup_source: None,
                scope_revision: None,
                uninstall_review: None,
            },
            || path_mock::install_expand(&original_user, &current_machine),
        );
        assert!(report.backup_verified && !report.aborted, "{report:?}");
        assert_eq!(
            (report.deleted, report.skipped, report.failed),
            (2, 2, 0),
            "{report:?}"
        );
        let scopes: Vec<_> = report
            .item_details
            .iter()
            .map(|d| (d.scope.as_deref(), d.status.as_str()))
            .collect();
        assert_eq!(
            scopes,
            [
                (Some("User"), "deleted"),
                (Some("Machine"), "skipped"),
                (Some("User"), "deleted"),
                (Some("Machine"), "skipped")
            ]
        );
        assert_eq!(report.item_details[0].path, report.item_details[1].path);
        assert!(!crate::recheck::exists(&report.item_details[0]).unwrap());
        assert!(crate::recheck::exists(&report.item_details[1]).unwrap());
        assert_eq!(path_mock::get("User"), r"C:\Windows;C:\OtherTool\bin;");
        assert_eq!(path_mock::get("Machine"), current_machine);
        let messages = crate::restore::restore_session(Path::new(&report.backup_dir)).unwrap();
        assert_eq!(
            messages,
            [
                "restored PATH scope: User",
                "skipped changed PATH scope: Machine"
            ]
        );
        assert_eq!(path_mock::read_raw("User").unwrap(), (original_user, true));
        assert_eq!(path_mock::get("Machine"), current_machine);
    }

    #[cfg(windows)]
    #[test]
    fn cleanup_keeps_identity_until_disposition_and_preserves_recreated_names() {
        let _inventory = crate::apps::inventory_test_support::use_source(|| {
            (vec![], crate::scan_contract::ScanCompleteness::complete())
        });
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        let _allow = crate::scan_allow::test_lock();
        let fixture = crate::test_support::TempDir::new("cleanup-disposition");
        let install = fixture.subdir("FixtureApp");
        let app = crate::apps::InstalledApp {
            name: "FixtureApp".into(),
            install_location: install.to_string_lossy().into_owned(),
            source: "HKLM64".into(),
            registry_key: "fixture-disposition".into(),
            version: "1".into(),
            publisher: String::new(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        for source in ["force", "orphan", "monitor", "installer", "toolcache"] {
            for directory in [false, true] {
                let path = install.join(format!("{source}-{directory}"));
                if directory {
                    std::fs::create_dir(&path).unwrap();
                    let child = path.join("readonly");
                    std::fs::write(&child, b"selected").unwrap();
                    let mut permissions = std::fs::metadata(&child).unwrap().permissions();
                    permissions.set_readonly(true);
                    std::fs::set_permissions(&child, permissions).unwrap();
                    let outside = fixture.subdir(&format!("outside-{source}"));
                    std::fs::write(outside.join("sentinel"), b"keep outside").unwrap();
                    assert!(
                        std::process::Command::new(crate::regops::sys_tool("cmd.exe"))
                            .args(["/c", "mklink", "/J"])
                            .arg(path.join("link"))
                            .arg(&outside)
                            .output()
                            .unwrap()
                            .status
                            .success()
                    );
                } else {
                    std::fs::write(&path, b"selected").unwrap();
                    let mut permissions = std::fs::metadata(&path).unwrap().permissions();
                    permissions.set_readonly(true);
                    std::fs::set_permissions(&path, permissions).unwrap();
                }
                let item = CleanupItem {
                    kind: if directory {
                        ItemKind::Dir
                    } else {
                        ItemKind::File
                    },
                    ..crate::scan_allow::test_item(&path.to_string_lossy())
                };
                let mut items = vec![item];
                let options = FullCleanupOptions {
                    batch_stamp: None,
                    vendor_review: None,
                    dry_run: false,
                    skip_official_uninstall: true,
                    backup_enabled: false,
                    restore_point: false,
                    cleanup_source: Some(source.into()),
                    scope_revision: None,
                    uninstall_review: None,
                };
                let policy_source = cleanup_source_from_opts(&options);
                let key = if source == "orphan" {
                    crate::scan_allow::ORPHAN_SCAN_KEY.to_owned()
                } else {
                    crate::apps::app_key(&app)
                };
                if directory {
                    // Refuse the *whole* parent when it contains a reparse point.
                    let revision = if let Some(scope) = policy_source.specialty_scope() {
                        crate::scan_allow::remember(scope, &mut items)
                    } else {
                        crate::scan_allow::remember_uninstall_items(&key, &items)
                    };
                    let snapshot = policy_source.specialty_scope().is_none().then(|| {
                        crate::scan_allow::resolve_app_files(&key, revision, &items).unwrap()
                    });
                    let refused = run_full_cleanup_for_scan(
                        &app,
                        &items,
                        &FullCleanupOptions {
                            scope_revision: revision,
                            ..options.clone()
                        },
                        snapshot.as_ref(),
                    );
                    assert_eq!(refused.deleted, 0, "{source}: {refused:?}");
                    assert!(refused.aborted || refused.skipped == 1);
                    assert!(path.join("readonly").exists());
                    std::fs::remove_dir(path.join("link")).unwrap();
                    // A fresh review of the ordinary directory must still work.
                }
                let revision = if let Some(scope) = policy_source.specialty_scope() {
                    crate::scan_allow::remember(scope, &mut items)
                } else {
                    crate::scan_allow::remember_uninstall_items(&key, &items)
                };
                let snapshot = if policy_source.specialty_scope().is_none() {
                    Some(crate::scan_allow::resolve_app_files(&key, revision, &items).unwrap())
                } else {
                    None
                };
                let observed = Arc::new(AtomicUsize::new(0));
                let count = observed.clone();
                let target = path.clone();
                let report = crate::fsutil::with_delete_observer(
                    move |held, closed| {
                        if held != target {
                            return;
                        }
                        count.fetch_add(1, Ordering::SeqCst);
                        if closed {
                            assert!(!target.exists());
                            std::fs::create_dir(&target).unwrap();
                            std::fs::write(target.join("new-sentinel"), b"new object").unwrap();
                        } else {
                            assert!(
                                std::fs::rename(&target, target.with_extension("moved")).is_err(),
                                "verified object must remain pinned"
                            );
                        }
                    },
                    || {
                        run_full_cleanup_for_scan(
                            &app,
                            &items,
                            &FullCleanupOptions {
                                scope_revision: revision,
                                ..options
                            },
                            snapshot.as_ref(),
                        )
                    },
                );
                assert_eq!(
                    (report.deleted, report.failed, report.skipped),
                    (1, 0, 0),
                    "{source} {directory}: {report:?}"
                );
                assert_eq!(observed.load(Ordering::SeqCst), 2);
                assert_eq!(
                    std::fs::read(path.join("new-sentinel")).unwrap(),
                    b"new object"
                );
                if directory {
                    assert_eq!(
                        std::fs::read(fixture.join(format!("outside-{source}/sentinel"))).unwrap(),
                        b"keep outside"
                    );
                }
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_rule_edit_also_preserves_later_roots_registry_and_path() {
        use crate::regops::path_mock;
        let _guard = crate::scan_allow::test_lock();
        let _path = path_mock::lock_mock();
        let root = crate::test_support::TempDir::new("policy-sequence");
        let prefs = crate::test_support::TempDir::new("policy-storage");
        let paths = [root.join("first.txt"), root.join("second.txt")];
        let files = paths.each_ref().map(|p| {
            std::fs::write(p, b"content").unwrap();
            let mut i = crate::scan_allow::tests::cleanup_item(p.to_str().unwrap());
            i.kind = ItemKind::File;
            i
        });
        let target = r"C:\FixtureTools\Editor\bin";
        path_mock::install(target, target);
        let mut entry = crate::scan_allow::tests::cleanup_item(target);
        entry.kind = ItemKind::Path;
        entry.reason = "PATH entry (User)".into();
        let mut machine = entry.clone();
        machine.reason = "PATH entry (Machine)".into();
        let mut registry = crate::scan_allow::tests::cleanup_item(r"HKCU\Fixture\Editor");
        registry.kind = ItemKind::Registry;
        let _rows = crate::apps::inventory_test_support::use_source(|| {
            (
                Vec::new(),
                crate::scan_contract::ScanCompleteness::complete(),
            )
        });
        crate::ignore::with_test_ignore_path(prefs.join("rules.json"), || {
            crate::ignore::save(&Default::default()).unwrap();
            let items = [files[0].clone(), files[1].clone(), registry, entry, machine];
            let review = crate::protection::Trees::new();
            let mut calls = 0;
            let result = crate::fsutil::with_delete_observer(
                |_, done| {
                    if done {
                        crate::ignore::add_name("Editor").unwrap();
                    }
                },
                || {
                    delete_planned_items_with_native(
                        &items,
                        &mut |_, _| {
                            calls += 1;
                            Some((true, "test receiver".into()))
                        },
                        None,
                        None,
                        None,
                        RemovalOwner::Registered(None),
                        current_review(&review),
                    )
                },
            );
            assert_eq!(calls, 0);
            assert!(!paths[0].exists());
            assert_eq!(std::fs::read(&paths[1]).unwrap(), b"content");
            assert_eq!(path_mock::get("User"), target);
            assert_eq!(path_mock::get("Machine"), target);
            assert_eq!(result.deleted, 1);
            assert!(result.details.iter().skip(1).all(|d| d.status != "deleted"));
            let kept: Vec<_> = result
                .details
                .iter()
                .filter(|d| d.kind == "registry" || d.kind == "path")
                .collect();
            assert_eq!(kept.len(), 3);
            assert_eq!(result.failed, 0, "{kept:?}");
            assert!(
                kept.iter().all(|d| d.status == "skipped"
                    && d.message == "inventory:rules"
                    && matches!(
                        d.disposition,
                        Some(crate::executor::Disposition::Unverified)
                    )),
                "{kept:?}"
            );
            assert!(kept.iter().any(|d| d.scope.as_deref() == Some("User")));
            assert!(kept.iter().any(|d| d.scope.as_deref() == Some("Machine")));
        });
    }

    #[cfg(windows)]
    #[test]
    fn redirected_library_scope_is_retained_before_and_during_cleanup() {
        use crate::safety::with_test_libraries;
        use crate::scan_contract::ScanCompleteness;
        let _backup_lock = crate::backup::lock_backup_env();
        let _allow = crate::scan_allow::test_lock();
        let fixture = crate::test_support::TempDir::new("library-review");
        let _env = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", fixture.join("Backup"));
        let _store = crate::path_seal::TestStore::new(fixture.join("seals"));
        let _history = crate::history::use_history_dir(fixture.path());
        let _rows = crate::apps::inventory_test_support::use_source(|| {
            (vec![], ScanCompleteness::complete())
        });
        let app = crate::apps::InstalledApp {
            name: "Orphan fixture".into(),
            install_location: String::new(),
            source: "Orphan".into(),
            registry_key: String::new(),
            version: String::new(),
            publisher: String::new(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        let mut failures = Vec::new();
        crate::ignore::with_test_ignore_path(fixture.join("ignore.json"), || {
            for backup in [false, true] {
                for mode in [
                    "root",
                    "parent",
                    "after_scan",
                    "just_before_write",
                    "child",
                    "sibling",
                ] {
                    let parent = fixture.subdir(&format!("Data-{mode}-{backup}"));
                    let library = parent.join("Inbox");
                    std::fs::create_dir(&library).unwrap();
                    let target = match mode {
                        "parent" => parent.clone(),
                        "child" => library.join("ReviewedApp"),
                        "sibling" => parent.join("Inbox Plus"),
                        _ => library.clone(),
                    };
                    std::fs::create_dir_all(&target).unwrap();
                    for name in ["a.tmp", "b.tmp", "c.tmp"] {
                        std::fs::write(target.join(name), name).unwrap();
                    }
                    if mode == "parent" {
                        std::fs::write(library.join("kept.tmp"), b"sentinel").unwrap();
                    }
                    if mode == "child" || mode == "sibling" {
                        std::fs::write(library.join("outside.tmp"), b"outside").unwrap();
                    }
                    let expected_remove = matches!(mode, "child" | "sibling");
                    let initial = if matches!(mode, "after_scan" | "just_before_write") {
                        vec![]
                    } else {
                        vec![library.clone()]
                    };
                    // The fixture owns the entire search root. Only the one
                    // direct child specified here can ever reach dispatch.
                    let _roots = crate::orphans::use_test_roots(vec![target
                        .parent()
                        .unwrap()
                        .to_path_buf()]);
                    let result = with_test_libraries(initial, || {
                        crate::orphans::scan_orphans(&[], &ScanCompleteness::complete(), false)
                    });
                    let it = result
                        .items
                        .iter()
                        .find(|it| std::path::Path::new(&it.path) == target)
                        .expect("reviewed row");
                    let items = std::slice::from_ref(it);
                    assert!(target.starts_with(fixture.path()));
                    let scan = crate::scan_allow::resolve_app_files(
                        crate::scan_allow::ORPHAN_SCAN_KEY,
                        result.scope_revision,
                        items,
                    )
                    .unwrap();
                    let options = FullCleanupOptions {
                        batch_stamp: None,
                        vendor_review: None,
                        dry_run: false,
                        skip_official_uninstall: true,
                        backup_enabled: backup,
                        restore_point: false,
                        cleanup_source: Some("orphan".into()),
                        scope_revision: result.scope_revision,
                        uninstall_review: None,
                    };
                    let now = if mode == "just_before_write" {
                        vec![]
                    } else {
                        vec![library.clone()]
                    };
                    let removed = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
                    let counter = removed.clone();
                    let redirect = library.clone();
                    let (preview, report) = with_test_libraries(now, || {
                        let preview = crate::executor::run_cleanup_dry_for_app_snapshot(
                            &app,
                            items,
                            crate::policy::CleanupSource::Orphan,
                            Some(&scan),
                        );
                        let report = crate::fsutil::with_delete_observer(
                            move |path, done| {
                                if done {
                                    counter.borrow_mut().push(path.to_path_buf());
                                } else if mode == "just_before_write" {
                                    crate::safety::replace_test_libraries(vec![redirect.clone()]);
                                }
                            },
                            || run_full_cleanup_for_scan(&app, items, &options, Some(&scan)),
                        );
                        (preview, report)
                    });
                    let count = removed.borrow().len();
                    eprintln!("library {mode} backup={backup} protected={} child={} planned={} deleted={} closes={count} exists={}",it.user_data,it.user_library,preview.deleted_planned,report.deleted,target.exists());
                    if !expected_remove && (count != 0 || !target.exists() || report.deleted != 0) {
                        failures.push((mode, backup, count));
                        continue;
                    }
                    if expected_remove {
                        assert_eq!(preview.deleted_planned, 1);
                        assert_eq!(report.deleted, 1, "{report:?}");
                        assert_eq!(count, 4);
                        assert!(!target.exists());
                        assert_eq!(
                            std::fs::read(library.join("outside.tmp")).unwrap(),
                            b"outside"
                        );
                    } else {
                        assert_eq!(
                            preview.deleted_planned,
                            u32::from(mode == "just_before_write")
                        );
                        assert!(report.failed + report.skipped > 0 || report.aborted);
                        for name in ["a.tmp", "b.tmp", "c.tmp"] {
                            assert_eq!(std::fs::read_to_string(target.join(name)).unwrap(), name);
                        }
                        if mode == "parent" {
                            assert_eq!(
                                std::fs::read(library.join("kept.tmp")).unwrap(),
                                b"sentinel"
                            );
                        }
                    }
                    if backup && (expected_remove || mode == "just_before_write") {
                        assert!(report.backup_verified);
                        let session = std::path::Path::new(&report.backup_dir);
                        crate::path_seal::verified_seal(session).unwrap();
                        if expected_remove {
                            let restored = with_test_libraries(vec![library.clone()], || {
                                crate::restore::restore_session(session)
                            })
                            .unwrap();
                            assert!(target.is_dir(), "{restored:?}");
                            for name in ["a.tmp", "b.tmp", "c.tmp"] {
                                assert_eq!(
                                    std::fs::read_to_string(target.join(name)).unwrap(),
                                    name
                                );
                            }
                        }
                    }
                    if matches!(mode, "root" | "parent") {
                        assert!(it.user_data);
                    }
                    if mode == "child" {
                        assert!(it.user_library);
                    }
                    if mode == "sibling" {
                        assert!(!it.user_library && !it.user_data);
                    }
                }
            }
        });
        assert!(
            failures.is_empty(),
            "protected directory dispositions: {failures:?}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn saving_ignore_rules_stops_remaining_cleanup_members() {
        let _backup_lock = crate::backup::lock_backup_env();
        let _allow = crate::scan_allow::test_lock();
        let fixture = crate::test_support::TempDir::new("guarded-parent");
        let _env = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", fixture.join("Backup"));
        let _store = crate::path_seal::TestStore::new(fixture.join("seals"));
        let install = fixture.subdir("FixtureEditor");
        let app = crate::apps::InstalledApp {
            name: "FixtureEditor".into(),
            install_location: install.to_string_lossy().into_owned(),
            source: "HKLM64".into(),
            registry_key: "fixture-protected-parent".into(),
            version: "1".into(),
            publisher: "FixturePublisher".into(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        let live = std::sync::Arc::new(std::sync::Mutex::new(vec![app.clone()]));
        let initial = live.clone();
        let _rows = crate::apps::inventory_test_support::use_source(move || {
            (
                initial.lock().unwrap().clone(),
                crate::scan_contract::ScanCompleteness::complete(),
            )
        });
        let key = crate::apps::app_key(&app);
        let settings = crate::test_support::TempDir::new("preferences");
        crate::ignore::with_test_ignore_path(settings.join("ignore.json"), || {
            for backup in [false, true] {
                for timing in ["none", "before", "name", "publisher", "path", "unreadable"] {
                    crate::ignore::save(&Default::default()).unwrap();
                    let cache = install.join(format!("Cache-{backup}-{timing}"));
                    std::fs::create_dir(&cache).unwrap();
                    for name in ["a.tmp", "b.tmp", "c.tmp"] {
                        std::fs::write(cache.join(name), name).unwrap();
                    }
                    let mut items = [crate::scan_allow::tests::cleanup_item(
                        cache.to_str().unwrap(),
                    )];
                    let revision = crate::scan_allow::remember_app(&app, &mut items);
                    let scan =
                        crate::scan_allow::resolve_app_files(&key, revision, &items).unwrap();
                    let options = FullCleanupOptions {
                        batch_stamp: None,
                        vendor_review: None,
                        dry_run: false,
                        skip_official_uninstall: true,
                        backup_enabled: backup,
                        restore_point: false,
                        cleanup_source: Some("force".into()),
                        scope_revision: revision,
                        uninstall_review: None,
                    };
                    let label = app.name.clone();
                    if timing == "before" {
                        crate::ignore::add_name(&label).unwrap();
                    }
                    let counter = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
                    let count = counter.clone();
                    let publisher = app.publisher.clone();
                    let folder = cache.display().to_string();
                    let config = settings.join("ignore.json");
                    let report = crate::fsutil::with_delete_observer(
                        move |path, done| {
                            if done {
                                count.borrow_mut().push(path.to_owned());
                                if count.borrow().len() == 1 {
                                    match timing {
                                        "name" => {
                                            crate::ignore::add_name(&label).unwrap();
                                        }
                                        "publisher" => {
                                            crate::ignore::add_publisher(&publisher).unwrap();
                                        }
                                        "path" => {
                                            crate::ignore::save(&crate::ignore::IgnoreList {
                                                paths: vec![folder.clone()],
                                                ..Default::default()
                                            })
                                            .unwrap();
                                        }
                                        "unreadable" => {
                                            std::fs::write(&config, b"malformed").unwrap()
                                        }
                                        _ => (),
                                    }
                                }
                            }
                        },
                        || run_full_cleanup_for_scan(&app, &items, &options, Some(&scan)),
                    );
                    let removed = counter.borrow();
                    let expect_count = match timing {
                        "none" => 4,
                        "before" => 0,
                        _ => 1,
                    };
                    assert_eq!(
                        removed.len(),
                        expect_count,
                        "{timing}, backup {backup}: {removed:?}"
                    );
                    for name in ["a.tmp", "b.tmp", "c.tmp"] {
                        let path = cache.join(name);
                        if removed.contains(&path) {
                            assert!(!path.exists());
                        } else {
                            assert_eq!(std::fs::read_to_string(path).unwrap(), name);
                        }
                    }
                    assert_eq!(report.deleted, u32::from(timing == "none"));
                    if expect_count == 1 {
                        assert!(cache.is_dir());
                        assert_eq!(report.failed, 1);
                        assert!(report.item_details.iter().any(|d| matches!(
                            d.disposition,
                            Some(super::super::Disposition::Partial)
                        )));
                    }
                    crate::ignore::save(&Default::default()).unwrap();
                    if backup && timing != "before" {
                        assert!(report.backup_verified);
                        let session = std::path::Path::new(&report.backup_dir);
                        crate::path_seal::verified_seal(session).unwrap();
                        // Restore into a free destination, keeping the partial
                        // tree available for byte-for-byte comparison.
                        if cache.exists() {
                            std::fs::rename(&cache, cache.with_extension("remaining")).unwrap();
                        }
                        crate::restore::restore_session(session).unwrap();
                        for name in ["a.tmp", "b.tmp", "c.tmp"] {
                            assert_eq!(std::fs::read_to_string(cache.join(name)).unwrap(), name);
                        }
                    } else {
                        assert!(report.backup_dir.is_empty());
                    }
                }
            }
        });
    }

    #[cfg(windows)]
    #[test]
    fn a_protected_descendant_blocks_the_parent_plan_but_not_a_separate_cache() {
        let _backup_lock = crate::backup::lock_backup_env();
        let _allow = crate::scan_allow::test_lock();
        let fixture = crate::test_support::TempDir::new("guarded-parent");
        let _env = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", fixture.join("Backup"));
        let _store = crate::path_seal::TestStore::new(fixture.join("seals"));
        let install = fixture.subdir("FixtureEditor");
        let app = crate::apps::InstalledApp {
            name: "FixtureEditor".into(),
            install_location: install.to_string_lossy().into_owned(),
            source: "HKLM64".into(),
            registry_key: "fixture-protected-parent".into(),
            version: "1".into(),
            publisher: String::new(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        let live = std::sync::Arc::new(std::sync::Mutex::new(vec![app.clone()]));
        let initial = live.clone();
        let _rows = crate::apps::inventory_test_support::use_source(move || {
            (
                initial.lock().unwrap().clone(),
                crate::scan_contract::ScanCompleteness::complete(),
            )
        });
        let key = crate::apps::app_key(&app);
        crate::ignore::with_test_ignore_path(fixture.join("ignore.json"), || {
            for backup in [false, true] {
                for (kind, late) in [("conflicts", false), ("drafts", false), ("drafts", true)] {
                    crate::ignore::save(&Default::default()).unwrap();
                    let folder = install.join(format!("{kind}-{late}-{backup}"));
                    let protected = folder.join(kind);
                    std::fs::create_dir_all(&protected).unwrap();
                    let draft = protected.join("draft.txt");
                    std::fs::write(&draft, b"keep").unwrap();
                    let ignore = || {
                        crate::ignore::save(&crate::ignore::IgnoreList {
                            paths: vec![protected.to_string_lossy().into_owned()],
                            ..Default::default()
                        })
                        .unwrap()
                    };
                    if kind == "drafts" && !late {
                        ignore();
                    }
                    let mut items = [crate::scan_allow::tests::cleanup_item(
                        folder.to_str().unwrap(),
                    )];
                    let revision = crate::scan_allow::remember_app(&app, &mut items);
                    let scan =
                        crate::scan_allow::resolve_app_files(&key, revision, &items).unwrap();
                    if late {
                        ignore();
                    }
                    let options = FullCleanupOptions {
                        batch_stamp: None,
                        vendor_review: None,
                        dry_run: false,
                        skip_official_uninstall: true,
                        backup_enabled: backup,
                        restore_point: false,
                        cleanup_source: Some("force".into()),
                        scope_revision: revision,
                        uninstall_review: None,
                    };
                    let preview = run_cleanup_dry_for_app_snapshot(
                        &app,
                        &items,
                        crate::policy::CleanupSource::Uninstall,
                        Some(&scan),
                    );
                    assert_eq!(preview.deleted_planned, 0);
                    let report = run_full_cleanup_for_scan(&app, &items, &options, Some(&scan));
                    assert_eq!((report.deleted, report.delayed), (0, 0), "{report:?}");
                    assert!(report.backup_dir.is_empty() && !report.backup_verified);
                    assert_eq!(std::fs::read(&draft).unwrap(), b"keep");
                }
                let cache = install.join(format!("Cache-{backup}"));
                std::fs::create_dir(&cache).unwrap();
                std::fs::write(cache.join("index.tmp"), b"cache").unwrap();
                let mut items = [crate::scan_allow::tests::cleanup_item(
                    cache.to_str().unwrap(),
                )];
                let revision = crate::scan_allow::remember_app(&app, &mut items);
                let scan = crate::scan_allow::resolve_app_files(&key, revision, &items).unwrap();
                let options = FullCleanupOptions {
                    batch_stamp: None,
                    vendor_review: None,
                    dry_run: false,
                    skip_official_uninstall: true,
                    backup_enabled: backup,
                    restore_point: false,
                    cleanup_source: Some("force".into()),
                    scope_revision: revision,
                    uninstall_review: None,
                };
                let report = run_full_cleanup_for_scan(&app, &items, &options, Some(&scan));
                assert_eq!(report.deleted, 1, "{report:?}");
                assert_eq!(report.backup_verified, backup);
                assert!(!cache.exists());

                // Run the real backup/cleanup pipeline, taking over a single
                // pinned tree after the first file has already been closed.
                let _base = crate::test_support::EnvVar::set("REMOVA_OWNER_FIXTURE", &install);
                for form in 0..4 {
                    let target = install.join(format!("Cache group {backup} {form}"));
                    let child = target.join("Shared location");
                    std::fs::create_dir_all(&child).unwrap();
                    let files = [child.join("first.bin"), child.join("second.bin")];
                    for file in &files {
                        std::fs::write(file, b"data").unwrap();
                    }
                    let mut items = [crate::scan_allow::tests::cleanup_item(
                        target.to_str().unwrap(),
                    )];
                    let rev = crate::scan_allow::remember_app(&app, &mut items);
                    let scan = crate::scan_allow::resolve_app_files(&key, rev, &items).unwrap();
                    let mut other = app.clone();
                    other.registry_key.push_str("-new");
                    other.name = "NewOwner".into();
                    other.install_location = match form {
                        0 => child.display().to_string(),
                        1 => crate::fsutil::short_path_form(&child)
                            .unwrap_or_else(|| child.display().to_string()),
                        2 => format!(
                            r"%REMOVA_OWNER_FIXTURE%\Cache group {backup} {form}\Shared location"
                        ),
                        _ => child
                            .join("..")
                            .join("Shared location")
                            .display()
                            .to_string(),
                    };
                    let rows = live.clone();
                    let mut takeover = Some(other);
                    let report = crate::fsutil::with_delete_observer(
                        move |_, closed| {
                            if closed {
                                if let Some(other) = takeover.take() {
                                    rows.lock().unwrap().push(other);
                                }
                            }
                        },
                        || {
                            run_full_cleanup_for_scan(
                                &app,
                                &items,
                                &FullCleanupOptions {
                                    scope_revision: rev,
                                    ..options.clone()
                                },
                                Some(&scan),
                            )
                        },
                    );
                    assert_eq!(
                        (report.deleted, report.failed, report.delayed),
                        (0, 1, 0),
                        "{report:?}"
                    );
                    assert_eq!(
                        report.item_details[0].message,
                        crate::fsutil::RemovalInterrupted::MESSAGE
                    );
                    assert!(report.size_incomplete.reclaimed && report.size_incomplete.kept);
                    assert_eq!(report.backup_verified, backup);
                    assert_eq!(files.iter().filter(|p| p.exists()).count(), 1);
                    let retained = files.iter().find(|p| p.exists()).unwrap();
                    assert_eq!(std::fs::read(retained).unwrap(), b"data");
                    live.lock().unwrap().truncate(1);
                }

                // A second product takes ownership of an unchanged descendant
                // while the first tree is being removed. Its files must never
                // reach disposition, with or without a verified backup.
                let first = install.join(format!("A-cache-{backup}"));
                let second = install.join(format!("B-cache-{backup}"));
                let shared = second.join("Shared");
                std::fs::create_dir_all(&first).unwrap();
                std::fs::create_dir_all(&shared).unwrap();
                std::fs::write(first.join("index.tmp"), b"remove").unwrap();
                let sentinel = shared.join("keep.bin");
                std::fs::write(&sentinel, b"keep").unwrap();
                let mut pair = [&first, &second]
                    .map(|folder| crate::scan_allow::tests::cleanup_item(folder.to_str().unwrap()));
                let rev = crate::scan_allow::remember_app(&app, &mut pair);
                let scan = crate::scan_allow::resolve_app_files(&key, rev, &pair).unwrap();
                let mut other = app.clone();
                other.registry_key.push_str("-sibling");
                other.name = "AnotherProduct".into();
                other.install_location = shared.display().to_string();
                let mut registration = Some(other);
                let rows = live.clone();
                let watched = second.clone();
                let report = crate::fsutil::with_delete_observer(
                    move |path, _| {
                        assert!(!path.starts_with(&watched), "protected member {path:?}");
                        if let Some(new) = registration.take() {
                            rows.lock().unwrap().push(new);
                        }
                    },
                    || {
                        run_full_cleanup_for_scan(
                            &app,
                            &pair,
                            &FullCleanupOptions {
                                scope_revision: rev,
                                ..options
                            },
                            Some(&scan),
                        )
                    },
                );
                assert_eq!(report.deleted, 1, "{report:?}");
                assert_eq!(report.backup_verified, backup);
                assert!(!first.exists());
                assert_eq!(std::fs::read(&sentinel).unwrap(), b"keep");
                live.lock().unwrap().truncate(1);
            }
        });
    }

    #[cfg(windows)]
    #[test]
    fn scanned_objects_are_kept_when_replaced_before_preview_or_deletion() {
        let _backup_lock = crate::backup::lock_backup_env();
        let _allow = crate::scan_allow::test_lock();
        let fixture = crate::test_support::TempDir::new("scan-delete-identity");
        // A live application or service inventory can change underneath an
        // unrelated test. Control both outcomes, retaining the real NTFS paths.
        let _owners = isolated_file_owners();
        crate::ignore::with_test_ignore_path(fixture.join("ignore.json"), || {
            check_scan_object_identity(&fixture);
        });
    }

    #[cfg(windows)]
    fn check_scan_object_identity(fixture: &crate::test_support::TempDir) {
        let _env = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", fixture.join("Backup"));
        let _store = crate::path_seal::TestStore::new(fixture.join("seals"));
        let install = fixture.subdir("FixtureApp");
        let app = crate::apps::InstalledApp {
            name: "FixtureApp".into(),
            install_location: install.to_string_lossy().into_owned(),
            source: "HKLM64".into(),
            registry_key: "fixture-scan-id".into(),
            version: "1".into(),
            publisher: String::new(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        let key = crate::apps::app_key(&app);
        for backup in [false, true] {
            for (index, directory_after) in [false, true].into_iter().enumerate() {
                let path = install.join(format!("item-{backup}-{index}"));
                let old = install.join(format!("original-{backup}-{index}"));
                std::fs::write(&path, b"scanned").unwrap();
                let original = crate::scan_allow::test_item(&path.to_string_lossy());
                let item = CleanupItem {
                    kind: ItemKind::File,
                    ..original
                };
                let revision =
                    crate::scan_allow::remember_uninstall_items(&key, std::slice::from_ref(&item));
                let scan = crate::scan_allow::resolve_app_files(
                    &key,
                    revision,
                    std::slice::from_ref(&item),
                )
                .unwrap();
                let options = FullCleanupOptions {
                    batch_stamp: None,
                    vendor_review: None,
                    dry_run: false,
                    skip_official_uninstall: true,
                    backup_enabled: backup,
                    restore_point: false,
                    cleanup_source: Some("force".into()),
                    scope_revision: revision,
                    uninstall_review: None,
                };
                let preview = run_cleanup_dry_for_app_snapshot(
                    &app,
                    std::slice::from_ref(&item),
                    crate::policy::CleanupSource::Uninstall,
                    Some(&scan),
                );
                assert_eq!(preview.deleted_planned, 1);
                let original_id = crate::fsutil::path_id_chain(&path).unwrap();
                let report = crate::fsutil::with_delete_observer(
                    |_, _| panic!("replaced object reached disposition"),
                    || {
                        run_full_cleanup_with_preflight(
                            &app,
                            std::slice::from_ref(&item),
                            &options,
                            Some(&scan),
                            || {
                                std::fs::rename(&path, &old).unwrap();
                                if directory_after {
                                    std::fs::create_dir(&path).unwrap();
                                    std::fs::write(path.join("sentinel"), b"replacement").unwrap();
                                } else {
                                    std::fs::write(&path, b"replacement").unwrap();
                                }
                            },
                            |_, _, _| panic!("force cleanup must not dispatch the vendor"),
                        )
                    },
                );
                assert_ne!(crate::fsutil::path_id_chain(&path).unwrap(), original_id);
                assert_eq!(
                    (report.deleted, report.skipped, report.delayed),
                    (0, 1, 0),
                    "{report:?}"
                );
                let content = if directory_after {
                    path.join("sentinel")
                } else {
                    path.clone()
                };
                assert_eq!(std::fs::read(content).unwrap(), b"replacement");
                let preview = run_cleanup_dry_for_app_snapshot(
                    &app,
                    std::slice::from_ref(&item),
                    crate::policy::CleanupSource::Uninstall,
                    Some(&scan),
                );
                assert_eq!((preview.deleted_planned, preview.skipped), (0, 1));
                assert_eq!(
                    preview.item_details[0].message,
                    crate::scan_allow::APP_OBJECT_CHANGED
                );
                let report = run_full_cleanup_for_scan(
                    &app,
                    std::slice::from_ref(&item),
                    &options,
                    Some(&scan),
                );
                assert_eq!((report.deleted, report.skipped), (0, 1));
            }
        }
        let path = install.join("stable");
        std::fs::write(&path, b"scanned").unwrap();
        let item = CleanupItem {
            kind: ItemKind::File,
            ..crate::scan_allow::test_item(&path.to_string_lossy())
        };
        let old_revision =
            crate::scan_allow::remember_uninstall_items(&key, std::slice::from_ref(&item));
        let revision =
            crate::scan_allow::remember_uninstall_items(&key, std::slice::from_ref(&item));
        assert!(crate::scan_allow::resolve_app_files(
            &key,
            old_revision,
            std::slice::from_ref(&item)
        )
        .is_err());
        assert!(
            crate::scan_allow::resolve_app_files(&key, None, std::slice::from_ref(&item)).is_err()
        );
        let scan =
            crate::scan_allow::resolve_app_files(&key, revision, std::slice::from_ref(&item))
                .unwrap();
        let options = FullCleanupOptions {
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
        let stable_id = crate::fsutil::path_id_chain(&path).unwrap();
        {
            let _incomplete = crate::apps::inventory_test_support::use_source(|| {
                (
                    Vec::new(),
                    crate::scan_contract::ScanCompleteness::partial(1, vec!["fixture".into()]),
                )
            });
            let kept = crate::fsutil::with_delete_observer(
                |_, _| panic!("incomplete inventory reached disposition"),
                || {
                    run_full_cleanup_for_scan(
                        &app,
                        std::slice::from_ref(&item),
                        &options,
                        Some(&scan),
                    )
                },
            );
            assert_eq!(
                (kept.deleted, kept.skipped, kept.failed),
                (0, 1, 0),
                "{kept:?}"
            );
            assert_eq!(
                kept.item_details[0].message,
                crate::protection::tree::UNKNOWN
            );
            assert_eq!(std::fs::read(&path).unwrap(), b"scanned");
            assert_eq!(crate::fsutil::path_id_chain(&path).unwrap(), stable_id);
        }
        let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = events.clone();
        let report = crate::fsutil::with_delete_observer(
            move |obj, done| seen.borrow_mut().push((obj.to_owned(), done)),
            || run_full_cleanup_for_scan(&app, &[item], &options, Some(&scan)),
        );
        assert_eq!(
            *events.borrow(),
            [(path.clone(), false), (path.clone(), true)]
        );
        assert_eq!((report.deleted, report.failed), (1, 0), "{report:?}");
        assert!(!path.exists());

        let parent = install.join("FixtureApp-cache");
        let selected_dir = parent.join("selected");
        std::fs::create_dir_all(&selected_dir).unwrap();
        let mut scoped = vec![crate::scan_allow::test_item(
            &selected_dir.to_string_lossy(),
        )];
        let revision =
            crate::scan_allow::remember(crate::scan_allow::AllowScope::Monitor, &mut scoped);
        let options = FullCleanupOptions {
            cleanup_source: Some("monitor".into()),
            scope_revision: revision,
            ..options
        };
        let report = run_full_cleanup_for_scan(&app, &scoped, &options, None);
        assert_eq!((report.deleted, report.failed), (1, 0), "{report:?}");
        assert!(!selected_dir.exists());
        assert!(
            parent.is_dir(),
            "unselected ancestor must remain after scoped cleanup"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_reviewed_lock_remains_diagnosable_after_the_backup() {
        // The last lock report belongs to the whole process, including after
        // the writer releases CLEANUP_LOCK and before the next diagnosis.
        crate::test_support::isolated(check_a_reviewed_lock_remains_diagnosable_after_the_backup);
    }

    #[cfg(windows)]
    fn check_a_reviewed_lock_remains_diagnosable_after_the_backup() {
        use std::os::windows::fs::OpenOptionsExt;
        let _owners = isolated_file_owners();
        let _lock = crate::backup::lock_backup_env();
        for backup_enabled in [false, true] {
            for nested in [false, true] {
                let fixture = crate::test_support::TempDir::new("ordinary-lock");
                let _env =
                    crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", fixture.join("Backup"));
                let _store = crate::path_seal::TestStore::new(fixture.join("seals"));
                let _history = crate::history::use_history_dir(&fixture.subdir("history"));
                let install = fixture.subdir("FixtureApp");
                let file = fixture.subdir("FixtureApp/temp/sub").join("index");
                std::fs::write(&file, b"original").unwrap();
                let root = if nested {
                    install.join("temp")
                } else {
                    file.clone()
                };
                let path = root.to_str().unwrap();
                let mut item = crate::scan_allow::test_item(path);
                if !nested {
                    item.kind = ItemKind::File;
                }
                let app = crate::apps::InstalledApp {
                    name: "FixtureApp".into(),
                    publisher: "FixtureVendor".into(),
                    version: "1.0".into(),
                    install_location: install.to_string_lossy().into_owned(),
                    source: "HKLM64".into(),
                    uninstall_string: String::new(),
                    quiet_uninstall_string: String::new(),
                    registry_key: String::new(),
                    estimated_size_kb: 0,
                    install_date: String::new(),
                    display_icon: String::new(),
                };
                let opts = FullCleanupOptions {
                    batch_stamp: None,
                    vendor_review: None,
                    dry_run: false,
                    skip_official_uninstall: true,
                    backup_enabled,
                    restore_point: false,
                    cleanup_source: None,
                    scope_revision: None,
                    uninstall_review: None,
                };

                let mut holder = None;
                let report = run_full_cleanup_before_delete(
                    &app,
                    std::slice::from_ref(&item),
                    &opts,
                    || {
                        holder = Some(
                            std::fs::OpenOptions::new()
                                .read(true)
                                .share_mode(1)
                                .open(&file)
                                .unwrap(),
                        );
                    },
                );
                assert!(holder.is_some());
                assert_eq!(
                    (
                        report.failed,
                        report.deleted,
                        report.skipped,
                        report.delayed
                    ),
                    (1, 0, 0, 0),
                    "{backup_enabled} {nested} {report:?}"
                );
                if backup_enabled {
                    assert!(report.backup_verified);
                }
                let readers = crate::locks::diagnose_locked_path(path).unwrap();
                assert!(
                    readers.iter().any(|p| p.pid == std::process::id()),
                    "{readers:?}"
                );
                drop(holder);
                assert_eq!(std::fs::read(&file).unwrap(), b"original");
                let retry = run_full_cleanup_before_delete(&app, &[item], &opts, || {});
                assert_eq!(
                    (retry.deleted, retry.failed, retry.delayed),
                    (1, 0, 0),
                    "{retry:?}"
                );
                assert!(!root.exists());
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn cleanup_with_backup_keeps_new_or_modified_objects() {
        let _owners = isolated_file_owners();
        let _backup_lock = crate::backup::lock_backup_env();
        let fixture = crate::test_support::TempDir::new("backup-delete-fixture");
        let _env = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", fixture.join("Backup"));
        let _store = crate::path_seal::TestStore::new(fixture.join("seals"));
        let install = fixture.subdir("FixtureApp");
        let replaced = install.join("replaced.bin");
        let modified = install.join("modified.bin");
        let late = install.join("late.bin");
        let stable = install.join("stable.bin");
        let expanded = install.join("expanded");
        let original_child = expanded.join("old-child.bin");
        let added_child = expanded.join("new-child.bin");
        let reduced = install.join("reduced");
        let removed_child = reduced.join("removed-by-uninstaller.bin");
        let retained_child = reduced.join("retained-child.bin");
        std::fs::create_dir(&expanded).unwrap();
        std::fs::create_dir(&reduced).unwrap();
        for path in [
            &replaced,
            &modified,
            &stable,
            &original_child,
            &removed_child,
            &retained_child,
        ] {
            std::fs::write(path, b"backed up bytes").unwrap();
        }
        let mut permissions = std::fs::metadata(&stable).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&stable, permissions).unwrap();

        let app = crate::apps::InstalledApp {
            name: "FixtureApp".into(),
            publisher: "FixtureVendor".into(),
            version: "1.0".into(),
            install_location: install.to_string_lossy().into_owned(),
            source: "HKLM64".into(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            registry_key: String::new(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        let item = |path: &Path, kind| CleanupItem {
            path: path.to_string_lossy().into_owned(),
            kind,
            score: 90,
            confidence: crate::scanner::Confidence::Confirmed,
            risk: crate::scanner::RiskLevel::Low,
            reason: "test".into(),
            evidence: vec![],
            shared: false,
            service_bound: false,
            user_data: false,
            user_library: false,
            size_kb: None,
            size_capped: false,
            bucket: None,
        };
        let items = [
            item(&replaced, ItemKind::File),
            item(&modified, ItemKind::File),
            item(&late, ItemKind::File),
            item(&stable, ItemKind::File),
            item(&expanded, ItemKind::Dir),
            item(&reduced, ItemKind::Dir),
        ];
        let mut opts = FullCleanupOptions {
            batch_stamp: None,
            vendor_review: None,
            dry_run: false,
            skip_official_uninstall: true,
            backup_enabled: true,
            restore_point: false,
            cleanup_source: None,
            scope_revision: None,
            uninstall_review: None,
        };
        let report = run_full_cleanup_before_delete(&app, &items, &opts, || {
            std::fs::rename(&replaced, install.join("previous.bin")).unwrap();
            // Identical bytes do not authorize deletion of a new object.
            std::fs::write(&replaced, b"backed up bytes").unwrap();
            std::fs::write(&modified, b"modified in place").unwrap();
            std::fs::write(&late, b"new file").unwrap();
            std::fs::write(&added_child, b"new child").unwrap();
            std::fs::remove_file(&removed_child).unwrap();
        });
        assert!(!report.aborted, "{report:?}");
        assert!(report.backup_verified);
        assert_eq!(
            (
                report.deleted,
                report.skipped,
                report.failed,
                report.delayed
            ),
            (1, 5, 0, 0),
            "{report:?}"
        );
        for detail in report.item_details.iter().filter(|d| d.status == "skipped") {
            let reason = if Path::new(&detail.path) == late {
                "path missing"
            } else {
                crate::protection::tree::CHANGED
            };
            assert_eq!(detail.message, reason, "{detail:?}");
        }
        assert_eq!(std::fs::read(&replaced).unwrap(), b"backed up bytes");
        assert_eq!(std::fs::read(&modified).unwrap(), b"modified in place");
        assert_eq!(std::fs::read(&late).unwrap(), b"new file");
        assert_eq!(std::fs::read(&added_child).unwrap(), b"new child");
        assert_eq!(std::fs::read(&original_child).unwrap(), b"backed up bytes");
        assert!(!stable.exists() && reduced.exists());
        assert_eq!(std::fs::read(&retained_child).unwrap(), b"backed up bytes");

        let recovery = crate::restore::restore_session(Path::new(&report.backup_dir)).unwrap();
        assert!(
            recovery
                .iter()
                .any(|message| message.starts_with("restored ")),
            "{recovery:?}"
        );
        assert_eq!(std::fs::read(&stable).unwrap(), b"backed up bytes");
        assert_eq!(std::fs::read(&retained_child).unwrap(), b"backed up bytes");

        let vault = fixture.join("Backup");
        let sessions_before: Vec<_> = std::fs::read_dir(&vault)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        let corrupted = install.join("corrupted-backup.bin");
        let missing = install.join("missing-backup.bin");
        let replaced_copy = install.join("replaced-backup.bin");
        let linked_copy = install.join("linked-backup.bin");
        let other_file = fixture.join("other-file.bin");
        let incomplete = install.join("incomplete-backup");
        std::fs::create_dir(&incomplete).unwrap();
        let child = incomplete.join("child.bin");
        for path in [
            &corrupted,
            &missing,
            &replaced_copy,
            &linked_copy,
            &other_file,
            &child,
        ] {
            std::fs::write(path, b"original").unwrap();
        }
        let report = run_full_cleanup_before_delete(
            &app,
            &[
                item(&corrupted, ItemKind::File),
                item(&missing, ItemKind::File),
                item(&replaced_copy, ItemKind::File),
                item(&linked_copy, ItemKind::File),
                item(&incomplete, ItemKind::Dir),
                item(&stable, ItemKind::File),
            ],
            &opts,
            || {
                let files = std::fs::read_dir(&vault)
                    .unwrap()
                    .map(|entry| entry.unwrap().path())
                    .find(|path| !sessions_before.contains(path))
                    .unwrap()
                    .join("files");
                let map_file = files.join("path_map.json");
                let map: std::collections::BTreeMap<String, String> =
                    serde_json::from_slice(&std::fs::read(&map_file).unwrap()).unwrap();
                let copy = |source: &Path| {
                    let (key, _) = map
                        .iter()
                        .find(|(_, path)| Path::new(path) == source)
                        .unwrap();
                    files.join(key)
                };
                assert!(std::fs::remove_file(map_file).is_err());
                std::fs::write(copy(&corrupted), b"tampered").unwrap();
                std::fs::remove_file(copy(&missing)).unwrap();
                let replaced = copy(&replaced_copy);
                std::fs::rename(&replaced, files.join("other.bin")).unwrap();
                std::fs::write(replaced, b"replacement").unwrap();
                let linked = copy(&linked_copy);
                std::fs::remove_file(&linked).unwrap();
                std::fs::hard_link(&other_file, &linked).unwrap();
                std::fs::remove_file(copy(&incomplete).join("child.bin")).unwrap();
            },
        );
        assert!(!report.aborted && !report.backup_verified, "{report:?}");
        assert_eq!(
            (report.deleted, report.skipped, report.delayed),
            (1, 5, 0),
            "{report:?}"
        );
        assert_eq!(report.errors.len(), 5, "{report:?}");
        for path in [
            &corrupted,
            &missing,
            &replaced_copy,
            &linked_copy,
            &other_file,
            &child,
        ] {
            assert_eq!(std::fs::read(path).unwrap(), b"original");
        }
        assert!(!stable.exists());

        std::fs::write(&stable, b"no backup requested").unwrap();
        opts.backup_enabled = false;
        let no_backup = run_full_cleanup(&app, &[item(&stable, ItemKind::File)], &opts);
        assert_eq!(no_backup.deleted, 1, "{no_backup:?}");
        assert!(!no_backup.backup_verified);
        assert!(no_backup.backup_dir.is_empty());
        assert!(!stable.exists());

        let blocked = fixture.join("not-a-backup-directory");
        std::fs::write(&blocked, b"blocked").unwrap();
        let _invalid_env = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", blocked);
        std::fs::write(&stable, b"kept when backup fails").unwrap();
        opts.backup_enabled = true;
        let failed = run_full_cleanup(&app, &[item(&stable, ItemKind::File)], &opts);
        assert!(failed.aborted && !failed.backup_verified, "{failed:?}");
        assert_eq!(std::fs::read(&stable).unwrap(), b"kept when backup fails");
    }

    /// A registry key the vendor uninstaller already removed is recorded as
    /// `skipped`, exactly like the File/Dir "path missing" rule and the dry-run
    /// path — a row that is already gone is not a failure the user must act on.
    #[test]
    fn missing_registry_entry_is_skipped_not_failed() {
        // A GUID-shaped Uninstall key: the association proof the gate requires
        // for a registry item, so the test exercises the delete outcome and not
        // the association gate. HKCU, so the fixture needs no elevation.
        let uninstall_key = r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\12345678-1234-1234-1234-123456789012";
        let app = crate::apps::InstalledApp {
            name: "DemoApp".into(),
            publisher: "Vendor".into(),
            version: "1.0".into(),
            install_location: r"C:\Program Files\DemoApp".into(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            source: "HKCU".into(),
            registry_key: uninstall_key.into(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        let items = vec![CleanupItem {
            path: uninstall_key.into(),
            kind: ItemKind::Registry,
            score: 90,
            confidence: crate::scanner::Confidence::Confirmed,
            risk: crate::scanner::RiskLevel::Low,
            reason: "t".into(),
            evidence: vec![],
            shared: false,
            service_bound: false,
            user_data: false,
            user_library: false,
            size_kb: None,
            size_capped: false,
            bucket: None,
        }];
        // The uninstall key itself exists but the GUID subkey does not, which is
        // the "the uninstaller already took it" shape.
        let registry = crate::test_support::registry_mutations::Spy::new();
        crate::test_support::registry_mutations::set_missing_key(uninstall_key, true);
        // After a verified vendor exit the retired key is no longer a
        // deletion target. It never reaches either the backup receipt or
        // a native delete transport, even if other work remains.
        let mut plan = CleanupPlan {
            allowed: items.clone(),
            refused: vec![],
            trees: Default::default(),
            protected: vec![],
        };
        revalidate::before_delete(
            &app,
            crate::policy::CleanupSource::Uninstall,
            &mut plan,
            false,
            Some(1),
        );
        assert!(plan.allowed.is_empty());
        assert_eq!(plan.refused[0].message, "registry entry missing");
        assert!(registry.calls().is_empty());
        let outcome = delete_planned_items_with_native(
            &items,
            &mut |_, _| None,
            None,
            None,
            None,
            RemovalOwner::Registered(None),
            current_review(&Default::default()),
        );
        assert_eq!(
            (outcome.deleted, outcome.failed, outcome.skipped),
            (0, 0, 1)
        );
        assert_eq!(outcome.details[0].kind, "registry");
        assert_eq!(outcome.details[0].status, "skipped");
        assert!(
            outcome.details[0].message.contains("missing"),
            "{}",
            outcome.details[0].message
        );
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
        assert!(
            registry.calls().is_empty(),
            "missing key must not be deleted"
        );
        crate::test_support::registry_mutations::set_missing_key(uninstall_key, false);

        // A missing VALUE under a key that does not exist is the same family.
        let value_items = vec![CleanupItem {
            path: r"HKCU\SOFTWARE\RemovaNoSuchVendor|NoSuchValue".into(),
            kind: ItemKind::Registry,
            score: 90,
            confidence: crate::scanner::Confidence::Confirmed,
            risk: crate::scanner::RiskLevel::Low,
            reason: "t".into(),
            evidence: vec![],
            shared: false,
            service_bound: false,
            user_data: false,
            user_library: false,
            size_kb: None,
            size_capped: false,
            bucket: None,
        }];
        crate::test_support::registry_mutations::set_missing_key(
            r"HKCU\SOFTWARE\RemovaNoSuchVendor",
            true,
        );
        let value_outcome = delete_planned_items_with_native(
            &value_items,
            &mut |_, _| None,
            None,
            None,
            None,
            RemovalOwner::Registered(None),
            current_review(&Default::default()),
        );
        assert_eq!(
            (
                value_outcome.deleted,
                value_outcome.failed,
                value_outcome.skipped
            ),
            (0, 0, 1)
        );
        assert_eq!(value_outcome.details[0].status, "skipped");
        crate::test_support::registry_mutations::set_missing_key(
            r"HKCU\SOFTWARE\RemovaNoSuchVendor",
            false,
        );

        // The full run reports the same thing end to end.
        crate::test_support::registry_mutations::set_missing_key(uninstall_key, true);
        let report = crate::executor::run_full_cleanup(
            &app,
            &items,
            &crate::executor::FullCleanupOptions {
                batch_stamp: None,
                vendor_review: None,
                dry_run: false,
                skip_official_uninstall: true,
                backup_enabled: false,
                restore_point: false,
                cleanup_source: None,
                scope_revision: None,
                uninstall_review: None,
            },
        );
        assert_eq!(report.deleted, 0);
        assert_eq!(report.failed, 0, "{:?}", report.errors);
        assert_eq!(report.skipped, 1, "{:?}", report.item_details);
        assert!(report
            .item_details
            .iter()
            .any(|d| d.status == "skipped" && d.message.contains("missing")));
        crate::test_support::registry_mutations::set_missing_key(uninstall_key, false);
    }
}

#[cfg(test)]
mod protected_children {
    use super::*;
    use std::path::Path;
    #[test]
    fn primary_registration_outlives_its_dependent_files() {
        let _guard = crate::scan_allow::test_lock();
        let root = crate::test_support::TempDir::new("registration-order");
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let app = crate::apps::InstalledApp {
                source: "HKCU".into(),
                name: "Ordered".into(),
                version: "1".into(),
                registry_key: r"HKCU\Fixture\Ordered".into(),
                install_location: root.path().display().to_string(),
                publisher: String::new(),
                uninstall_string: "unused.exe".into(),
                quiet_uninstall_string: String::new(),
                estimated_size_kb: 0,
                install_date: String::new(),
                display_icon: String::new(),
            };
            let mut key = crate::scan_allow::tests::cleanup_item(&app.registry_key);
            key.kind = ItemKind::Registry;
            let paths = [root.join("app.lnk"), root.join("other.lnk")];
            let files = paths.each_ref().map(|p| {
                std::fs::write(p, b"sample").unwrap();
                let mut file = crate::scan_allow::tests::cleanup_item(p.to_str().unwrap());
                file.kind = ItemKind::File;
                file
            });
            let all = [key, files[0].clone(), files[1].clone()];
            let mut items = order.map(|i| all[i].clone());
            let rows = std::sync::Arc::new(std::sync::Mutex::new(vec![app.clone()]));
            let src = rows.clone();
            let _input = crate::apps::inventory_test_support::use_source(move || {
                (
                    src.lock().unwrap().clone(),
                    crate::scan_contract::ScanCompleteness::complete(),
                )
            });
            crate::ignore::with_test_ignore_path(root.join("ignore.json"), || {
                let rev = crate::scan_allow::remember_app(&app, &mut items);
                let snap =
                    crate::scan_allow::resolve_app_files(&crate::apps::app_key(&app), rev, &items)
                        .unwrap();
                let mut reviewed = crate::protection::Trees::new();
                for file in &files {
                    reviewed.insert(
                        file.path.clone(),
                        crate::protection::tree::Tree::inspect(
                            Path::new(&file.path),
                            &mut crate::protection::tree::Budget::new(),
                        ),
                    );
                }
                let out = delete_planned_items_with_native(
                    &items,
                    &mut |target, verify| {
                        assert_eq!(target, app.registry_key);
                        assert!(verify());
                        assert!(paths.iter().all(|p| !p.exists()), "order {order:?}");
                        rows.lock().unwrap().clear();
                        Some((true, "removed".into()))
                    },
                    None,
                    None,
                    Some(&snap),
                    RemovalOwner::Registered(Some(&app)),
                    current_review(&reviewed),
                );
                assert_eq!(
                    (out.deleted, out.skipped, out.failed),
                    (3, 0, 0),
                    "{:?}",
                    out.errors
                );
                assert!(out
                    .details
                    .iter()
                    .zip(&items)
                    .all(|(d, it)| d.path == it.path));
            });
        }
    }

    #[test]
    fn final_tree_check_observes_new_registrations_and_distinguishes_missing_paths() {
        let f = crate::test_support::TempDir::new("tree-owner-change");
        let root = f.subdir("OpaqueUtility");
        let child = f.subdir("OpaqueUtility/Cache");
        let app = crate::apps::InstalledApp {
            name: "OpaqueUtility".into(),
            source: "HKCU".into(),
            registry_key: r"HKCU\Fixture\OpaqueUtility".into(),
            version: "1".into(),
            publisher: "Fixture".into(),
            install_location: root.to_string_lossy().to_string(),
            uninstall_string: "unused.exe".into(),
            quiet_uninstall_string: String::new(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };

        let mut sibling = app.clone();
        sibling.name = "OtherProduct".into();
        sibling.registry_key.push_str("Sibling");
        sibling.install_location = child.display().to_string();
        sibling.uninstall_string = "other.exe".into();
        let owner = RemovalOwner::Registered(Some(&app));
        let rows = std::sync::Arc::new(std::sync::Mutex::new(vec![app.clone()]));
        let source = rows.clone();
        let _rows = crate::apps::inventory_test_support::use_source(move || {
            (
                source.lock().unwrap().clone(),
                crate::scan_contract::ScanCompleteness::complete(),
            )
        });
        let mut live = LiveOwnership::new(owner, None);
        assert!(live.for_tree(&app.install_location)().is_ok());
        rows.lock().unwrap().push(sibling);
        assert!(live.for_tree(&app.install_location)().is_err());
        let mut item = crate::scan_allow::tests::cleanup_item(&app.install_location);
        item.reason = "Install location".into();
        item.size_kb = Some(979);
        std::fs::remove_dir(child).unwrap();
        std::fs::remove_dir(root).unwrap();
        crate::ignore::with_test_ignore_path(f.join("ignore.json"), || {
            let mut plan = CleanupPlan {
                allowed: vec![item],
                refused: vec![],
                trees: Default::default(),
                protected: vec![],
            };
            revalidate::before_delete(
                &app,
                crate::policy::CleanupSource::Uninstall,
                &mut plan,
                true,
                None,
            );
            assert!(plan.allowed.is_empty() && plan.protected.is_empty());
            assert_eq!(plan.refused[0].message, "path missing");
        });
    }

    #[test]
    fn parent_protects_registered_and_ignored_child() {
        let _backup_lock = crate::backup::lock_backup_env();
        let _allow = crate::scan_allow::test_lock();

        for backup in [false, true] {
            for case in [
                "control",
                "owner-long",
                "owner-short",
                "ignore-long",
                "ignore-short",
                "late-ignore-short",
                "ignore-slash",
            ] {
                let f = crate::test_support::TempDir::new("local-fixture-guard");
                let _env = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", f.join("Vault"));
                let _store = crate::path_seal::TestStore::new(f.join("seals"));
                let root = f.subdir("OpaqueUtility");
                let child = f.subdir("OpaqueUtility/IndependentComponent");
                let marker = child.join("fixture.tmp");
                std::fs::write(&marker, b"test").unwrap();
                assert_eq!(
                    std::fs::canonicalize(&root).unwrap().parent().unwrap(),
                    std::fs::canonicalize(f.path()).unwrap()
                );
                assert_eq!(
                    std::fs::canonicalize(&child).unwrap().parent().unwrap(),
                    std::fs::canonicalize(&root).unwrap()
                );
                let alias = crate::fsutil::short_path_form(&child)
                    .unwrap_or_else(|| child.display().to_string());

                assert_eq!(
                    crate::fsutil::local_directory_id(Path::new(&alias)).unwrap(),
                    crate::fsutil::local_directory_id(&child).unwrap()
                );
                let name = if case.ends_with("short") {
                    alias
                } else if case.ends_with("slash") {
                    format!("{}\\", child.display())
                } else {
                    child.to_string_lossy().into_owned()
                };
                let app = crate::apps::InstalledApp {
                    name: "OpaqueUtility".into(),
                    source: "HKCU".into(),
                    registry_key: r"HKCU\Fixture\OpaqueUtility".into(),
                    version: "1".into(),
                    publisher: "Fixture".into(),
                    install_location: root.to_string_lossy().to_string(),
                    uninstall_string: "unused.exe".into(),
                    quiet_uninstall_string: String::new(),
                    estimated_size_kb: 0,
                    install_date: String::new(),
                    display_icon: String::new(),
                };
                let mut rows = vec![app.clone()];
                if case.starts_with("owner") {
                    let mut sibling = app.clone();
                    sibling.name = "UnrelatedProduct".into();
                    sibling.registry_key.push_str("Sibling");
                    sibling.install_location = name.clone();
                    sibling.uninstall_string = "unused_other.exe".into();
                    rows.push(sibling);
                }
                let _rows = crate::apps::inventory_test_support::use_source(move || {
                    (
                        rows.clone(),
                        crate::scan_contract::ScanCompleteness::complete(),
                    )
                });
                crate::ignore::with_test_ignore_path(f.join("ignore.json"), || {
                    let rule = || {
                        crate::ignore::save(&crate::ignore::IgnoreList {
                            paths: vec![name.clone()],
                            ..Default::default()
                        })
                        .unwrap()
                    };
                    if case.starts_with("ignore") {
                        rule();
                    }
                    let mut item = crate::scan_allow::tests::cleanup_item(root.to_str().unwrap());
                    item.reason = "Install location".into();
                    item.shared =
                        crate::shared::is_shared_item(&app.name, &item.path, &item.reason);
                    let mut items = [item];
                    let rev = crate::scan_allow::remember_app(&app, &mut items);
                    let snap = crate::scan_allow::resolve_app_files(
                        &crate::apps::app_key(&app),
                        rev,
                        &items,
                    )
                    .unwrap();
                    if case.starts_with("late") {
                        rule();
                    }
                    let opts = FullCleanupOptions {
                        batch_stamp: None,
                        vendor_review: None,
                        dry_run: false,
                        skip_official_uninstall: true,
                        backup_enabled: backup,
                        restore_point: false,
                        cleanup_source: Some("force".into()),
                        scope_revision: rev,
                        uninstall_review: None,
                    };
                    let preview = run_cleanup_dry_for_app_snapshot(
                        &app,
                        &items,
                        cleanup_source_from_opts(&opts),
                        Some(&snap),
                    );
                    assert_eq!(items.len(), 1);
                    assert_eq!(Path::new(&items[0].path), root);
                    assert_eq!(std::fs::read(&marker).unwrap(), b"test");
                    let rep = run_full_cleanup_for_scan(&app, &items, &opts, Some(&snap));
                    let exists = marker.is_file();
                    eprintln!("case={case} backup={backup} alias_file_id_same=true plan={} verified_backup={} deleted={} skipped={} marker_retained={exists} delayed={} aborted={}",preview.deleted_planned,rep.backup_verified,rep.deleted,rep.skipped,rep.delayed,rep.aborted);
                    assert_eq!(rep.delayed, 0);
                    if case == "control" {
                        assert!(!exists && rep.deleted == 1);
                    } else {
                        assert!(
                            exists
                                && rep.deleted == 0
                                && rep.backup_dir.is_empty()
                                && !rep.backup_verified
                        );
                        assert_eq!(preview.deleted_planned, 0);
                        assert_eq!(std::fs::read(&marker).unwrap(), b"test");
                    }
                });
            }
        }
    }
}

#[test]
fn vendor_removal_is_neither_reclaimed_nor_retained() {
    for size in [1024, 32768] {
        for reason in ["protected personal data", "personal data check incomplete"] {
            let dir = crate::test_support::TempDir::new("retained-sizes");
            let root = dir.subdir("Documents");
            let mut target = crate::scan_allow::test_item(&root.display().to_string());
            target.kind = ItemKind::Dir;
            target.reason = reason.into();
            target.size_kb = Some(size);
            let mut keep = vec![target];
            let mut old = retained_identities(&keep);
            refresh_retained(&mut keep, old.clone());
            assert_eq!(storage_totals(&[], &[], &keep).0, (0, size, 0));
            std::fs::rename(&root, dir.join("retired")).unwrap();
            let mut gone = keep.clone();
            refresh_retained(&mut gone, old.clone());
            assert!(gone.is_empty());
            std::fs::create_dir(&root).unwrap();
            refresh_retained(&mut keep, std::mem::take(&mut old));
            let (sizes, incomplete) = storage_totals(&[], &[], &keep);
            assert_eq!(sizes, (0, 0, 0));
            assert!(incomplete.kept);
        }
    }
}

#[test]
fn retained_size_requires_unchanged_contents_at_the_last_check() {
    let dir = crate::test_support::TempDir::new("retained-content");
    let root = dir.subdir("Shared");
    let child = dir.subdir("Shared/Data");
    let file = child.join("cache.dat");
    std::fs::write(&file, b"retained").unwrap();
    let mut item = crate::scan_allow::test_item(&root.display().to_string());
    item.kind = ItemKind::Dir;
    item.size_kb = Some(1024);
    let original = retained_identities(&[item.clone()]);
    std::fs::rename(&file, dir.join("moved.dat")).unwrap();
    let mut protected = vec![item];
    refresh_retained(&mut protected, original);
    let (totals, incomplete) = storage_totals(&[], &[], &protected);
    assert_eq!(totals, (0, 0, 0));
    assert!(incomplete.kept);
}
