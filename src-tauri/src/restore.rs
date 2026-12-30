//! Restore from backup session.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
mod payload;
#[cfg(windows)]
pub(crate) mod publish;
#[cfg(windows)]
mod retry;

pub(crate) mod members;
mod registry_budget;
pub(crate) use registry_budget::RegistryRestoreBudget;
mod review;
#[cfg(all(windows, test))]
mod samples;
mod session_metadata;

struct RestoreInputs {
    seal: crate::path_seal::PathMapSeal,
    #[cfg(windows)]
    inventory: Option<payload::Inventory>,
    map: std::collections::BTreeMap<String, String>,
    path_snapshot: Option<crate::backup::PathSnapshot>,
    imports: Vec<(PathBuf, PathBuf, String, &'static str)>,
}

#[cfg(test)]
thread_local! {static SESSION_CHECKS:std::cell::Cell<usize>=const{std::cell::Cell::new(0)};
    static ON_SESSION_CHECK:std::cell::RefCell<Option<Box<dyn FnOnce()>>>=const{std::cell::RefCell::new(None)};
}
fn validate_session(session: &Path, cancelled: impl Fn() -> bool) -> Result<RestoreInputs, String> {
    #[cfg(test)]
    SESSION_CHECKS.set(SESSION_CHECKS.get() + 1);
    #[cfg(test)]
    if let Some(hook) = ON_SESSION_CHECK.take() {
        hook();
    }
    if cancelled() {
        return Err("restore cancelled before any changes".into());
    }
    if !session.is_dir() {
        return Err(crate::error::restore_err("session not found").to_ipc());
    }
    #[cfg(test)]
    crate::test_support::io_failure::check("metadata").map_err(|e| e.to_string())?;
    // Authorize the whole session before any file, PATH or registry write.
    // Missing/legacy/invalid seals never enter an automatic restore path.
    let seal = crate::path_seal::verified_seal(session)?;
    session_metadata::check_session_metadata(session, &seal, &cancelled)?;
    let complete_manifest = seal.file_manifest_digest.is_some();
    #[cfg(windows)]
    let inventory = payload::Inventory::read(session, &seal, &cancelled)?;
    if cancelled() {
        return Err("restore cancelled before any changes".into());
    }
    let map_path = session.join("files/path_map.json");
    let map: std::collections::BTreeMap<String, String> = if map_path.exists() {
        let (bytes, _) =
            crate::backup::read_backup_metadata(&map_path, "seal:path_map_too_large", &cancelled)?;
        serde_json::from_slice(&bytes).map_err(|e| e.to_string())?
    } else {
        std::collections::BTreeMap::new()
    };
    if !crate::path_seal::map_matches(&seal, &map) {
        return Err("seal:map_mismatch".into());
    }
    // Read and bind PATH bytes once, before restoring even a sibling file.
    let path = session.join("path.json");
    let path_recorded = seal.reg_digests.contains_key("path.json");
    let path_bytes = if path_recorded || (!complete_manifest && path.exists()) {
        let (bytes, _) =
            crate::backup::read_backup_metadata(&path, "seal:path_snapshot_too_large", &cancelled)?;
        if !crate::path_seal::snapshot_matches(&seal, "path.json", &bytes) {
            return Err("seal:path_snapshot_mismatch".into());
        }
        Some(bytes)
    } else {
        None
    };
    let mut path_snapshot: Option<crate::backup::PathSnapshot> = path_bytes
        .as_deref()
        .map(serde_json::from_slice)
        .transpose()
        .map_err(|error| format!("seal:path_snapshot_json: {error}"))?;
    if let Some(snapshot) = &mut path_snapshot {
        snapshot.cleanup_plan = snapshot
            .cleanup_plan
            .take()
            .map(|plan| plan.bind(&seal, false))
            .transpose()?;
    }
    let mut imports = vec![];
    // Every registry export is held in memory until the whole batch validates.
    // A bounded total keeps a bloated session from pinning memory inside the
    // cleanup lock; exceeding it fails closed rather than restoring partially.
    let mut registry_budget = RegistryRestoreBudget::default();
    let recorded: std::collections::BTreeSet<_> = seal
        .reg_digests
        .keys()
        .filter(|key| key.starts_with("registry/"))
        .cloned()
        .collect();
    // A complete inventory is the restore allowlist. Unrecorded exports can
    // neither authorize imports nor make the recorded contents unrestorable.
    let selected = if complete_manifest {
        recorded.clone()
    } else {
        let mut selected = std::collections::BTreeSet::new();
        let root = session.join("registry");
        if root.is_dir() {
            for entry in fs::read_dir(root).map_err(|error| error.to_string())? {
                let entry = entry.map_err(|error| error.to_string())?;
                if let Some(target) = pick_import_target(&entry.path()) {
                    let filename = target.file_name().ok_or("seal:bad_export_name")?;
                    selected.insert(format!(
                        "registry/{}/{}",
                        entry.file_name().to_string_lossy(),
                        filename.to_string_lossy()
                    ));
                }
            }
        }
        if !selected.is_subset(&recorded) {
            return Err("seal:registry_snapshot_mismatch".into());
        }
        if selected != recorded {
            return Err("seal:registry_snapshot_missing".into());
        }
        selected
    };
    for relative in selected {
        let target = session.join(&relative);
        let bytes = registry_budget.read(&relative, &target, &cancelled)?;
        if !crate::path_seal::snapshot_matches(&seal, &relative, &bytes) {
            return Err("seal:registry_snapshot_mismatch".into());
        }
        let (text, view) = validated_registry_import(bytes)?;
        let entry = target.parent().ok_or("seal:bad_export_name")?.to_owned();
        imports.push((entry, target, text, view));
    }
    Ok(RestoreInputs {
        seal,
        #[cfg(windows)]
        inventory,
        map,
        path_snapshot,
        imports,
    })
}

fn restore_order(map: &std::collections::BTreeMap<String, String>) -> Vec<(&String, &String)> {
    let mut ordered: Vec<_> = map.iter().collect();
    ordered.sort_by_cached_key(|(_, original)| original.to_ascii_lowercase());
    ordered
}

#[cfg(test)]
pub fn restore_session(session: &Path) -> Result<Vec<String>, String> {
    restore_with_before_copy(session, |_| {})
}

#[cfg(test)]
fn restore_with_before_copy(
    session: &Path,
    before_copy: impl FnMut(&Path),
) -> Result<Vec<String>, String> {
    restore_inner(session, None, before_copy)
}

fn restore_inner(
    session: &Path,
    reviewed: Option<&str>,
    mut before_copy: impl FnMut(&Path),
) -> Result<Vec<String>, String> {
    // Restore is a destructive transaction too: it must not interleave with a
    // cleanup, and a pending 1641 reboot must finish before files are written
    // back into a half-uninstalled product directory.
    let cancelled = || crate::executor::scoped_cleanup_cancelled().unwrap_or(false);
    let _guard = crate::executor::wait_for_cleanup_lock(cancelled)
        .ok_or("restore cancelled before any changes")?;
    if cancelled() {
        return Err("restore cancelled before any changes".into());
    }
    if crate::executor::reboot::any_pending() {
        return Err(crate::executor::reboot::PENDING_MESSAGE.to_string());
    }
    if crate::executor::scoped_cleanup_cancelled().is_none() {
        crate::executor::begin_cleanup_control();
    }
    // A confirmed request must pin the directory before validation. Keep
    // the pins through every file, registry and PATH write.
    let pins = crate::fsutil::pin_local_scan_path(session).map_err(|_| review::CHANGED)?;
    let RestoreInputs {
        seal,
        #[cfg(windows)]
        inventory,
        map,
        path_snapshot,
        imports,
    } = validate_session(session, crate::executor::cleanup_cancelled)?;
    let _seal_pin = reviewed
        .map(|version| {
            review::sealed(
                session,
                pins.last().ok_or(review::CHANGED)?,
                &seal,
                Some(version),
            )
        })
        .transpose()?;
    #[cfg(windows)]
    let files_need_newer_windows = !map.is_empty() && !publish::automatic_file_restore_supported();
    #[cfg(not(windows))]
    let files_need_newer_windows = false;
    #[cfg(windows)]
    let authenticated = inventory
        .filter(|_| !map.is_empty() && !files_need_newer_windows)
        .map(|inventory| crate::path_seal::restore_stage().map(|stage| (inventory, stage)))
        .transpose()?;
    #[cfg(windows)]
    let receipts = retry::Receipts::new(&seal);
    let mut messages = vec![];
    // Consecutive files usually share a parent. Reuse its pins instead of
    // opening the whole ancestor chain again for every file.
    let mut parent_pins: Option<(
        PathBuf,
        Vec<crate::fsutil::DirPin>,
        crate::fsutil::DirResolvedPin,
    )> = None;

    let files_root = session.join("files");
    if files_need_newer_windows {
        messages.push("automatic file restore requires newer Windows".into());
    } else if !map.is_empty() {
        // The backup map is keyed by a hash-shaped name, so its natural order
        // scatters files from the same destination directory. Sort by the
        // original path first so the parent-pin reuse below actually hits.
        for (rel, original) in restore_order(&map) {
            if crate::executor::cleanup_cancelled() {
                messages.push("restore cancelled".into());
                break;
            }
            // Map keys are single backup names under `files/` — never path-shaped.
            if !is_safe_map_rel(rel) {
                return Err(crate::error::restore_err(format!(
                    "refusing unsafe backup entry name: {rel}"
                ))
                .to_ipc());
            }
            #[cfg(windows)]
            let Some((inventory, stage)) = &authenticated
            else {
                // Older seals authorize destinations and registry/PATH snapshots.
                // A destination alone does not authenticate any file bytes.
                messages.push(format!(
                    "skipped backup entry with no recorded digest: {rel}"
                ));
                continue;
            };
            let src = files_root.join(rel.as_str());
            // Defense-in-depth: joined source must stay under files_root.
            if !src.starts_with(&files_root) {
                return Err(crate::error::restore_err(format!(
                    "refusing escaped backup entry: {rel}"
                ))
                .to_ipc());
            }
            if !src.exists() {
                messages.push(format!("skipped missing backup entry: {rel}"));
                continue;
            }
            let dest = PathBuf::from(&original);
            // protected / unsafe destinations skip + warn — never abort sibling entries.
            if original.trim().is_empty()
                || !crate::safety::is_safe_restore_target(&dest)
                || crate::safety::looks_like_sync_conflict(original)
            {
                messages.push(format!("skipped protected restore target: {original}"));
                continue;
            }
            // every write-back target requires a matching out-of-session seal
            // (not only library subpaths) — a tampered path_map must not widen destinations.
            // `targets` is sorted and unique, so a binary search keeps this
            // O(log n) instead of O(n) per entry (5万文件还原曾因此多花数十秒).
            if seal
                .targets
                .binary_search(&crate::path_seal::normalize_target(original))
                .is_err()
            {
                messages.push(format!("skipped unsealed restore target: {original}"));
                continue;
            }
            // refuse copy-through of junction/mount reparse points.
            if crate::fsutil::is_reparse_point(&src) {
                messages.push(format!("skipped reparse backup entry: {rel}"));
                continue;
            }
            #[cfg(windows)]
            let (staged, interrupted) =
                crate::executor::observe_cancellation(|| inventory.stage(stage, &src, rel));
            #[cfg(windows)]
            let staged = match staged {
                Ok(staged) => staged,
                Err(_) if interrupted => {
                    messages.push("restore cancelled".into());
                    break;
                }
                Err(reason) => {
                    messages.push(if reason.starts_with("skipped ") {
                        reason
                    } else {
                        format!("restore failed for {original}: {reason}")
                    });
                    continue;
                }
            };
            // The string gate above judges the *requested* path. Pin the actual
            // parent and re-run the gates on its by-handle resolved location:
            // a junction planted anywhere above the target can no longer divert
            // the write into a protected or redirected tree.
            let Some(parent) = dest.parent() else {
                messages.push(format!("skipped restore target without parent: {original}"));
                continue;
            };
            let parent_changed =
                parent_pins.as_ref().map(|(path, _, _)| path == parent) != Some(true);
            if parent_changed {
                let dirs = match crate::fsutil::create_dirs_pinned(parent) {
                    Ok(pins) => pins,
                    Err(e) => {
                        messages.push(format!("restore failed for {original}: {e}"));
                        continue;
                    }
                };
                match crate::fsutil::pin_dir_resolved(parent) {
                    Ok(resolved) => {
                        parent_pins = Some((parent.to_path_buf(), dirs, resolved));
                    }
                    Err(e) => {
                        messages.push(format!("restore failed for {original}: {e}"));
                        continue;
                    }
                }
            }
            let Some((_, _pins, pin)) = parent_pins.as_ref() else {
                messages.push(format!(
                    "skipped restore target without parent pins: {original}"
                ));
                continue;
            };
            if !same_dir_path(pin.final_path(), parent) {
                messages.push(format!("skipped redirected restore target: {original}"));
                continue;
            }
            let resolved_parent = Path::new(pin.final_path());
            if !crate::safety::is_safe_restore_parent(resolved_parent)
                || !dest.file_name().is_some_and(|leaf| {
                    crate::safety::is_safe_restore_target(&resolved_parent.join(leaf))
                })
            {
                messages.push(format!("skipped protected restore target: {original}"));
                continue;
            }
            // A link planted as the leaf itself must not be written through
            // (the parent pin stops renames, not pre-existing children).
            if crate::fsutil::is_reparse_point(&dest) {
                messages.push(format!("skipped reparse restore target: {original}"));
                continue;
            }
            #[cfg(windows)]
            let source = staged.path();
            // The publisher checks occupied directories against the private
            // receipt and always uses no-replace publication for new entries.
            let target_exists = match dest.try_exists() {
                Ok(exists) => exists,
                Err(error) => {
                    messages.push(format!(
                        "restore could not read targets: 1 · {original}: {error}"
                    ));
                    continue;
                }
            };
            if target_exists {
                #[cfg(windows)]
                let directory = crate::fsutil::local_scan_is_dir(source);
                #[cfg(not(windows))]
                let directory = false;
                if !directory {
                    messages.push(format!("skipped existing restore target: {original}"));
                    continue;
                }
            }
            before_copy(&src);
            #[cfg(windows)]
            {
                let (Some(parent), Some(name)) = (_pins.last(), dest.file_name()) else {
                    messages.push(format!(
                        "skipped restore target without parent pins: {original}"
                    ));
                    continue;
                };
                let (result, interrupted) = crate::executor::observe_cancellation(|| {
                    publish::publish(source, parent, name, &receipts, rel)
                });
                match result {
                    Ok(()) => messages.push(format!("restored {original}")),
                    Err(
                        publish::Failure::Io(error) | publish::Failure::PartialDirectory(error),
                    ) if error.kind() == std::io::ErrorKind::Unsupported => {
                        messages.push(format!(
                            "automatic file restore unavailable for target: {original}"
                        ));
                    }
                    Err(publish::Failure::Occupied) => {
                        messages.push(format!("skipped existing restore target: {original}"));
                    }
                    Err(publish::Failure::TargetUnreadable(error)) => {
                        messages.push(format!(
                            "restore could not read targets: 1 · {original}: {error}"
                        ));
                    }
                    Err(publish::Failure::PartialDirectory(error)) => messages.push(format!(
                        "restore directory interrupted: {original}: {error}"
                    )),
                    Err(publish::Failure::DirectoryIssues {
                        conflicts,
                        unreadable,
                    }) => {
                        for (label, issues) in [
                            ("restore directory kept conflicts", conflicts),
                            ("restore could not read targets", unreadable),
                        ] {
                            if issues.count == 0 {
                                continue;
                            }
                            let mut paths: Vec<_> = issues
                                .examples
                                .iter()
                                .map(|path| dest.join(path).display().to_string())
                                .collect();
                            let omitted = issues.count - paths.len();
                            if omitted > 0 {
                                paths.push(format!("… (+{omitted})"));
                            }
                            messages.push(format!(
                                "{label}: {} · {}",
                                issues.count,
                                paths.join(" · ")
                            ));
                        }
                    }
                    Err(publish::Failure::Io(error)) => {
                        if !interrupted {
                            messages.push(format!("restore failed for {original}: {error}"));
                        }
                    }
                }
            }
            #[cfg(not(windows))]
            messages.push(format!("restore failed for {original}: Windows required"));
            if crate::executor::cleanup_cancelled() {
                messages.push("restore cancelled".into());
                break;
            }
        }
    }

    if let Some(snap) = path_snapshot {
        restore_path_snapshot(snap, &mut messages);
    }

    // Import only the exact authenticated and validated bytes captured above.
    // A failed import is aggregated and the remaining exports still run: the
    // filesystem/PATH work already happened, and aborting here used to discard
    // every earlier success message and leave the retry in the same state.
    for (entry_dir, target, raw, view) in imports {
        if crate::executor::cleanup_cancelled() {
            messages.push("restore cancelled before remaining registry imports".into());
            break;
        }
        // Pin every staging ancestor as well as the file. A directory swap
        // must not redirect an elevated staging write or reg.exe's reopen.
        let _stage_pins = match crate::fsutil::create_dirs_pinned(&entry_dir) {
            Ok(pins) => pins,
            Err(e) => {
                messages.push(format!("registry import failed {}: {e}", target.display()));
                continue;
            }
        };
        let pinned = entry_dir.join(format!(
            "value.import.{}.{}.reg",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let mut opts = fs::OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            opts.share_mode(0x0000_0001); // FILE_SHARE_READ only
        }
        let mut pin = match opts.open(&pinned) {
            Ok(pin) => pin,
            Err(e) => {
                messages.push(format!("registry import failed {}: {e}", target.display()));
                continue;
            }
        };
        let staged = pin
            .write_all(&encode_reg_text(&raw))
            .and_then(|_| pin.flush());
        if let Err(write_err) = staged {
            drop(pin);
            let _ = fs::remove_file(&pinned);
            messages.push(format!(
                "registry import failed {}: reg import staging failed: {write_err}",
                target.display()
            ));
            continue;
        }
        let mut cmd = Command::new(crate::regops::sys_tool("reg.exe"));
        cmd.args(["import", &pinned.to_string_lossy(), view]);
        crate::regops::hide_console(&mut cmd);
        // A registry import can partially apply before it returns, so a timeout
        // must be reported as an incomplete import rather than retried blindly.
        let exists = |key: &str, value: Option<&str>| match value {
            Some(name) => {
                crate::regops::read_reg_value_bytes(key, name).map(|value| value.is_some())
            }
            None => crate::regops::key_present(key).ok_or("registry unavailable".into()),
        };
        let import_res = import_if_vacant(&target, &raw, view, exists, || {
            match crate::bounded_cmd::run_bounded(
                cmd,
                crate::bounded_cmd::REG_TOOL_TIMEOUT,
                crate::bounded_cmd::PROBE_OUTPUT_CAP,
            ) {
                crate::bounded_cmd::BoundedOutput::Finished { success: true, .. } => Ok(()),
                crate::bounded_cmd::BoundedOutput::Finished { .. } => Err(
                    crate::error::restore_reg_err(format!(
                        "reg import failed {}",
                        target.display()
                    ))
                    .to_ipc(),
                ),
                crate::bounded_cmd::BoundedOutput::TimedOut => Err(crate::error::restore_reg_err(
                    format!(
                        "reg import timed out {}; the registry may be partially updated, review before retrying",
                        target.display()
                    ),
                )
                .to_ipc()),
                crate::bounded_cmd::BoundedOutput::Failed(e) => Err(e),
            }
        });
        drop(pin);
        let _ = fs::remove_file(&pinned);
        match import_res {
            Ok(RegistryImport::Imported) => messages.push(format!("imported {}", target.display())),
            Ok(RegistryImport::Occupied) => {
                messages.push("skipped occupied registry target".into())
            }
            Err(e) => messages.push(format!("registry import failed {}: {e}", target.display())),
        }
    }

    Ok(messages)
}

#[derive(Debug, PartialEq, Eq)]
enum RegistryImport {
    Imported,
    Occupied,
}

/// A seal authenticates the backup, not the current destination. A previous
/// import may have applied only part of a key. Never replay it over that key.
/// This last check is not a transaction with other writers outside Remova.
fn import_if_vacant(
    target: &Path,
    raw: &str,
    view: &str,
    mut present: impl FnMut(&str, Option<&str>) -> Result<bool, String>,
    import: impl FnOnce() -> Result<(), String>,
) -> Result<RegistryImport, String> {
    let invalid = "registry restore destination could not be verified";
    let value_only = match target.file_name().and_then(|s| s.to_str()) {
        Some("value.reg") => true,
        Some("export.reg") => false,
        _ => return Err(invalid.into()),
    };
    let mut headers = raw.lines().map(str::trim).filter(|s| s.starts_with('['));
    let parse = |s: &str| -> Result<String, String> {
        let header = s
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .ok_or(invalid)?;
        let key = reg_hive_to_remova(header)?;
        let (hive, sub) = key.split_once('\\').ok_or(invalid)?;
        let alias = match (hive.to_ascii_uppercase().as_str(), view) {
            ("HKLM64" | "HKLM" | "HKLM32", "/reg:32") => "HKLM32",
            ("HKLM64" | "HKLM" | "HKLM32", "/reg:64") => "HKLM64",
            ("HKCU", "/reg:64") => "HKCU",
            _ => return Err(invalid.into()),
        };
        Ok(format!(r"{alias}\{sub}"))
    };
    let root = parse(headers.next().ok_or(invalid)?)?;
    let value = if value_only {
        if headers.next().is_some() {
            return Err(invalid.into());
        }
        let mut names = raw
            .lines()
            .map(str::trim)
            .filter(|s| s.starts_with(['"', '@']));
        let name = names
            .next()
            .and_then(reg_value_name)
            .filter(|name| !name.is_empty() && name != "@")
            .ok_or(invalid)?;
        if names.next().is_some() {
            return Err(invalid.into());
        }
        Some(name.replace(r"\\", r"\"))
    } else {
        let prefix = format!(r"{}\", root.to_lowercase());
        for child in headers {
            if !parse(child)?.to_lowercase().starts_with(&prefix) {
                return Err(invalid.into());
            }
        }
        None
    };
    if present(&root, value.as_deref())? {
        return Ok(RegistryImport::Occupied);
    }
    import().map(|()| RegistryImport::Imported)
}

#[test]
fn registry_restore_never_overwrites_an_occupied_or_unverified_destination() {
    for file in ["value.reg", "export.reg"] {
        for view in ["/reg:32", "/reg:64"] {
            let raw = r#"Windows Registry Editor Version 5.00

[HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\FixtureProduct]
"DisplayName"="Demo"
"#;
            for occupied in [Some(true), None, Some(false)] {
                let mut calls = 0;
                let result = import_if_vacant(
                    Path::new(file),
                    raw,
                    view,
                    |key, value| {
                        assert!(key.starts_with(if view == "/reg:32" {
                            "HKLM32\\"
                        } else {
                            "HKLM64\\"
                        }));
                        assert_eq!(value, (file == "value.reg").then_some("DisplayName"));
                        occupied.ok_or("unavailable".into())
                    },
                    || {
                        calls += 1;
                        Ok(())
                    },
                );
                assert_eq!(calls, usize::from(occupied == Some(false)));
                match occupied {
                    Some(false) => assert_eq!(result, Ok(RegistryImport::Imported)),
                    Some(true) => assert_eq!(result, Ok(RegistryImport::Occupied)),
                    None => assert!(result.is_err()),
                }
            }
        }
    }
}

/// Case-/slash-insensitive directory identity check (requested parent vs the
/// by-handle resolved path). Trailing separators and `\\?\` shapes normalize.
fn same_dir_path(a: &str, b: &Path) -> bool {
    // Win32 strips per-segment trailing dots/spaces when resolving,
    // and an 8.3 short-name request resolves to its LONG name by handle —
    // normalize segments and fall back to the OS long form before declaring a
    // redirect, or every `Users\RUNNER~1\...` restore is skipped.
    let norm = |s: &str| {
        s.replace('/', "\\")
            .to_lowercase()
            .trim_end_matches('\\')
            .split('\\')
            .map(|seg| seg.trim_end_matches(['.', ' ']))
            .collect::<Vec<_>>()
            .join("\\")
    };
    let Some(bs) = b.to_str() else {
        return false;
    };
    if norm(a) == norm(bs) {
        return true;
    }
    match crate::fsutil::long_path_form(b) {
        Some(long) => norm(a) == norm(&long),
        None => false,
    }
}

/// within one backup entry directory, prefer the single-value
/// `value.reg` over the whole-key `export.reg`. A directory-shaped decoy is
/// not a target (only real files restore).
pub(crate) fn pick_import_target(entry_dir: &Path) -> Option<PathBuf> {
    let value_reg = entry_dir.join("value.reg");
    if value_reg.is_file() {
        return Some(value_reg);
    }
    let export = entry_dir.join("export.reg");
    if export.is_file() {
        return Some(export);
    }
    None
}

pub(crate) fn validated_registry_import(raw: Vec<u8>) -> Result<(String, &'static str), String> {
    let text = validate_reg_bytes(raw)?;
    let view = registry_import_view(&text)?;
    Ok((text, view))
}

fn validate_reg_bytes(raw: Vec<u8>) -> Result<String, String> {
    // Whole-key exports come from `reg.exe export`, which writes UTF-16LE with a
    // BOM — a plain UTF-8 read fails outright and aborted the entire restore.
    // Transcode, then validate the very text we import.
    let text = decode_reg_text(raw)?;
    reg_content_allowed(&text)?;
    Ok(text)
}

/// Accept UTF-16LE (reg.exe native), UTF-8 with BOM and plain UTF-8; anything
/// else fails closed.
pub(crate) fn decode_reg_text(raw: Vec<u8>) -> Result<String, String> {
    if raw.starts_with(&[0xFF, 0xFE]) {
        // An odd byte count cannot be a complete UTF-16LE stream. Silently
        // dropping the trailing byte would hide a truncated registry export.
        if !raw[2..].len().is_multiple_of(2) {
            return Err("registry text has a truncated UTF-16 code unit".into());
        }
        let units: Vec<u16> = raw[2..]
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16(&units).map_err(|e| e.to_string());
    }
    if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8(raw[3..].to_vec()).map_err(|e| e.to_string());
    }
    String::from_utf8(raw).map_err(|e| e.to_string())
}

/// Encode `.reg` text the way `reg.exe` writes it: UTF-16LE with a BOM.
/// Without the BOM, `reg import` falls back to the ANSI code page and silently
/// corrupts non-ASCII key/value names while still reporting success.
pub(crate) fn encode_reg_text(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + text.len() * 2);
    out.extend_from_slice(&[0xFF, 0xFE]);
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

fn registry_import_view(text: &str) -> Result<&'static str, String> {
    let views: Vec<_> = text
        .lines()
        .filter_map(|line| line.trim().strip_prefix("; Remova registry view: "))
        .collect();
    match views.as_slice() {
        ["32"] => Ok("/reg:32"),
        ["64"] => Ok("/reg:64"),
        [] if !text.lines().any(|line| {
            line.trim()
                .to_ascii_uppercase()
                .starts_with("[HKEY_LOCAL_MACHINE\\")
        }) =>
        {
            Ok("/reg:64")
        }
        // Older machine exports do not bind a view. Never guess and silently
        // import a 32-bit backup into the 64-bit registry.
        [] => Err("seal:legacy_manual_restore_only".into()),
        _ => Err("seal:registry_snapshot_mismatch".into()),
    }
}

/// Parse `.reg` text and enforce the key-shape whitelist.
fn reg_content_allowed(raw: &str) -> Result<(), String> {
    let mut saw_header = false;
    let mut current_key: Option<String> = None;
    let mut current_is_run = false;
    let mut current_has_value = false;
    let mut current_has_delete = false;
    let mut current_values: Vec<String> = Vec::new();

    let flush = |key: &Option<String>,
                 is_run: bool,
                 has_value: bool,
                 has_delete: bool,
                 values: &[String]|
     -> Result<(), String> {
        let Some(k) = key else {
            return Ok(());
        };
        if has_delete {
            return Err(format!("reg import refused (key deletion): {k}"));
        }
        if is_run {
            // Run roots: value-level restores only — at least one named/default write, no bare key.
            if !has_value {
                return Err(format!("reg import refused (Run key without values): {k}"));
            }
            return Ok(());
        }
        // Value-level restores on keys whose whole-key deletion is protected by
        // `is_safe_to_delete_registry`. A `value.reg` carries a bare key header,
        // so validating it like a whole-key export used to abort every session
        // that contained one MuiCache or firewall value. The value names are
        // checked against the same rules the delete gate applies.
        if value_level_restore_allowed(k, values) {
            return Ok(());
        }
        crate::safety::is_safe_to_delete_registry(k).map_err(|e| format!("reg import refused: {e}"))
    };

    for line in raw.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if t.starts_with("Windows Registry Editor") || t.starts_with("REGEDIT") {
            saw_header = true;
            continue;
        }
        if t.starts_with('[') {
            flush(
                &current_key,
                current_is_run,
                current_has_value,
                current_has_delete,
                &current_values,
            )?;
            current_has_value = false;
            current_has_delete = false;
            current_values.clear();
            let body = t.trim_start_matches('[').trim_end_matches(']').trim();
            if body.is_empty() {
                return Err("reg import refused (empty key header)".into());
            }
            if let Some(stripped) = body.strip_prefix('-') {
                current_has_delete = true;
                current_key = Some(reg_hive_to_remova(stripped)?);
            } else {
                current_key = Some(reg_hive_to_remova(body)?);
            }
            let key_ref = current_key.as_deref().unwrap_or("");
            // Run/RunOnce roots are value-level restore targets only.
            current_is_run = !key_ref.contains('|') && crate::safety::is_allowed_run_key(key_ref);
            continue;
        }
        // Value / delete lines under the current key.
        if t.starts_with('-') {
            current_has_delete = true;
        } else if t.starts_with('@') || t.starts_with('"') {
            // `"Name"=-` / `@=-` are value-DELETION lines, not writes — a Run
            // root must not pass the value-write gate by carrying one.
            if is_reg_value_delete_line(t) {
                current_has_delete = true;
            } else {
                current_has_value = true;
                if let Some(name) = reg_value_name(t) {
                    current_values.push(name);
                }
            }
        }
    }
    flush(
        &current_key,
        current_is_run,
        current_has_value,
        current_has_delete,
        &current_values,
    )?;
    if !saw_header {
        return Err("reg import refused (missing REG header)".into());
    }
    if current_key.is_none() {
        return Err("reg import refused (no keys)".into());
    }
    Ok(())
}

/// `.reg` value-deletion syntax: `@=-` (default) and `"Name"=-` (named).
/// A quoted write whose data merely ends in `=-` (`"K"="x=-"`) is NOT a delete.
fn is_reg_value_delete_line(t: &str) -> bool {
    if let Some(rest) = t.strip_prefix("@=") {
        return rest == "-";
    }
    if let Some(rest) = t.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            return &rest[end + 1..] == "=-";
        }
    }
    false
}

/// Value name of a `.reg` write line: `@` for the default value, or the
/// quoted name. `None` for a line the parser does not recognize as a write.
fn reg_value_name(t: &str) -> Option<String> {
    if t.starts_with('@') {
        return Some("@".into());
    }
    let rest = t.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

/// Value-level restore allowance for keys whose *whole key* must never be
/// treated as deletable. Mirrors `safety::is_safe_to_delete_registry`: a bare
/// key header is valid only when the file carries named writes and none of
/// them is a deletion.
fn value_level_restore_allowed(key: &str, values: &[String]) -> bool {
    const MUICACHE: &str =
        r"HKCU\SOFTWARE\CLASSES\LOCAL SETTINGS\SOFTWARE\MICROSOFT\WINDOWS\SHELL\MUICACHE";
    const FIREWALL_SUFFIX: &str =
        r"\SYSTEM\CURRENTCONTROLSET\SERVICES\SHAREDACCESS\PARAMETERS\FIREWALLPOLICY\FIREWALLRULES";
    if values.is_empty() || values.iter().any(|v| v.trim().is_empty() || v == "@") {
        return false;
    }
    if key.eq_ignore_ascii_case(MUICACHE) {
        return values
            .iter()
            .all(|v| v.trim().to_lowercase().ends_with(".friendlyappname"));
    }
    ["HKLM", "HKLM64", "HKLM32"].iter().any(|hive| {
        let full = format!(r"{hive}{FIREWALL_SUFFIX}");
        key.eq_ignore_ascii_case(&full)
    })
}

/// Map `HKEY_*` headers in `.reg` files onto Remova hive aliases.
fn reg_hive_to_remova(key: &str) -> Result<String, String> {
    let k = key.trim().trim_matches('"');
    let up = k.to_uppercase();
    if up.strip_prefix("HKEY_LOCAL_MACHINE\\").is_some() {
        // Preserve original casing of the subkey via the original string.
        let orig_rest = &k["HKEY_LOCAL_MACHINE\\".len()..];
        return Ok(format!(r"HKLM64\{orig_rest}"));
    }
    if let Some(_rest) = up.strip_prefix("HKEY_CURRENT_USER\\") {
        let orig_rest = &k["HKEY_CURRENT_USER\\".len()..];
        return Ok(format!(r"HKCU\{orig_rest}"));
    }
    if up.starts_with("HKLM\\") || up.starts_with("HKLM64\\") || up.starts_with("HKLM32\\") {
        return Ok(k.to_string());
    }
    if up.starts_with("HKCU\\") {
        return Ok(k.to_string());
    }
    Err(format!("reg import refused (unsupported hive): {k}"))
}

fn snapshot_scopes(snapshot: &crate::backup::PathSnapshot) -> Vec<String> {
    if let Some(plan) = &snapshot.cleanup_plan {
        return plan.restore_scopes();
    }
    let mut scopes = snapshot
        .items
        .iter()
        .flat_map(path_restore_scopes)
        .collect::<Vec<_>>();
    scopes.sort();
    scopes.dedup();
    scopes
}

fn restore_path_snapshot(snapshot: crate::backup::PathSnapshot, messages: &mut Vec<String>) {
    if let Some(plan) = snapshot.cleanup_plan {
        use crate::regops::BackedPathRestore;
        messages.extend(plan.restore().into_iter().map(|result| match result {
            BackedPathRestore::Restored(scope) => format!("restored PATH scope: {scope}"),
            BackedPathRestore::AlreadyOriginal(scope) => {
                format!("PATH scope already matches backup: {scope}")
            }
            BackedPathRestore::Preserved(scope) => format!("skipped changed PATH scope: {scope}"),
            BackedPathRestore::Failed(scope, error) => {
                format!("PATH scope restore failed for {scope}: {error}")
            }
            BackedPathRestore::Cancelled => {
                "restore cancelled before remaining PATH entries".into()
            }
        }));
        return;
    }
    // Old snapshots did not record a typed raw value or removal positions.
    // Preserve their merge semantics and aggregate per-entry failures.
    for item in &snapshot.items {
        if crate::executor::cleanup_cancelled() {
            messages.push("restore cancelled before remaining PATH entries".into());
            break;
        }
        let scopes = path_restore_scopes(item);
        let scope_refs: Vec<_> = scopes.iter().map(String::as_str).collect();
        match crate::regops::restore_path_entry(&item.entry, &scope_refs) {
            Ok(true) => messages.push(format!("restored PATH entry {}", item.entry)),
            Ok(false) => messages.push(format!("PATH entry already present: {}", item.entry)),
            Err(error) => messages.push(format!("PATH restore failed for {}: {error}", item.entry)),
        }
    }
}

/// Prefer scopes recorded at backup; fall back to PATH strings in the snapshot; else User only.
fn path_restore_scopes(item: &crate::backup::PathSnapshotItem) -> Vec<String> {
    // a tampered `scopes` field must not unlock the system PATH —
    // Machine scope is honored only when the recorded snapshot actually
    // contained the entry in the Machine value.
    let machine_ok = crate::regops::path_contains_entry(&item.machine_path, &item.entry);
    let recorded: Vec<String> = item
        .scopes
        .iter()
        .filter(|s| !s.eq_ignore_ascii_case("Machine") || machine_ok)
        .cloned()
        .collect();
    if !recorded.is_empty() {
        return recorded;
    }
    let mut out = Vec::new();
    if crate::regops::path_contains_entry(&item.user_path, &item.entry) {
        out.push("User".into());
    }
    if crate::regops::path_contains_entry(&item.machine_path, &item.entry) {
        out.push("Machine".into());
    }
    if out.is_empty() {
        // never silently write Machine PATH when backup has no scope evidence.
        out.push("User".into());
    }
    out
}

pub fn list_sessions() -> Result<Vec<PathBuf>, String> {
    list_sessions_at(&crate::backup::backup_root())
}

fn list_sessions_at(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut out = vec![];
    match std::fs::symlink_metadata(root) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(crate::error::restore_err(e.to_string()).to_ipc()),
    }
    let _pins = crate::fsutil::pin_local_scan_path(root)
        .map_err(|e| crate::error::restore_err(e.to_string()).to_ipc())?;
    let rd = match root.read_dir() {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(crate::error::restore_err(e.to_string()).to_ipc()),
    };
    for entry in rd {
        // Another account's session may be unreadable (ACL/ownership). One
        // such entry must not hide every other restorable session.
        let Ok(entry) = entry else { continue };
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() && !crate::fsutil::is_reparse_point(&entry.path()) {
            out.push(entry.path());
        }
    }
    out.sort();
    out.reverse();
    Ok(out)
}

pub fn list_session_names() -> Result<Vec<String>, String> {
    list_session_names_at(&crate::backup::backup_root())
}

/// Restorable sessions only. A directory left behind by an aborted backup has
/// no seal, so offering it here produced a session the user could pick and
/// that then always failed with `seal:missing` for the whole 7-day retention.
fn list_session_names_at(root: &Path) -> Result<Vec<String>, String> {
    Ok(list_sessions_at(root)?
        .iter()
        .filter(|p| session_is_sealed(p))
        .filter_map(|p| p.file_name().map(|s| s.to_string_lossy().to_string()))
        .collect())
}

pub(crate) fn restore_reviewed(name: &str, version: &str) -> Result<Vec<String>, String> {
    restore_inner(&session_path(name)?, Some(version), |_| {})
}

#[cfg(test)]
pub fn restore_by_name(name: &str) -> Result<Vec<String>, String> {
    restore_session(&session_path(name)?)
}

fn session_path(name: &str) -> Result<PathBuf, String> {
    // Same session-name predicate as delete_session_by_name.
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains("..")
        || name.contains('/')
        || name.contains('\\')
        || name.contains(':')
        || !is_session_name(name)
    {
        return Err("invalid session name".into());
    }
    let root = crate::backup::backup_root();
    let path = root.join(name);
    if path.parent() != Some(root.as_path()) {
        return Err("invalid session name".into());
    }
    Ok(path)
}

#[derive(Debug, serde::Serialize)]
pub struct RestorePreviewEntry {
    pub target: String,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup_entry: Option<String>,
}

#[derive(Debug, serde::Serialize)]
pub struct RestorePreview {
    pub review_version: String,
    pub member_version: Option<String>,
    pub member_notice: Option<String>,
    pub name: String,
    pub files: usize,
    pub registry: usize,
    pub path_entries: usize,
    pub path_scopes: Vec<String>,
    pub existing: usize,
    pub resumable: usize,
    pub unavailable: usize,
    pub manual_file_restore: bool,
    pub files_need_newer_windows: bool,
    pub entries: Vec<RestorePreviewEntry>,
    pub size_kb: Option<u64>,
}

/// Advisory, bounded preview. Authorization and snapshots are checked using
/// the same inputs as restore. Individual payload bytes are checked at restore time.
/// Never create destination directories or stage/import registry data here.
pub(crate) const PREVIEW_CANCELLED: &str = "backup preview cancelled";

pub(crate) struct PendingPreview(RestorePreview, Option<members::Index>);

impl PendingPreview {
    pub(crate) fn deliver(mut self) -> RestorePreview {
        if let Some(index) = self.1 {
            match members::publish(index) {
                Ok(version) => self.0.member_version = Some(version),
                Err(reason) => self.0.member_notice = Some(reason),
            }
        }
        self.0
    }
}

pub(crate) fn prepare_preview(
    name: &str,
    cancelled: &std::sync::atomic::AtomicBool,
) -> Result<PendingPreview, String> {
    let stop = || cancelled.load(std::sync::atomic::Ordering::Acquire);
    if stop() {
        return Err(PREVIEW_CANCELLED.into());
    }
    preview_session_with_cancel(name, &session_path(name)?, stop)
}

#[cfg(test)]
pub(crate) fn preview_by_name_with_cancel(
    name: &str,
    cancelled: &std::sync::atomic::AtomicBool,
) -> Result<RestorePreview, String> {
    prepare_preview(name, cancelled).map(PendingPreview::deliver)
}
#[cfg(test)]
fn preview_by_name(name: &str) -> Result<RestorePreview, String> {
    preview_by_name_with_cancel(name, &Default::default())
}

#[cfg(test)]
fn preview_session(name: &str, session: &Path) -> Result<RestorePreview, String> {
    preview_session_with_cancel(name, session, || false).map(PendingPreview::deliver)
}

fn preview_session_with_cancel(
    name: &str,
    session: &Path,
    cancelled: impl Fn() -> bool,
) -> Result<PendingPreview, String> {
    if cancelled() {
        return Err(PREVIEW_CANCELLED.into());
    }
    let pins = crate::fsutil::pin_local_scan_path(session).map_err(|_| review::CHANGED)?;
    let inputs = validate_session(session, &cancelled)?;
    let (review_version, _seal_pin) = review::sealed(
        session,
        pins.last().ok_or(review::CHANGED)?,
        &inputs.seal,
        None,
    )?;
    #[cfg(windows)]
    let receipts = retry::Receipts::new(&inputs.seal);
    #[cfg(windows)]
    let files_need_newer_windows =
        !inputs.map.is_empty() && !publish::automatic_file_restore_supported();
    #[cfg(not(windows))]
    let files_need_newer_windows = false;
    #[cfg(windows)]
    let manual_file_restore =
        !inputs.map.is_empty() && (files_need_newer_windows || inputs.inventory.is_none());
    #[cfg(not(windows))]
    let manual_file_restore = false;
    let (index, member_notice) = if !manual_file_restore && !inputs.map.is_empty() {
        match members::index(session, name, &inputs, &cancelled) {
            Ok(id) => (Some(id), None),
            Err(reason) => (None, Some(reason)),
        }
    } else {
        (None, None)
    };
    let mut preview = RestorePreview {
        review_version,
        member_version: None,
        member_notice,
        name: name.into(),
        size_kb: crate::dirsize::walk_size_kb_unbudgeted_with_cancel(session, &cancelled),
        files: inputs.map.len(),
        registry: inputs.imports.len(),
        path_scopes: inputs
            .path_snapshot
            .as_ref()
            .map(snapshot_scopes)
            .unwrap_or_default(),
        path_entries: inputs
            .path_snapshot
            .as_ref()
            .map_or(0, |snapshot| snapshot.items.len()),
        existing: 0,
        resumable: 0,
        unavailable: 0,
        manual_file_restore,
        files_need_newer_windows,
        entries: vec![],
    };
    for (rel, target) in inputs.map {
        if cancelled() {
            return Err(PREVIEW_CANCELLED.into());
        }
        if !is_safe_map_rel(&rel) {
            return Err("seal:bad_backup_entry".into());
        }
        let source = session.join("files").join(&rel);
        let dest = Path::new(&target);
        let status = if manual_file_restore {
            "unverified"
        } else if crate::fsutil::is_reparse_point(&source) || crate::fsutil::is_reparse_point(dest)
        {
            "blocked"
        } else if !source.try_exists().unwrap_or(false) {
            // Stat errors (unplugged drive, denying ACL) degrade to
            // "missing" — same swallow-as-absent semantics as the
            // restore loop's `src.exists()` skip, so one unreadable
            // entry never disables the whole preview.
            "missing"
        } else if !crate::safety::is_safe_restore_target(dest)
            || crate::safety::looks_like_sync_conflict(&target)
            || inputs
                .seal
                .targets
                .binary_search(&crate::path_seal::normalize_target(&target))
                .is_err()
        {
            "blocked"
        } else if dest.try_exists().unwrap_or(true) {
            #[cfg(windows)]
            let resumable = receipts.can_resume(&rel, dest, &cancelled);
            #[cfg(not(windows))]
            let resumable = false;
            // An unreadable destination is reported as a conflict, never
            // as a free target — restore rechecks before writing.
            if resumable {
                "resumable"
            } else {
                "existing"
            }
        } else {
            "available"
        };
        preview.existing += usize::from(status == "existing");
        preview.resumable += usize::from(status == "resumable");
        preview.unavailable += usize::from(matches!(status, "blocked" | "missing" | "unverified"));
        if preview.entries.len() < 200 {
            preview.entries.push(RestorePreviewEntry {
                target,
                status,
                backup_entry: manual_file_restore.then(|| format!("files\\{rel}")),
            });
        }
    }
    if cancelled() {
        return Err(PREVIEW_CANCELLED.into());
    }
    Ok(PendingPreview(preview, index))
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SessionInfo {
    #[serde(default)]
    pub review_version: Option<String>,
    pub name: String,
    /// A local directory listed under the backup root, for manual inspection.
    pub folder: String,
    /// Older consumers can still read the field. New lists defer directory size
    /// until the selected session's preview.
    pub size_kb: Option<u64>,
    pub created_at: String,
    pub expires_at_unix: Option<u64>,
    /// Kept for callers that used the original restorable flag.
    pub sealed: bool,
    pub status: SessionStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    Verified,
    PendingVerification,
    Unsealed,
    RequiresAdmin,
    MissingMetadata,
    Unknown,
    Invalid,
    Legacy,
}

/// Legacy name-only callers still expect these sessions to pass full preflight.
fn session_is_sealed(dir: &Path) -> bool {
    validate_session(dir, || false).is_ok()
}

fn session_status(dir: &Path) -> SessionStatus {
    match fs::symlink_metadata(dir) {
        Ok(meta) if meta.is_dir() && !crate::fsutil::is_reparse_metadata(&meta) => {}
        Ok(_) => return SessionStatus::Invalid,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            return SessionStatus::RequiresAdmin
        }
        Err(_) => return SessionStatus::Unknown,
    }
    let check = crate::path_seal::verified_seal(dir)
        .and_then(|seal| session_metadata::check_session_metadata(dir, &seal, || false));
    match check.as_ref().map_err(String::as_str) {
        Ok(()) => SessionStatus::PendingVerification,
        Err("seal:missing") => match session_metadata::is_empty_unsealed_session(dir) {
            Ok(true) => SessionStatus::Unsealed,
            Ok(false) => SessionStatus::MissingMetadata,
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                SessionStatus::RequiresAdmin
            }
            Err(_) => SessionStatus::Unknown,
        },
        Err(
            "seal:map_missing"
            | "seal:file_manifest_missing"
            | "seal:path_snapshot_missing"
            | "seal:registry_snapshot_missing",
        ) => SessionStatus::MissingMetadata,
        Err("seal:legacy_manual_restore_only") => SessionStatus::Legacy,
        Err("seal:key_unavailable_requires_admin" | "seal:read_requires_admin") => {
            SessionStatus::RequiresAdmin
        }
        Err("seal:read" | "seal:metadata_unreadable") => SessionStatus::Unknown,
        Err(_) => SessionStatus::Invalid,
    }
}

/// List backup sessions with size (KB). Does NOT prune (read path is pure).
///
/// Every session directory is reported, with `sealed` telling the UI which ones
/// are restorable. `prune_old_sessions` still walks the unfiltered list, so an
/// aborted backup's leftover directory is aged out instead of accumulating.
pub fn list_session_info() -> Result<Vec<SessionInfo>, String> {
    list_session_info_at(&crate::backup::backup_root())
}

/// List backup sessions with size (KB). Does NOT prune (read path is pure).
///
/// Every session directory is reported, with `sealed` telling the UI which ones
/// are restorable. `prune_old_sessions` still walks the unfiltered list, so an
/// aborted backup's leftover directory is aged out instead of accumulating.
fn list_session_info_at(root: &Path) -> Result<Vec<SessionInfo>, String> {
    Ok(list_sessions_at(root)?
        .iter()
        .filter_map(|p| {
            let name = p.file_name()?.to_string_lossy().to_string();
            let status = session_status(p);
            let created_at = name.split('_').next().unwrap_or("").to_string();
            let expires_at_unix = session_expiry(p, &name, crate::constants::BACKUP_RETENTION_DAYS);
            let review_version = if status == SessionStatus::Unsealed {
                review::empty_listing(p)
            } else {
                None
            };
            Some(SessionInfo {
                review_version,
                name: name.clone(),
                folder: p.to_string_lossy().into_owned(),
                size_kb: None,
                created_at,
                expires_at_unix,
                sealed: status == SessionStatus::PendingVerification,
                status,
            })
        })
        .collect())
}

fn session_expiry(path: &Path, name: &str, days: u64) -> Option<u64> {
    if !is_session_name(name) {
        return None;
    }
    let created = name
        .split('_')
        .next()?
        .parse::<u64>()
        .ok()
        .filter(|ts| *ts > 0);
    let created = created.or_else(|| {
        fs::symlink_metadata(path)
            .ok()?
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .map(|elapsed| elapsed.as_secs())
    })?;
    created.checked_add(days.checked_mul(24 * 3600)?)
}

/// Delete backup sessions older than `days` (Safety Vault retention). Returns removed count.
pub fn prune_old_sessions(days: u64) -> usize {
    prune_old_sessions_at(days, None)
}

/// Same as [`prune_old_sessions`] with optional fixed `now` (unix secs) for tests.
pub fn prune_old_sessions_at(days: u64, now_override: Option<u64>) -> usize {
    let now = now_override.unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    });
    let mut removed = 0usize;
    let Ok(sessions) = list_sessions() else {
        return 0;
    };
    for p in sessions {
        let name = p
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        if !session_expiry(&p, &name, days).is_some_and(|expiry| expiry < now) {
            continue;
        }
        // Recheck eligibility under the same write lock as restore and backup.
        // A foreground write can take the lock between expired sessions.
        let _guard = crate::executor::CLEANUP_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if session_expiry(&p, &name, days).is_some_and(|expiry| expiry < now)
            && remove_confirmed_session(&p, None, None).is_ok()
        {
            removed += 1;
        }
    }
    removed
}

/// Delete one backup session by name. Path-traversal guarded.
/// Session names must match `^[0-9]{8}-[0-9]{6}` (`YYYYMMDD-HHMMSS…`).
#[cfg(test)]
pub fn delete_session_by_name(name: &str) -> Result<(), String> {
    delete_session_with_status(name, None)
}

#[cfg(test)]
fn delete_session_with_status(name: &str, expected: Option<SessionStatus>) -> Result<(), String> {
    delete_inner(name, expected, None)
}

pub(crate) fn delete_reviewed(
    name: &str,
    status: SessionStatus,
    version: &str,
) -> Result<(), String> {
    delete_inner(name, Some(status), Some(version))
}

fn delete_inner(
    name: &str,
    expected: Option<SessionStatus>,
    reviewed: Option<&str>,
) -> Result<(), String> {
    // Serialize with restore: deleting a session mid-restore leaves a partial
    // restore with no source to retry from.
    let _guard = crate::executor::wait_for_cleanup_lock(|| false).ok_or(review::CHANGED)?;
    let path = session_path(name)?;
    if !path.is_dir() {
        return Err("session not found".into());
    }
    remove_confirmed_session(&path, expected, reviewed)
}

/// Applies to explicit removal and retention. A missing seal cannot authorize
/// deleting any payload and a sealed session must pass its full preflight.
fn remove_confirmed_session(
    path: &Path,
    expected: Option<SessionStatus>,
    reviewed: Option<&str>,
) -> Result<(), String> {
    // A pending 1641 makes any deletion unsafe, exactly as it does for a
    // restore. Both callers hold the write lock here, so this is the one gate
    // for a manual delete and for the retention sweep: a shutdown that lands
    // halfway through a multi-file removal would leave a backup in pieces.
    if crate::executor::reboot::any_pending() {
        return Err(crate::executor::reboot::PENDING_MESSAGE.to_string());
    }
    match (session_status(path), expected) {
        (SessionStatus::Unsealed, None | Some(SessionStatus::Unsealed)) => {
            crate::fsutil::remove_empty_backup_session_checked(path, |root| {
                if let Some(expected) = reviewed {
                    if review::empty(path, root).as_deref() != Ok(expected)
                        || session_status(path) != SessionStatus::Unsealed
                    {
                        return Err(std::io::Error::other(review::CHANGED));
                    }
                }
                Ok(())
            })
            .map_err(|error| error.to_string())
        }
        (SessionStatus::PendingVerification, None | Some(SessionStatus::Verified)) => {
            #[cfg(windows)]
            let mut receipt_inputs = None;
            let mut seal_pin = None;
            crate::fsutil::remove_verified_backup_session(path, |root| {
                let inputs = validate_session(path, || false)?;
                if reviewed.is_some() {
                    seal_pin = Some(review::sealed(path, root, &inputs.seal, reviewed)?);
                }
                #[cfg(windows)]
                if inputs.path_snapshot.is_some()
                    || inputs.inventory.is_some() && !inputs.map.is_empty()
                {
                    receipt_inputs = Some((inputs.seal, inputs.map));
                }
                #[cfg(not(windows))]
                let _ = inputs;
                Ok(())
            })?;
            #[cfg(windows)]
            if let Some((seal, map)) = receipt_inputs {
                retry::remove_session_receipts(&seal, map.into_keys());
            }
            Ok(())
        }
        _ => Err("backup session status changed or could not be verified; files were kept".into()),
    }
}

/// Backup map keys are opaque `{digest}_{name}` tokens written by backup — one path segment only.
fn is_safe_map_rel(rel: &str) -> bool {
    if rel.is_empty() || rel == "." || rel == ".." {
        return false;
    }
    // Separators and drive markers are rejected outright, so a lone segment
    // can never traverse. `..` inside a name (e.g. "a..b.txt") is a legal
    // NTFS file name and must stay previewable/restorable.
    if rel.contains('/') || rel.contains('\\') || rel.contains(':') {
        return false;
    }
    if rel.starts_with('~') {
        return false;
    }
    true
}

/// `YYYYMMDD-HHMMSS` prefix (digits only, fixed widths).
fn is_session_name(name: &str) -> bool {
    // Legacy `YYYYMMDD-HHMMSS…` (optionally followed by `_extra`).
    let b = name.as_bytes();
    if b.len() >= 15
        && b[..8].iter().all(|c| c.is_ascii_digit())
        && b[8] == b'-'
        && (9..15).all(|i| b[i].is_ascii_digit())
    {
        return true;
    }
    // create_session format: `{unix_secs}_{safe}` (see prune_old_sessions).
    if let Some((ts, rest)) = name.split_once('_') {
        return !ts.is_empty()
            && ts.chars().all(|c| c.is_ascii_digit())
            && !rest.is_empty()
            && rest
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    }
    false
}

#[cfg(test)]
mod tests {
    #[test]
    fn preview_rejects_invalid_names_without_loading_a_session() {
        for name in ["", ".", "..", "123_../../escape", "123_bad:name"] {
            assert_eq!(
                super::preview_by_name(name).unwrap_err(),
                "invalid session name"
            );
        }
    }
    #[test]
    fn a_pending_reboot_blocks_restore_before_validation_or_writes() {
        crate::executor::reboot::reset_for_test();
        crate::executor::reboot::mark_pending("source\u{0}key\u{0}App");
        let missing = std::path::Path::new("does-not-exist");
        assert_eq!(
            super::restore_session(missing).unwrap_err(),
            crate::executor::reboot::PENDING_MESSAGE
        );
        crate::executor::reboot::reset_for_test();
    }

    #[test]
    fn registry_import_requires_authenticated_machine_view() {
        let machine =
            "Windows Registry Editor Version 5.00\n[HKEY_LOCAL_MACHINE\\SOFTWARE\\Vendor]";
        assert!(super::registry_import_view(machine).is_err());
        for (n, expected) in [("32", "/reg:32"), ("64", "/reg:64")] {
            assert_eq!(
                super::registry_import_view(&format!("; Remova registry view: {n}\n{machine}"))
                    .unwrap(),
                expected
            );
        }
        assert!(super::registry_import_view(
            "; Remova registry view: 32\n; Remova registry view: 64"
        )
        .is_err());
        assert_eq!(
            super::registry_import_view("[HKEY_CURRENT_USER\\Software\\Vendor]").unwrap(),
            "/reg:64"
        );
    }
    use super::*;
    use std::fs;

    #[test]
    fn validate_reg_import_accepts_utf16le_export() {
        let tmp = std::env::temp_dir().join(format!("remova_reg16_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let p = tmp.join("export.reg");
        let text = "Windows Registry Editor Version 5.00\r\n\r\n[HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run]\r\n\"RemovaTest\"=\"C:\\\\x.exe\"\r\n";
        // reg.exe native form: UTF-16LE with BOM — must decode and validate.
        let mut bytes: Vec<u8> = vec![0xFF, 0xFE];
        bytes.extend(text.encode_utf16().flat_map(|u| u.to_le_bytes()));
        std::fs::write(&p, &bytes).unwrap();
        let out = super::validate_reg_bytes(std::fs::read(&p).unwrap()).unwrap();
        assert!(out.starts_with("Windows Registry Editor"), "{out}");
        // UTF-8 with BOM is accepted too.
        let mut utf8bom: Vec<u8> = vec![0xEF, 0xBB, 0xBF];
        utf8bom.extend_from_slice(text.as_bytes());
        std::fs::write(&p, &utf8bom).unwrap();
        assert!(super::validate_reg_bytes(std::fs::read(&p).unwrap()).is_ok());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn reg_text_is_encoded_as_utf16le_with_bom() {
        let text = "Windows Registry Editor Version 5.00\r\n[HKEY_CURRENT_USER\\Software\\测试]\r\n\"名称\"=\"值\"\r\n";
        let bytes = super::encode_reg_text(text);
        assert_eq!(&bytes[..2], &[0xFF, 0xFE]);
        assert_eq!(super::decode_reg_text(bytes).unwrap(), text);
    }

    #[test]
    fn value_level_restores_are_allowed_for_muicache_and_firewall() {
        let muicache = "Windows Registry Editor Version 5.00\r\n\r\n[HKEY_CURRENT_USER\\Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\Shell\\MuiCache]\r\n\"C:\\\\Apps\\\\Demo\\\\demo.exe.FriendlyAppName\"=\"Demo\"\r\n";
        assert!(super::reg_content_allowed(muicache).is_ok());
        // The whole key or a non-FriendlyAppName value is still refused.
        let bare = "Windows Registry Editor Version 5.00\r\n\r\n[HKEY_CURRENT_USER\\Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\Shell\\MuiCache]\r\n";
        assert!(super::reg_content_allowed(bare).is_err());
        let wrong =
            "Windows Registry Editor Version 5.00\r\n\r\n[HKEY_CURRENT_USER\\Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\Shell\\MuiCache]\r\n\"C:\\\\x.exe\"=\"x\"\r\n";
        assert!(super::reg_content_allowed(wrong).is_err());

        let firewall = "Windows Registry Editor Version 5.00\r\n\r\n[HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Services\\SharedAccess\\Parameters\\FirewallPolicy\\FirewallRules]\r\n\"Demo Rule\"=\"v2.10|Action=Allow\"\r\n";
        assert!(super::reg_content_allowed(firewall).is_ok());
        let firewall_bare = "Windows Registry Editor Version 5.00\r\n\r\n[HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Services\\SharedAccess\\Parameters\\FirewallPolicy\\FirewallRules]\r\n";
        assert!(super::reg_content_allowed(firewall_bare).is_err());
    }

    #[test]
    fn map_rel_rejects_traversal_and_absolute() {
        assert!(super::is_safe_map_rel("abc123_file.txt"));
        assert!(super::is_safe_map_rel("abc123_a..b.txt"));
        assert!(!super::is_safe_map_rel(""));
        assert!(!super::is_safe_map_rel(".."));
        assert!(!super::is_safe_map_rel("../evil"));
        assert!(!super::is_safe_map_rel("a/b"));
        assert!(!super::is_safe_map_rel(r"a\b"));
        assert!(!super::is_safe_map_rel(r"C:\Windows\evil"));
    }

    #[test]
    fn restore_order_groups_files_by_destination_parent() {
        let mut map = std::collections::BTreeMap::new();
        map.insert("hash-z".to_string(), r"C:\App\z.bin".to_string());
        map.insert("hash-a".to_string(), r"D:\Other\a.bin".to_string());
        map.insert("hash-b".to_string(), r"C:\App\b.bin".to_string());
        let ordered: Vec<&str> = super::restore_order(&map)
            .into_iter()
            .map(|(_, original)| original.as_str())
            .collect();
        assert_eq!(
            ordered,
            vec![r"C:\App\b.bin", r"C:\App\z.bin", r"D:\Other\a.bin"]
        );
    }

    #[test]
    fn restore_missing_session_errors() {
        let p = std::env::temp_dir().join("remova_no_such_session_xyz");
        assert!(restore_session(&p).is_err());
    }

    #[test]
    fn a_cancelled_restore_leaves_the_cleanup_queue_before_the_lock_releases() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        for queued in [false, true] {
            let fixture = crate::test_support::TempDir::new("queued_restore");
            let path = fixture.join("unopened-restore-fixture");
            let target = path.clone();
            let held = crate::executor::CLEANUP_LOCK
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let flag = Arc::new(AtomicBool::new(false));
            let worker_flag = flag.clone();
            let outcome = crate::test_support::cancel_during_wait(
                held,
                queued,
                std::time::Duration::from_millis(500),
                move || {
                    crate::executor::with_operation_cancellation(worker_flag, || {
                        restore_session(&target)
                    })
                },
                || flag.store(true, Ordering::Release),
            );
            assert_eq!(outcome.unwrap_err(), "restore cancelled before any changes");
            assert!(!path.exists());
        }
    }

    /// `backup_batch` creates the session directory and then can return
    /// `Err` before `write_seal`, leaving an unsealed directory on disk. It was
    /// offered as a restore target and then always failed with `seal:missing`
    /// for the whole 7-day retention window.
    #[test]
    fn unsealed_sessions_are_reported_but_never_offered_for_restore() {
        let root = crate::test_support::TempDir::new("unsealed");
        // The shape an aborted backup leaves behind: `files/` + `registry/`,
        // no seal.
        let aborted = root.join("1700000000_aborted");
        fs::create_dir_all(aborted.join("files")).unwrap();
        fs::create_dir_all(aborted.join("registry")).unwrap();
        fs::write(aborted.join("files/some.txt"), b"partial").unwrap();
        // A directory that is not even a session shape.
        let junk = root.join("1700000001_not_a_session");
        fs::create_dir_all(&junk).unwrap();

        let info = super::list_session_info_at(&root).unwrap();
        assert_eq!(info.len(), 2, "both directories are still reported");
        for session in &info {
            assert!(
                !session.sealed,
                "{} has no seal and must be reported as unrestorable",
                session.name
            );
        }
        // The restore selector must offer neither.
        assert!(super::list_session_names_at(&root).unwrap().is_empty());
        // Retention must still see them, or aborted leftovers would accumulate.
        // `prune_old_sessions_at` reads `list_sessions()` = `list_sessions_at(
        // backup_root())`, i.e. the same unfiltered list.
        assert_eq!(super::list_sessions_at(&root).unwrap().len(), 2);
    }

    #[test]
    fn backup_listing_reports_the_same_expiry_used_for_legacy_retention() {
        let temp = crate::test_support::TempDir::new("legacy_backup_expiry");
        let legacy = temp.subdir("20250101-120000_legacy");
        let days = crate::constants::BACKUP_RETENTION_DAYS;
        let modified = fs::symlink_metadata(&legacy)
            .unwrap()
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let expiry = modified + days * 24 * 3600;
        assert_eq!(
            session_expiry(&legacy, "20250101-120000_legacy", days),
            Some(expiry)
        );
        let records = list_session_info_at(temp.path()).unwrap();
        assert_eq!(records[0].expires_at_unix, Some(expiry));
    }

    #[test]
    fn prune_old_sessions_removes_aged_dirs() {
        let _guard = crate::backup::lock_backup_env();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tmp =
            std::env::temp_dir().join(format!("remova_prune_{}_{}", std::process::id(), nanos));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        // Self-restoring. The comment that used to sit here ("do not remove_var
        // here ... no other test needs the default root") was wrong: another test
        // had already installed its own override, and leaving ours set — or
        // removing it outright — silently repointed that test at ProgramData.
        let _set = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", &tmp);
        let root = crate::backup::backup_root();
        assert_eq!(root, tmp);
        let now = 1_700_000_000u64;
        let old = root.join(format!("{}_prune_test_old", now - 30 * 24 * 3600));
        let fresh = root.join(format!("{}_prune_test_fresh", now - 24 * 3600));
        let _ = fs::create_dir_all(&old);
        let _ = fs::create_dir_all(&fresh);
        let removed = super::prune_old_sessions_at(7, Some(now));
        assert!(removed >= 1);
        assert!(!old.exists());
        assert!(fresh.exists());
        delete_session_by_name(fresh.file_name().unwrap().to_str().unwrap()).unwrap();
        assert!(!fresh.exists());
        // Do not remove_var here : the guard serializes env access; the
        // process exits after the suite and no other test needs the default root.
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    #[cfg(windows)]
    fn session_delete_and_retention_refuse_junction_ancestors() {
        let _lock = crate::backup::lock_backup_env();
        let saved = crate::test_support::EnvVar::remove("REMOVA_BACKUP_DIR");
        let root = std::env::temp_dir().join(format!(
            "remova-session-parent-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let target = root.join("target");
        let session = target.join("Backup/1700000000_fixture");
        fs::create_dir_all(&session).unwrap();
        fs::write(session.join("sentinel"), b"preserved").unwrap();
        let alias = root.join("alias");
        let status = std::process::Command::new(crate::regops::sys_tool("cmd.exe"))
            .args(["/c", "mklink", "/J"])
            .arg(&alias)
            .arg(&target)
            .status()
            .unwrap();
        assert!(status.success());
        // Self-restoring, and dropped only when this scope ends: the alias is a
        // junction, so the override must not outlive the directory it points at.
        let _alias_env =
            crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", alias.join("Backup"));
        assert!(delete_session_by_name("1700000000_fixture").is_err());
        assert_eq!(prune_old_sessions_at(0, Some(1_800_000_000)), 0);
        assert_eq!(fs::read(session.join("sentinel")).unwrap(), b"preserved");
        drop(_alias_env);
        drop(saved);
        fs::remove_dir(alias).unwrap();
        crate::fsutil::remove_tree_no_reparse(&root).unwrap();
    }

    fn seal_file_fixture(
        session: &Path,
        map: &std::collections::BTreeMap<String, String>,
        snapshots: &std::collections::BTreeMap<String, String>,
        files: &[&str],
    ) {
        let digests = files
            .iter()
            .map(|name| {
                let relative = format!("files/{name}");
                let digest =
                    crate::path_seal::publication_file_digest(&session.join(&relative)).unwrap();
                (relative, digest)
            })
            .collect();
        crate::path_seal::write_seal_with_files(session, "", map, snapshots, Some(digests))
            .unwrap();
    }

    #[test]
    fn restore_file_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("remova_restore_rt_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let seals = tmp.join("seals");
        fs::create_dir_all(&seals).unwrap();
        let _g = crate::path_seal::test_lock();
        crate::path_seal::set_seals_root_for_tests(Some(seals));
        let sess = tmp.join("sess");
        let files = sess.join("files");
        fs::create_dir_all(&files).unwrap();
        let orig = tmp.join("orig\\file.txt");
        fs::create_dir_all(orig.parent().unwrap()).unwrap();
        let rel = "abc_file.txt";
        fs::write(files.join(rel), b"hello-backup").unwrap();
        let mut map = std::collections::BTreeMap::new();
        map.insert(rel.to_string(), orig.to_string_lossy().to_string());
        fs::write(
            files.join("path_map.json"),
            serde_json::to_string(&map).unwrap(),
        )
        .unwrap();
        // The older inline digest format remains restorable.
        seal_file_fixture(&sess, &map, &Default::default(), &[rel]);
        let msgs = restore_session(&sess).unwrap();
        assert!(msgs.iter().any(|m| m.contains("restored")), "{msgs:?}");
        assert_eq!(fs::read_to_string(&orig).unwrap(), "hello-backup");
        // a tampered map is refused wholesale; the restored file stays intact
        fs::write(files.join("path_map.json"), b"{}").unwrap();
        assert_eq!(restore_session(&sess).unwrap_err(), "seal:map_mismatch");
        assert_eq!(fs::read_to_string(&orig).unwrap(), "hello-backup");
        crate::path_seal::set_seals_root_for_tests(None);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn preview_reports_counts_and_caps_entries() {
        let tmp = std::env::temp_dir().join(format!("remova_restore_pv_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let seals = tmp.join("seals");
        fs::create_dir_all(&seals).unwrap();
        let _g = crate::path_seal::test_lock();
        crate::path_seal::set_seals_root_for_tests(Some(seals));
        let sess = tmp.join("sess");
        let files = sess.join("files");
        fs::create_dir_all(&files).unwrap();
        let orig = tmp.join("orig\\file.txt");
        fs::create_dir_all(orig.parent().unwrap()).unwrap();
        fs::write(&orig, b"hello").unwrap();
        // both backup sources exist; aaa's destination is absent (available),
        // abc's destination exists (existing), the 205 missing_* rows have
        // no backup source at all.
        fs::write(files.join("aaa_fresh.txt"), b"fresh").unwrap();
        fs::write(files.join("abc_file.txt"), b"hello-backup").unwrap();
        let missing = tmp.join("not-created").join("missing.txt");
        let fresh = tmp.join("not-created").join("fresh.txt");
        let mut map = std::collections::BTreeMap::new();
        map.insert(
            "aaa_fresh.txt".to_string(),
            fresh.to_string_lossy().to_string(),
        );
        map.insert(
            "abc_file.txt".to_string(),
            orig.to_string_lossy().to_string(),
        );
        for i in 0..205 {
            map.insert(
                format!("missing_{i}"),
                missing.to_string_lossy().to_string(),
            );
        }
        fs::write(
            files.join("path_map.json"),
            serde_json::to_string(&map).unwrap(),
        )
        .unwrap();
        seal_file_fixture(
            &sess,
            &map,
            &Default::default(),
            &["aaa_fresh.txt", "abc_file.txt"],
        );
        let preview = preview_session("sess", &sess).unwrap();
        assert_eq!(preview.files, 207);
        assert_eq!(preview.entries.len(), 200);
        assert_eq!(preview.existing, 1);
        assert_eq!(preview.unavailable, 205);
        // the cap keeps the dictionary-first targets: the available and
        // existing rows stay reachable ahead of the missing crowd.
        assert!(preview.entries.iter().any(|e| e.status == "available"));
        assert!(preview
            .entries
            .iter()
            .any(|e| e.status == "existing" && e.target == orig.to_string_lossy()));
        // preview is read-only: no destination parents are created.
        assert_eq!(fs::read(&orig).unwrap(), b"hello");
        assert!(!missing.parent().unwrap().exists());
        fs::write(files.join("path_map.json"), b"{}").unwrap();
        assert_eq!(
            preview_session("sess", &sess).unwrap_err(),
            "seal:map_mismatch"
        );
        assert_eq!(fs::read_to_string(&orig).unwrap(), "hello");
        crate::path_seal::set_seals_root_for_tests(None);
        let _ = fs::remove_dir_all(&tmp);
    }

    /// A legal NTFS name containing `..` must keep its session fully
    /// previewable and restorable.
    #[test]
    fn preview_and_restore_accept_dotdot_inside_names() {
        let tmp = std::env::temp_dir().join(format!("remova_restore_dd_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let seals = tmp.join("seals");
        fs::create_dir_all(&seals).unwrap();
        let _g = crate::path_seal::test_lock();
        crate::path_seal::set_seals_root_for_tests(Some(seals));
        let sess = tmp.join("1700000000_dd");
        let files = sess.join("files");
        fs::create_dir_all(&files).unwrap();
        let dest = tmp.join("dest");
        fs::create_dir_all(&dest).unwrap();
        let target = dest.join("a..b.txt");
        fs::write(&target, b"old").unwrap();
        let rel = "abc_a..b.txt";
        fs::write(files.join(rel), b"dd").unwrap();
        let mut map = std::collections::BTreeMap::new();
        map.insert(rel.to_string(), target.to_string_lossy().to_string());
        fs::write(
            files.join("path_map.json"),
            serde_json::to_string(&map).unwrap(),
        )
        .unwrap();
        seal_file_fixture(&sess, &map, &Default::default(), &[rel]);
        let preview = preview_session("sess", &sess).unwrap();
        assert_eq!(preview.files, 1);
        assert_eq!(preview.entries[0].status, "existing");
        let rows = restore_session(&sess).unwrap();
        assert!(
            rows.iter()
                .any(|row| row.starts_with("skipped existing restore target: ")),
            "{rows:?}"
        );
        assert_eq!(fs::read(&target).unwrap(), b"old");
        fs::remove_file(&target).unwrap();
        let msgs = restore_session(&sess).unwrap();
        assert!(msgs.iter().any(|m| m.contains("restored")), "{msgs:?}");
        assert_eq!(fs::read(&target).unwrap(), b"dd");
        crate::path_seal::set_seals_root_for_tests(None);
        let _ = fs::remove_dir_all(&tmp);
    }

    /// A destination whose stat fails (unplugged drive, denying ACL — here a
    /// deterministic std-level stat error) must degrade to a conflict row,
    /// never abort the whole preview.
    #[test]
    fn preview_treats_unreadable_destinations_as_conflicts() {
        let tmp = std::env::temp_dir().join(format!("remova_restore_ds_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let seals = tmp.join("seals");
        fs::create_dir_all(&seals).unwrap();
        let _g = crate::path_seal::test_lock();
        crate::path_seal::set_seals_root_for_tests(Some(seals));
        let sess = tmp.join("1700000000_ds");
        let files = sess.join("files");
        fs::create_dir_all(&files).unwrap();
        // Interior NUL makes every stat return InvalidInput — a std-level
        // stand-in for stat errors that are not NotFound.
        let dest = format!("{}\u{0000}child.txt", tmp.join("blocker").to_string_lossy());
        let rel = "abc_child.txt";
        fs::write(files.join(rel), b"payload").unwrap();
        let mut map = std::collections::BTreeMap::new();
        map.insert(rel.to_string(), dest);
        fs::write(
            files.join("path_map.json"),
            serde_json::to_string(&map).unwrap(),
        )
        .unwrap();
        seal_file_fixture(&sess, &map, &Default::default(), &[rel]);
        let preview = preview_session("sess", &sess).unwrap();
        assert_eq!(preview.files, 1);
        assert_eq!(preview.entries[0].status, "existing");
        assert_eq!(preview.existing, 1);
        crate::path_seal::set_seals_root_for_tests(None);
        let _ = fs::remove_dir_all(&tmp);
    }

    /// missing seal skips the entry (partial restore), never silently writes.
    #[test]
    fn restore_skips_unsealed_library_target() {
        let tmp = std::env::temp_dir().join(format!("remova_restore_seal_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let seals = tmp.join("seals");
        std::fs::create_dir_all(&seals).unwrap();
        let _g = crate::path_seal::test_lock();
        crate::path_seal::set_seals_root_for_tests(Some(seals.clone()));

        let sess = tmp.join("1700000000_sealme");
        let files = sess.join("files");
        fs::create_dir_all(&files).unwrap();
        let dest = tmp.join("Documents").join("App").join("f.txt");
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::write(files.join("abc_f.txt"), b"payload").unwrap();
        let mut map = std::collections::BTreeMap::new();
        map.insert("abc_f.txt".to_string(), dest.to_string_lossy().to_string());
        let map_json = serde_json::to_string_pretty(&map).unwrap();
        fs::write(files.join("path_map.json"), &map_json).unwrap();

        // Unsealed → skip + warn (Ok), file must not appear.
        assert!(restore_session(&sess).unwrap_err().contains("seal:missing"));
        assert!(!dest.exists(), "unsealed target must not be written");

        // A seal with a matching file digest allows restore.
        seal_file_fixture(&sess, &map, &Default::default(), &["abc_f.txt"]);
        assert!(
            crate::path_seal::target_sealed(&sess, &map, &dest.to_string_lossy()),
            "seal must accept the recorded target"
        );
        let msgs = restore_session(&sess).unwrap();
        assert!(msgs.iter().any(|m| m.contains("restored")));
        assert_eq!(fs::read_to_string(&dest).unwrap(), "payload");

        crate::path_seal::set_seals_root_for_tests(None);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn path_restore_scopes_prefer_recorded() {
        use crate::backup::PathSnapshotItem;
        let item = PathSnapshotItem {
            entry: r"C:\tools\foo".into(),
            scopes: vec!["User".into()],
            user_path: r"C:\other".into(),
            machine_path: String::new(),
        };
        assert_eq!(super::path_restore_scopes(&item), vec!["User".to_string()]);

        let empty_scopes = PathSnapshotItem {
            entry: r"C:\tools\foo".into(),
            scopes: vec![],
            user_path: r"C:\tools\foo;C:\Windows".into(),
            machine_path: r"C:\Windows".into(),
        };
        assert_eq!(
            super::path_restore_scopes(&empty_scopes),
            vec!["User".to_string()]
        );

        let none = PathSnapshotItem {
            entry: r"C:\tools\foo".into(),
            scopes: vec![],
            user_path: String::new(),
            machine_path: String::new(),
        };
        // no evidence → User only.
        assert_eq!(super::path_restore_scopes(&none), vec!["User".to_string()]);
    }

    #[test]
    fn restore_session_reads_path_snapshot_without_mutating_system_path() {
        // Pure merge helpers + snapshot parse — do not call restore_path_entry (would write PATH).
        use crate::regops::{merge_path_entry, path_contains_entry};
        assert!(path_contains_entry(r"C:\a;C:\b", r"c:\b\"));
        assert!(!path_contains_entry(r"C:\a", r"C:\b"));
        assert_eq!(merge_path_entry(r"C:\a;C:\b", r"C:\b"), None);
        assert_eq!(
            merge_path_entry(r"C:\a", r"C:\b"),
            Some(r"C:\a;C:\b".to_string())
        );

        let tmp = std::env::temp_dir().join(format!("remova_path_snap_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let snap = crate::backup::PathSnapshot {
            items: vec![crate::backup::PathSnapshotItem {
                entry: r"C:\vendor\tool".into(),
                scopes: vec!["User".into()],
                user_path: r"C:\vendor\tool;C:\Windows".into(),
                machine_path: r"C:\Windows".into(),
            }],
            ..Default::default()
        };
        fs::write(
            tmp.join("path.json"),
            serde_json::to_string_pretty(&snap).unwrap(),
        )
        .unwrap();
        let raw = fs::read_to_string(tmp.join("path.json")).unwrap();
        let back: crate::backup::PathSnapshot = serde_json::from_str(&raw).unwrap();
        assert_eq!(back.items.len(), 1);
        assert_eq!(back.items[0].entry, r"C:\vendor\tool");
        assert_eq!(super::path_restore_scopes(&back.items[0]), vec!["User"]);
        let _ = fs::remove_dir_all(&tmp);
    }

    /// a PATH entry that cannot be restored is aggregated with its real
    /// cause and the session continues — the file write-back must never leave
    /// the registry import undone because one PATH entry failed.
    #[cfg(windows)]
    #[test]
    fn path_restore_failure_is_aggregated_and_continues() {
        let tmp =
            std::env::temp_dir().join(format!("remova_restore_pathfail_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let seals = tmp.join("seals");
        // TestStore owns the seal-root override AND its lock; taking test_lock
        // separately here would deadlock.
        let _store = crate::path_seal::TestStore::new(seals);
        let sess = tmp.join("sess");
        let files = sess.join("files");
        fs::create_dir_all(&files).unwrap();
        let orig = tmp.join("orig\\file.txt");
        fs::create_dir_all(orig.parent().unwrap()).unwrap();
        let rel = "abc_file.txt";
        fs::write(files.join(rel), b"hello-backup").unwrap();
        let mut map = std::collections::BTreeMap::new();
        map.insert(rel.to_string(), orig.to_string_lossy().to_string());
        fs::write(
            files.join("path_map.json"),
            serde_json::to_string(&map).unwrap(),
        )
        .unwrap();
        // A PATH snapshot whose single entry cannot be restored.
        let snap = crate::backup::PathSnapshot {
            items: vec![crate::backup::PathSnapshotItem {
                entry: r"C:\RemovaNoSuchVendor\bin".into(),
                scopes: vec!["User".into()],
                user_path: String::new(),
                machine_path: String::new(),
            }],
            ..Default::default()
        };
        let path_bytes = serde_json::to_vec(&snap).unwrap();
        fs::write(sess.join("path.json"), &path_bytes).unwrap();
        let mut digests = std::collections::BTreeMap::new();
        digests.insert(
            "path.json".to_string(),
            crate::path_seal::map_digest(&path_bytes),
        );
        seal_file_fixture(&sess, &map, &digests, &[rel]);

        // Force every PATH read to fail so restore_path_entry errors per
        // scope. The mock must be INSTALLED (not merely cleared): with no mock
        // state the reader falls through to the real registry. The reset guard
        // clears it even if an assertion below panics.
        let _mock = crate::regops::path_mock::lock_mock();
        let _reset = crate::regops::path_mock::reset_on_drop();
        crate::regops::path_mock::install(r"C:\Windows", r"C:\Windows");
        crate::regops::path_mock::set_fail_read(true);
        let msgs = restore_session(&sess).unwrap();

        assert!(
            msgs.iter().any(|m| m.contains("restored")),
            "the file write-back must still happen: {msgs:?}"
        );
        assert!(
            msgs.iter()
                .any(|m| { m.contains(r"PATH restore failed for C:\RemovaNoSuchVendor\bin") }),
            "the PATH failure must be aggregated with its entry and real cause: {msgs:?}"
        );
        assert_eq!(fs::read_to_string(&orig).unwrap(), "hello-backup");
        // An older seal without file digests can still verify the PATH snapshot.
        fs::remove_file(&orig).unwrap();
        crate::path_seal::write_seal(&sess, "", &map, &digests).unwrap();
        let msgs = restore_session(&sess).unwrap();
        assert!(
            msgs.iter()
                .any(|m| m.starts_with("skipped backup entry with no recorded digest: ")),
            "{msgs:?}"
        );
        assert!(
            msgs.iter()
                .any(|m| m.contains(r"PATH restore failed for C:\RemovaNoSuchVendor\bin")),
            "{msgs:?}"
        );
        assert!(!orig.exists());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn delete_session_requires_timestamp_name() {
        // Only `YYYYMMDD-HHMMSS…` session folders are deletable by name.
        assert!(super::is_session_name("20260922-120000"));
        assert!(super::is_session_name("20260922-120000_extra"));
        assert!(!super::is_session_name(""));
        assert!(!super::is_session_name("2026092-120000"));
        assert!(!super::is_session_name("20260922120000"));
        assert!(!super::is_session_name("20260922-12000"));
        assert!(!super::is_session_name("abcdefgh-ijklmn"));
        assert!(crate::restore::delete_session_by_name("not-a-session").is_err());
        assert!(crate::restore::delete_session_by_name("20260922-abc").is_err());
    }

    // `.reg` import key-shape whitelist.
    #[test]
    fn reg_import_allows_uninstall_and_run_values() {
        let uninstall = "Windows Registry Editor Version 5.00\r\n\r\n\
            [HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\DemoApp]\r\n\
            \"DisplayName\"=\"Demo\"\r\n";
        assert!(super::reg_content_allowed(uninstall).is_ok());

        let run_value = "Windows Registry Editor Version 5.00\r\n\r\n\
            [HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run]\r\n\
            \"Demo\"=\"C:\\\\Tools\\\\demo.exe\"\r\n";
        assert!(super::reg_content_allowed(run_value).is_ok());
    }

    #[test]
    fn reg_import_rejects_protected_shapes() {
        // Bare Run key with no values must not import.
        let run_empty = "Windows Registry Editor Version 5.00\r\n\r\n\
            [HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run]\r\n";
        assert!(super::reg_content_allowed(run_empty).is_err());

        // Key deletion is never restorable via import whitelist.
        let del = "Windows Registry Editor Version 5.00\r\n\r\n\
            [-HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Demo]\r\n";
        assert!(super::reg_content_allowed(del).is_err());

        // Unrelated / protected tree.
        let evil = "Windows Registry Editor Version 5.00\r\n\r\n\
            [HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Services\\WinDefend]\r\n\
            \"Start\"=dword:00000004\r\n";
        assert!(super::reg_content_allowed(evil).is_err());

        // Missing header.
        let no_hdr = "[HKEY_CURRENT_USER\\Software\\Demo]\r\n\"A\"=\"B\"\r\n";
        assert!(super::reg_content_allowed(no_hdr).is_err());
    }

    /// `"Name"=-` / `@=-` are value deletions — a Run root must
    /// not pass the value-write gate by carrying one.
    #[test]
    fn reg_import_rejects_value_delete_lines_on_run_root() {
        let named = "Windows Registry Editor Version 5.00\r\n\r\n\
            [HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run]\r\n\
            \"Demo\"=-\r\n";
        assert!(super::reg_content_allowed(named).is_err());
        let default = "Windows Registry Editor Version 5.00\r\n\r\n\
            [HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run]\r\n\
            @=-\r\n";
        assert!(super::reg_content_allowed(default).is_err());
        // A quoted write whose data merely ends in `=-` stays a write.
        let lookalike = "Windows Registry Editor Version 5.00\r\n\r\n\
            [HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run]\r\n\
            \"Demo\"=\"x=-\"\r\n";
        assert!(super::reg_content_allowed(lookalike).is_ok());
        // Value deletions are refused on ordinary keys too.
        let plain = "Windows Registry Editor Version 5.00\r\n\r\n\
            [HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Demo]\r\n\
            \"DisplayName\"=-\r\n";
        assert!(super::reg_content_allowed(plain).is_err());
    }

    /// target selection: value.reg preferred, export.reg fallback,
    /// directories never count.
    #[test]
    fn pick_import_target_prefers_value_reg() {
        let tmp = std::env::temp_dir().join(format!("remova_pick_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let dir = tmp.join("entry");
        fs::create_dir_all(&dir).unwrap();
        // Neither file → None.
        assert!(super::pick_import_target(&dir).is_none());
        // export.reg only → export.
        fs::write(dir.join("export.reg"), b"hdr").unwrap();
        assert_eq!(
            super::pick_import_target(&dir),
            Some(dir.join("export.reg"))
        );
        // Both → value.reg wins.
        fs::write(dir.join("value.reg"), b"hdr").unwrap();
        assert_eq!(super::pick_import_target(&dir), Some(dir.join("value.reg")));
        // A directory named value.reg is not a target; export.reg still is.
        fs::remove_file(dir.join("value.reg")).unwrap();
        fs::create_dir_all(dir.join("value.reg")).unwrap();
        assert_eq!(
            super::pick_import_target(&dir),
            Some(dir.join("export.reg"))
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    // empty scopes must not silently write Machine PATH.
    #[test]
    fn restore_path_entry_empty_scopes_writes_user_only() {
        let _lock = crate::regops::path_mock::lock_mock();
        crate::regops::path_mock::install(r"C:\Vendor\Tool;C:\Other", r"C:\Windows\System32");
        let changed = crate::regops::restore_path_entry(r"C:\Vendor\Tool", &[]).unwrap();
        // Entry already in User → no change; Machine must remain untouched.
        assert!(!changed);
        assert_eq!(
            crate::regops::path_mock::get("Machine"),
            r"C:\Windows\System32"
        );

        crate::regops::path_mock::install(r"C:\Other", r"C:\Windows\System32");
        let changed = crate::regops::restore_path_entry(r"C:\Vendor\Tool", &[]).unwrap();
        assert!(changed);
        assert!(crate::regops::path_mock::get("User").contains(r"C:\Vendor\Tool"));
        assert_eq!(
            crate::regops::path_mock::get("Machine"),
            r"C:\Windows\System32",
            "empty scopes must never write Machine"
        );
        crate::regops::path_mock::clear();
    }

    // / adversarial: tampered path_map must not write system dirs.
    // protected targets skip + warn — the session still returns Ok (partial).
    #[test]
    fn restore_skips_tampered_path_map_system_targets() {
        let tmp = std::env::temp_dir().join(format!("remova_restore_adv_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let sess = tmp.join("sess");
        let files = sess.join("files");
        fs::create_dir_all(&files).unwrap();
        let rel = "evil.txt";
        fs::write(files.join(rel), b"pwn").unwrap();
        let mut map = std::collections::BTreeMap::new();
        map.insert(rel.to_string(), r"C:\Windows\System32\evil.dll".to_string());
        fs::write(
            files.join("path_map.json"),
            serde_json::to_string(&map).unwrap(),
        )
        .unwrap();
        assert!(restore_session(&sess).is_err());
        assert!(!std::path::Path::new(r"C:\Windows\System32\evil.dll").exists());
        let _ = fs::remove_dir_all(&tmp);
    }
    /// An authenticated session that still names a protected target: the
    /// earlier version of this test only proved a missing seal is rejected, so
    /// the protected-target branch itself was never exercised.
    #[test]
    fn an_authenticated_session_skips_protected_targets_and_restores_siblings() {
        let tmp = std::env::temp_dir().join(format!("remova_restore_prot_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let seals = tmp.join("seals");
        fs::create_dir_all(&seals).unwrap();
        let _g = crate::path_seal::test_lock();
        crate::path_seal::set_seals_root_for_tests(Some(seals));
        let sess = tmp.join("sess");
        let files = sess.join("files");
        fs::create_dir_all(&files).unwrap();
        // One protected destination and one ordinary sibling.
        let protected = r"C:\Windows\System32\evil.dll";
        let sibling = tmp.join("sibling").join("keep.txt");
        fs::create_dir_all(sibling.parent().unwrap()).unwrap();
        fs::write(files.join("evil.txt"), b"pwn").unwrap();
        fs::write(files.join("keep.txt"), b"restored").unwrap();
        let mut map = std::collections::BTreeMap::new();
        map.insert("evil.txt".to_string(), protected.to_string());
        map.insert(
            "keep.txt".to_string(),
            sibling.to_string_lossy().to_string(),
        );
        fs::write(
            files.join("path_map.json"),
            serde_json::to_string(&map).unwrap(),
        )
        .unwrap();
        // The seal authenticates the map, so the skip below comes from the
        // protected-target gate, not from a missing seal.
        seal_file_fixture(&sess, &map, &Default::default(), &["evil.txt", "keep.txt"]);
        let msgs = restore_session(&sess).expect("the session is authenticated");
        assert!(
            msgs.iter()
                .any(|m| m.contains("skipped protected restore target")),
            "the protected target is named as skipped: {msgs:?}"
        );
        assert_eq!(
            fs::read(&sibling).unwrap(),
            b"restored",
            "the sibling is restored"
        );
        assert!(!std::path::Path::new(protected).exists());
        crate::path_seal::set_seals_root_for_tests(None);
        let _ = fs::remove_dir_all(&tmp);
    }

    /// Payload bytes are bound into the seal: rewriting a backed-up file after
    /// the session was sealed must not restore the modified bytes.
    #[test]
    fn a_modified_backup_payload_is_refused_by_the_seal() {
        let tmp =
            std::env::temp_dir().join(format!("remova_restore_payload_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let seals = tmp.join("seals");
        fs::create_dir_all(&seals).unwrap();
        let _g = crate::path_seal::test_lock();
        crate::path_seal::set_seals_root_for_tests(Some(seals));
        let sess = tmp.join("sess");
        let files = sess.join("files");
        fs::create_dir_all(&files).unwrap();
        let original = tmp.join("target").join("keep.txt");
        fs::create_dir_all(original.parent().unwrap()).unwrap();
        let rel = "payload.txt";
        fs::write(files.join(rel), b"original bytes").unwrap();
        let mut map = std::collections::BTreeMap::new();
        map.insert(rel.to_string(), original.to_string_lossy().to_string());
        fs::write(
            files.join("path_map.json"),
            serde_json::to_string(&map).unwrap(),
        )
        .unwrap();
        let digests = std::collections::BTreeMap::from([(
            format!("files/{rel}"),
            crate::path_seal::publication_file_digest(&files.join(rel)).unwrap(),
        )]);
        crate::path_seal::write_seal_with_files(
            &sess,
            "",
            &map,
            &std::collections::BTreeMap::new(),
            Some(digests),
        )
        .unwrap();
        // Rewrite the payload after sealing.
        fs::write(files.join(rel), b"tampered bytes").unwrap();
        let msgs = restore_session(&sess).expect("the session itself is authentic");
        assert!(
            msgs.iter().any(|m| m.contains("digest mismatch")),
            "the modified payload must be refused: {msgs:?}"
        );
        assert!(!original.exists(), "nothing is written back");
        crate::path_seal::set_seals_root_for_tests(None);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[cfg(windows)]
    fn restore_fixture_item(
        source: &Path,
        kind: crate::scanner::ItemKind,
    ) -> crate::scanner::CleanupItem {
        crate::scanner::CleanupItem {
            path: source.to_string_lossy().into_owned(),
            kind,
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
        }
    }

    #[cfg(windows)]
    fn back_up_fixture_directory(source: &Path, session: &Path) -> PathBuf {
        fs::create_dir(session).unwrap();
        let item = restore_fixture_item(source, crate::scanner::ItemKind::Dir);
        let (ok, fail, errors) = crate::backup::backup_items(&[item], session);
        assert_eq!((ok, fail), (1, 0), "{errors:?}");
        fs::read_dir(session.join("files"))
            .unwrap()
            .flatten()
            .find(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .expect("the directory payload is published")
            .path()
    }

    /// A backup leaves the Safety Vault by a manual delete or by the retention
    /// sweep. Both go through one locked removal, and a pending 1641 used to
    /// stop only a restore: the sweep still deleted an expired session.
    #[cfg(windows)]
    #[test]
    fn a_pending_reboot_keeps_backup_sessions_from_both_removal_paths() {
        crate::executor::reboot::reset_for_test();
        let _env = crate::backup::lock_backup_env();
        let root = crate::test_support::TempDir::new("restore-pending-removal");
        let backups = root.subdir("backups");
        let _override = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", &backups);
        let _store = crate::path_seal::TestStore::new(root.join("seals"));
        let now = 1_800_000_000_u64;
        let expired = format!("{}_expired", now - 8 * 24 * 3600);
        let fresh = format!("{now}_fresh");
        for name in [&expired, &fresh] {
            let source = root.subdir(&format!("target-{name}"));
            fs::write(source.join("payload"), b"backup bytes").unwrap();
            back_up_fixture_directory(&source, &backups.join(name));
        }
        // A session that still validates is intact, payload and seal alike.
        let intact = |name: &str| validate_session(&backups.join(name), || false).is_ok();
        assert!(intact(&expired) && intact(&fresh));

        crate::executor::reboot::mark_pending("source\u{0}key\u{0}App");
        assert_eq!(
            delete_session_with_status(&fresh, Some(SessionStatus::Verified)).unwrap_err(),
            crate::executor::reboot::PENDING_MESSAGE
        );
        assert_eq!(prune_old_sessions_at(7, Some(now)), 0);
        // Both sessions survive the wait whole.
        assert!(intact(&expired) && intact(&fresh));

        // The gate lifts with the restart, and both paths work again.
        crate::executor::reboot::reset_for_test();
        delete_session_with_status(&fresh, Some(SessionStatus::Verified)).unwrap();
        assert!(!backups.join(&fresh).is_dir());
        assert_eq!(prune_old_sessions_at(7, Some(now)), 1);
        assert!(!backups.join(&expired).is_dir());
    }

    #[cfg(windows)]
    #[test]
    fn unavailable_file_publication_preserves_live_files_and_authenticated_backups() {
        use crate::scanner::ItemKind;
        use publish::{with_file_support_failure, FileSupportFailure};

        let root = crate::test_support::TempDir::new("restore-unsupported-publication");
        let _store = crate::path_seal::TestStore::new(root.join("seals"));
        let live = root.subdir("live");
        let file = live.join("file.txt");
        let replaced = live.join("existing.txt");
        let directory = live.join("directory");
        fs::create_dir(&directory).unwrap();
        fs::write(directory.join("child.txt"), b"original child").unwrap();
        fs::write(&file, b"original file").unwrap();
        fs::write(&replaced, b"original existing").unwrap();
        let session = root.subdir("1700000000_unsupported");
        let (ok, failed, errors) = crate::backup::backup_items(
            &[
                restore_fixture_item(&file, ItemKind::File),
                restore_fixture_item(&replaced, ItemKind::File),
                restore_fixture_item(&directory, ItemKind::Dir),
            ],
            &session,
        );
        assert_eq!((ok, failed), (3, 0), "{errors:?}");

        let inputs = validate_session(&session, || false).unwrap();
        let payload = |target: &Path| {
            let (rel, _) = inputs
                .map
                .iter()
                .find(|(_, path)| Path::new(path) == target)
                .unwrap();
            session.join("files").join(rel)
        };
        let backed_file = payload(&file);
        let backed_child = payload(&directory).join("child.txt");
        let backed_existing = payload(&replaced);
        fs::remove_file(&file).unwrap();
        fs::rename(&directory, root.join("saved-original")).unwrap();
        fs::write(&replaced, b"new user data").unwrap();

        let assert_preserved = || {
            assert!(!file.exists() && !directory.exists());
            assert_eq!(fs::read(&replaced).unwrap(), b"new user data");
            assert_eq!(fs::read(&backed_file).unwrap(), b"original file");
            assert_eq!(fs::read(&backed_child).unwrap(), b"original child");
            assert_eq!(fs::read(&backed_existing).unwrap(), b"original existing");
        };
        with_file_support_failure(FileSupportFailure::LegacyWindows, || {
            let preview = preview_session("1700000000_unsupported", &session).unwrap();
            assert!(preview.manual_file_restore && preview.files_need_newer_windows);
            assert_eq!(preview.unavailable, 3);
            assert!(preview.entries.iter().all(|entry| {
                entry.status == "unverified"
                    && entry
                        .backup_entry
                        .as_ref()
                        .is_some_and(|rel| session.join(rel).exists())
            }));
            let messages =
                restore_with_before_copy(&session, |_| panic!("file restore must not start"))
                    .unwrap();
            assert_eq!(messages, ["automatic file restore requires newer Windows"]);
            assert_preserved();
        });

        with_file_support_failure(FileSupportFailure::DispositionUnsupported, || {
            let messages = restore_session(&session).unwrap();
            assert_eq!(
                messages
                    .iter()
                    .filter(|message| message
                        .starts_with("automatic file restore unavailable for target: "))
                    .count(),
                2,
                "{messages:?}"
            );
            assert_preserved();
        });

        let messages = restore_session(&session).unwrap();
        assert_eq!(
            messages
                .iter()
                .filter(|message| message.starts_with("restored "))
                .count(),
            2,
            "{messages:?}"
        );
        assert_eq!(fs::read(&file).unwrap(), b"original file");
        assert_eq!(
            fs::read(directory.join("child.txt")).unwrap(),
            b"original child"
        );
        assert_eq!(fs::read(&replaced).unwrap(), b"new user data");
        assert_eq!(fs::read(&backed_file).unwrap(), b"original file");
        assert_eq!(fs::read(&backed_child).unwrap(), b"original child");
    }

    #[cfg(windows)]
    #[test]
    fn a_seal_without_file_digests_cannot_restore_files_or_resume_a_directory() {
        use std::collections::BTreeMap;
        let root = crate::test_support::TempDir::new("restore-manual-files");
        let _store = crate::path_seal::TestStore::new(root.join("seals"));
        let session = root.join("1700000000_legacy");
        let source = session.join("files/directory");
        let target = root.join("directory");
        let absent_parent = root.join("absent-parent");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("a.txt"), b"original first").unwrap();
        fs::write(source.join("z.txt"), b"original last").unwrap();
        fs::write(session.join("files/single.txt"), b"single file").unwrap();
        let map = BTreeMap::from([
            ("directory".into(), target.to_string_lossy().into_owned()),
            (
                "single.txt".into(),
                absent_parent
                    .join("single.txt")
                    .to_string_lossy()
                    .into_owned(),
            ),
        ]);
        fs::write(
            session.join("files/path_map.json"),
            serde_json::to_vec(&map).unwrap(),
        )
        .unwrap();
        crate::path_seal::write_seal(&session, "", &map, &BTreeMap::new()).unwrap();
        let rows = restore_session(&session).unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows
            .iter()
            .all(|row| row.starts_with("skipped backup entry with no recorded digest: ")));
        assert!(!target.exists());
        assert!(!absent_parent.exists());

        // Reproduce a directory left partially restored by a previous build.
        let inputs = validate_session(&session, || false).unwrap();
        let receipts = retry::Receipts::new(&inputs.seal);
        let pins = crate::fsutil::pin_local_scan_path(root.path()).unwrap();
        let result = publish::publish_directory(
            &source,
            pins.last().unwrap(),
            target.file_name().unwrap(),
            &receipts,
            "directory",
            |_| Err(std::io::Error::other("fixture interruption")),
        );
        assert!(
            matches!(result, Err(publish::Failure::PartialDirectory(_))),
            "{result:?}"
        );
        drop(pins);
        assert!(receipts.can_resume("directory", &target, || false));
        fs::write(target.join("a.txt"), b"user edited").unwrap();
        fs::write(source.join("z.txt"), b"changed after seal").unwrap();
        fs::write(source.join("added.txt"), b"added after seal").unwrap();

        let preview = preview_session("1700000000_legacy", &session).unwrap();
        assert!(preview.manual_file_restore);
        assert_eq!(
            (preview.resumable, preview.existing, preview.unavailable),
            (0, 0, 2)
        );
        assert!(preview
            .entries
            .iter()
            .all(|entry| entry.status == "unverified"));
        assert_eq!(restore_session(&session).unwrap(), rows);
        assert!(!absent_parent.exists());
        assert!(!target.join("z.txt").exists());
        assert!(!target.join("added.txt").exists());
        assert_eq!(fs::read(target.join("a.txt")).unwrap(), b"user edited");
        assert_eq!(fs::read(source.join("a.txt")).unwrap(), b"original first");
        assert_eq!(
            fs::read(source.join("z.txt")).unwrap(),
            b"changed after seal"
        );
        assert_eq!(
            fs::read(source.join("added.txt")).unwrap(),
            b"added after seal"
        );
        assert_eq!(
            fs::read(session.join("files/single.txt")).unwrap(),
            b"single file"
        );
    }

    #[cfg(windows)]
    fn interrupt_fixture_directory(
        session: &Path,
        backed: &Path,
        target: &Path,
        after_file: impl FnMut(&Path) -> std::io::Result<()>,
    ) -> Result<(), publish::Failure> {
        let inputs = validate_session(session, || false).unwrap();
        let stage = crate::path_seal::restore_stage().unwrap();
        let entry = backed.file_name().unwrap().to_str().unwrap();
        let verified = inputs
            .inventory
            .unwrap()
            .stage(&stage, backed, entry)
            .unwrap();
        let parents = crate::fsutil::pin_local_scan_path(target.parent().unwrap()).unwrap();
        publish::publish_directory(
            verified.path(),
            parents.last().unwrap(),
            target.file_name().unwrap(),
            &retry::Receipts::new(&inputs.seal),
            entry,
            after_file,
        )
    }

    #[cfg(windows)]
    #[test]
    fn interrupted_directory_retries_preserve_changed_files_and_foreign_subtrees() {
        use std::io::{Error, ErrorKind};
        let root = crate::test_support::TempDir::new("restore-interrupted-dir");
        let seals = root.join("seals");
        let _store = crate::path_seal::TestStore::new(seals.clone());
        let target = root.subdir("destination");
        fs::create_dir(target.join("nested")).unwrap();
        fs::create_dir(target.join("other")).unwrap();
        for name in [
            "a.txt",
            "b.txt",
            "nested/c.txt",
            "nested/d.txt",
            "other/e.txt",
        ] {
            fs::write(target.join(name), name.as_bytes()).unwrap();
        }
        let session = root.join("1700000000_resume");
        let backed = back_up_fixture_directory(&target, &session);
        fs::rename(&target, root.join("original-fixture")).unwrap();
        let cancel = interrupt_fixture_directory(&session, &backed, &target, |_| {
            Err(Error::new(ErrorKind::Interrupted, "fixture cancellation"))
        });
        assert!(
            matches!(&cancel, Err(publish::Failure::PartialDirectory(e)) if e.kind() == ErrorKind::Interrupted),
            "{cancel:?}"
        );
        let preview = preview_session("1700000000_resume", &session).unwrap();
        assert_eq!((preview.existing, preview.resumable), (0, 1));
        assert_eq!(preview.entries[0].status, "resumable");
        assert_eq!(fs::read(target.join("a.txt")).unwrap(), b"a.txt");
        assert!(!target.join("b.txt").exists());

        fs::write(target.join("a.txt"), b"user edited").unwrap();
        fs::write(target.join("a.txt:UserNote"), b"keep stream").unwrap();
        fs::write(target.join("user.txt"), b"added between attempts").unwrap();
        let receipt = fs::read_dir(&seals)
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .find(|path| path.extension().is_some_and(|ext| ext == "receipt"))
            .unwrap();
        fs::OpenOptions::new()
            .append(true)
            .open(&receipt)
            .unwrap()
            .write_all(b"torn record")
            .unwrap();
        let fault = interrupt_fixture_directory(&session, &backed, &target, |relative| {
            if relative == Path::new("nested/c.txt") {
                return Err(Error::other("fixture write failure"));
            }
            Ok(())
        });
        assert!(
            matches!(&fault, Err(publish::Failure::PartialDirectory(e)) if e.to_string() == "fixture write failure"),
            "{fault:?}"
        );
        assert_eq!(fs::read(target.join("b.txt")).unwrap(), b"b.txt");
        assert!(!target.join("nested/d.txt").exists());

        fs::rename(target.join("nested"), root.join("preserved-nested")).unwrap();
        fs::create_dir(target.join("nested")).unwrap();
        fs::write(target.join("nested/own.txt"), b"replacement directory").unwrap();
        let outside = root.subdir("outside");
        fs::write(outside.join("keep.txt"), b"outside directory").unwrap();
        assert!(Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(target.join("other"))
            .arg(&outside)
            .status()
            .unwrap()
            .success());
        let rows = restore_session(&session).unwrap();
        assert!(
            rows[0].starts_with("restore directory kept conflicts: 3"),
            "{rows:?}"
        );
        assert_eq!(fs::read(target.join("a.txt")).unwrap(), b"user edited");
        assert_eq!(
            fs::read(target.join("a.txt:UserNote")).unwrap(),
            b"keep stream"
        );
        assert!(!target.join("nested/d.txt").exists());
        assert!(!outside.join("e.txt").exists());
        assert_eq!(fs::read(backed.join("a.txt")).unwrap(), b"a.txt");
        assert_eq!(
            fs::read(backed.join("nested/d.txt")).unwrap(),
            b"nested/d.txt"
        );

        fs::rename(target.join("a.txt"), root.join("preserved-a.txt")).unwrap();
        fs::rename(target.join("nested"), root.join("preserved-replacement")).unwrap();
        fs::remove_dir(target.join("other")).unwrap(); // the fixture junction only
        assert_eq!(
            restore_session(&session).unwrap(),
            [format!("restored {}", target.display())]
        );
        assert_eq!(
            fs::read(target.join("nested/d.txt")).unwrap(),
            b"nested/d.txt"
        );
        assert_eq!(
            fs::read(target.join("other/e.txt")).unwrap(),
            b"other/e.txt"
        );
        assert_eq!(
            fs::read(target.join("user.txt")).unwrap(),
            b"added between attempts"
        );
        assert_eq!(
            fs::read(root.join("preserved-a.txt:UserNote")).unwrap(),
            b"keep stream"
        );
        assert_eq!(
            fs::read(root.join("preserved-replacement/own.txt")).unwrap(),
            b"replacement directory"
        );
        assert_eq!(
            fs::read(outside.join("keep.txt")).unwrap(),
            b"outside directory"
        );
        assert!(!receipt.exists());
        assert_eq!(
            preview_session("1700000000_resume", &session)
                .unwrap()
                .resumable,
            0
        );
    }

    #[cfg(windows)]
    #[test]
    fn restore_reports_multiple_conflicts_separately_from_unreadable_files() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = crate::test_support::TempDir::new("restore-issue-details");
        let _store = crate::path_seal::TestStore::new(root.join("seals"));
        let target = root.subdir("destination");
        let conflicts: Vec<_> = (0..7).map(|n| format!("changed-{n}")).collect();
        for name in conflicts
            .iter()
            .map(String::as_str)
            .chain(["a-match", "denied", "locked", "missing"])
        {
            fs::write(target.join(name), b"original").unwrap();
        }
        let session = root.join("1700000000_resume");
        let backed = back_up_fixture_directory(&target, &session);
        fs::rename(&target, root.join("original-fixture")).unwrap();
        assert!(matches!(
            interrupt_fixture_directory(&session, &backed, &target, |_| {
                Err(std::io::Error::other("stop after first file"))
            }),
            Err(publish::Failure::PartialDirectory(_))
        ));
        fs::write(target.join("a-match"), b"original").unwrap();
        for name in &conflicts {
            fs::write(target.join(name), b"user edited").unwrap();
        }
        let denied = target.join("denied");
        let locked = target.join("locked");
        fs::write(&denied, b"user denied").unwrap();
        fs::write(&locked, b"user locked").unwrap();
        let exclusive = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&locked)
            .unwrap();
        let icacls = |operation: &str, grant: &str| {
            let output = Command::new("icacls")
                .arg(&denied)
                .args([operation, grant])
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
        };
        icacls("/deny", "*S-1-1-0:(RD)");
        let result = restore_session(&session);
        icacls("/remove:d", "*S-1-1-0");
        drop(exclusive);
        let rows = result.unwrap();
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert!(
            rows[0].starts_with("restore directory kept conflicts: 7"),
            "{rows:?}"
        );
        assert_eq!(rows[0].matches("changed-").count(), 5);
        assert!(rows[0].contains("… (+2)"));
        assert!(
            rows[1].starts_with("restore could not read targets: 2"),
            "{rows:?}"
        );
        assert!(rows[1].contains("denied") && rows[1].contains("locked"));
        assert!(rows.iter().all(|row| !row.contains("a-match")));
        assert_eq!(fs::read(target.join("missing")).unwrap(), b"original");
        assert_eq!(fs::read(&denied).unwrap(), b"user denied");
        assert_eq!(fs::read(&locked).unwrap(), b"user locked");
        assert_eq!(fs::read(backed.join("denied")).unwrap(), b"original");
    }

    #[cfg(windows)]
    #[test]
    fn a_full_restore_receipt_keeps_current_directory_ids_and_can_resume() {
        let root = crate::test_support::TempDir::new("restore-receipt-cap");
        let _store = crate::path_seal::TestStore::new(root.join("seals"));
        let target = root.subdir("destination");
        fs::create_dir(target.join("a")).unwrap();
        fs::create_dir(target.join("b")).unwrap();
        fs::create_dir(target.join("c")).unwrap();
        for name in ["a/first", "b/second", "c/third"] {
            fs::write(target.join(name), name).unwrap();
        }
        let session = root.join("1700000000_resume");
        let backed = back_up_fixture_directory(&target, &session);
        fs::rename(&target, root.join("original-fixture")).unwrap();
        assert!(matches!(
            interrupt_fixture_directory(&session, &backed, &target, |relative| {
                if relative == Path::new("b").join("second") {
                    return Err(std::io::Error::other("interrupted after two directories"));
                }
                Ok(())
            }),
            Err(publish::Failure::PartialDirectory(_))
        ));
        let inputs = validate_session(&session, || false).unwrap();
        let entry = inputs.map.keys().next().unwrap();
        let receipts = retry::Receipts::new(&inputs.seal);
        // Pad the receipt with identities that cannot match any directory.
        let file = receipts.open(entry, true, false).unwrap();
        file.set_len(retry::MAX_BYTES + 100).unwrap();
        drop(file);
        fs::rename(target.join("b"), root.join("original-b")).unwrap();
        fs::create_dir(target.join("b")).unwrap();
        fs::write(target.join("b/keep"), b"user directory").unwrap();
        assert_eq!(
            preview_session("1700000000_resume", &session)
                .unwrap()
                .resumable,
            1
        );
        let result = restore_session(&session).unwrap();
        assert!(
            result[0].starts_with("restore directory kept conflicts: 1"),
            "{result:?}"
        );
        assert_eq!(fs::read(target.join("a/first")).unwrap(), b"a/first");
        assert_eq!(fs::read(target.join("c/third")).unwrap(), b"c/third");
        assert_eq!(fs::read(target.join("b/keep")).unwrap(), b"user directory");
        assert!(!target.join("b/second").exists());
        assert!(
            receipts
                .open(entry, false, false)
                .unwrap()
                .metadata()
                .unwrap()
                .len()
                < 4096
        );
        fs::rename(target.join("b"), root.join("user-b")).unwrap();
        assert_eq!(
            restore_session(&session).unwrap(),
            [format!("restored {}", target.display())]
        );
        assert_eq!(fs::read(target.join("b/second")).unwrap(), b"b/second");
        assert_eq!(fs::read(backed.join("b/second")).unwrap(), b"b/second");
    }

    #[cfg(windows)]
    #[test]
    fn removing_a_backup_reclaims_only_its_restore_receipts() {
        let _env = crate::backup::lock_backup_env();
        let root = crate::test_support::TempDir::new("restore-receipt-retention");
        let backups = root.subdir("backups");
        let _override = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", &backups);
        let _store = crate::path_seal::TestStore::new(root.join("seals"));
        let now = 1_800_000_000_u64;
        let expired = format!("{}_expired", now - 8 * 24 * 3600);
        let explicit = format!("{now}_explicit");
        let retained = format!("{now}_retained");
        let mut receipts = Vec::new();
        for name in [&expired, &explicit, &retained] {
            let source = root.subdir(&format!("target-{name}"));
            fs::write(source.join("payload"), b"backup bytes").unwrap();
            let session = backups.join(name);
            let backed = back_up_fixture_directory(&source, &session);
            fs::rename(&source, root.join(format!("original-{name}"))).unwrap();
            assert!(matches!(
                interrupt_fixture_directory(&session, &backed, &source, |_| {
                    Err(std::io::Error::other("stop before completing the receipt"))
                }),
                Err(publish::Failure::PartialDirectory(_))
            ));
            let inputs = validate_session(&session, || false).unwrap();
            receipts.push((inputs.seal, inputs.map.into_keys().next().unwrap()));
        }
        let has_receipt = |index: usize| {
            let (seal, entry) = &receipts[index];
            retry::Receipts::new(seal).open(entry, false, false).is_ok()
        };
        assert!((0..3).all(has_receipt));
        let pins = crate::fsutil::pin_local_scan_path(&backups.join(&explicit)).unwrap();
        assert!(delete_session_by_name(&explicit).is_err());
        assert!(has_receipt(1));
        drop(pins);
        delete_session_by_name(&explicit).unwrap();
        assert!(!has_receipt(1));
        assert_eq!(prune_old_sessions_at(7, Some(now)), 1);
        assert!(!has_receipt(0));
        assert!(has_receipt(2));
        assert_eq!(preview_by_name(&retained).unwrap().resumable, 1);
    }

    #[cfg(windows)]
    #[test]
    fn unpublished_restore_objects_disappear_when_the_publisher_exits() {
        const CHILD: &str = "REMOVA_TEST_UNPUBLISHED_RESTORE_ROOT";
        if let Some(path) = std::env::var_os(CHILD) {
            let path = PathBuf::from(path);
            assert_eq!(path.parent(), Some(std::env::temp_dir().as_path()));
            let _store = crate::path_seal::TestStore::new(path.join("seals"));
            let session = path.join("1700000000_resume");
            let inputs = validate_session(&session, || false).unwrap();
            let entry = inputs.map.keys().next().unwrap();
            let _ = interrupt_fixture_directory(
                &session,
                &session.join("files").join(entry),
                &path.join("destination"),
                |_| Ok(()),
            );
            panic!("child did not reach the requested publication checkpoint");
        }

        for checkpoint in [
            "file-chunk",
            "file-before-rename",
            "directory-before-rename",
        ] {
            let root = crate::test_support::TempDir::new("restore-unpublished");
            let _store = crate::path_seal::TestStore::new(root.join("seals"));
            let target = root.subdir("destination");
            let payload = vec![42; 128 * 1024];
            fs::write(target.join("payload"), &payload).unwrap();
            let keep = root.join(".remova-tmp-user");
            fs::write(&keep, b"user file").unwrap();
            let session = root.join("1700000000_resume");
            let backed = back_up_fixture_directory(&target, &session);
            fs::rename(&target, root.join("original-fixture")).unwrap();
            let status = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "restore::tests::unpublished_restore_objects_disappear_when_the_publisher_exits",
                ])
                .env(CHILD, root.path())
                .env("REMOVA_TEST_RESTORE_PUBLICATION_CHECKPOINT", checkpoint)
                .status()
                .unwrap();
            assert_eq!(status.code(), Some(23), "{checkpoint}");
            if checkpoint.starts_with("file") {
                assert_eq!(fs::read_dir(&target).unwrap().count(), 0, "{checkpoint}");
            } else {
                assert!(!target.exists(), "{checkpoint}");
            }
            let temporary_siblings: Vec<_> = fs::read_dir(root.path())
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .filter(|name| name.to_string_lossy().starts_with(".remova-tmp-"))
                .collect();
            assert_eq!(temporary_siblings, [".remova-tmp-user"]);
            assert_eq!(
                restore_session(&session).unwrap(),
                [format!("restored {}", target.display())]
            );
            assert_eq!(fs::read(target.join("payload")).unwrap(), payload);
            assert_eq!(fs::read(backed.join("payload")).unwrap(), payload);
            assert_eq!(fs::read(&keep).unwrap(), b"user file");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_partial_directory_can_resume_after_the_publisher_process_exits() {
        const CHILD: &str = "REMOVA_TEST_CRASHED_DIRECTORY_RESTORE";
        if let Some(path) = std::env::var_os(CHILD) {
            let path = PathBuf::from(path);
            assert_eq!(path.parent(), Some(std::env::temp_dir().as_path()));
            let _store = crate::path_seal::TestStore::new(path.join("seals"));
            let session = path.join("1700000000_resume");
            let inputs = validate_session(&session, || false).unwrap();
            let entry = inputs.map.keys().next().unwrap();
            let _ = interrupt_fixture_directory(
                &session,
                &session.join("files").join(entry),
                &path.join("destination"),
                |_| std::process::exit(23),
            );
            panic!("the child did not reach the first file");
        }

        let root = crate::test_support::TempDir::new("restore-crashed-dir");
        let _store = crate::path_seal::TestStore::new(root.join("seals"));
        let target = root.subdir("destination");
        fs::write(target.join("a.txt"), b"first").unwrap();
        fs::write(target.join("b.txt"), b"second").unwrap();
        let session = root.join("1700000000_resume");
        let backed = back_up_fixture_directory(&target, &session);
        let other_session = root.join("1700000001_other");
        back_up_fixture_directory(&target, &other_session);
        fs::rename(&target, root.join("original-fixture")).unwrap();
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "restore::tests::a_partial_directory_can_resume_after_the_publisher_process_exits",
            ])
            .env(CHILD, root.path())
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(23));
        assert_eq!(fs::read(target.join("a.txt")).unwrap(), b"first");
        assert!(!target.join("b.txt").exists());
        assert_eq!(
            preview_session("1700000001_other", &other_session)
                .unwrap()
                .existing,
            1
        );
        assert_eq!(
            restore_session(&other_session).unwrap(),
            [format!(
                "skipped existing restore target: {}",
                target.display()
            )]
        );
        assert!(!target.join("b.txt").exists());

        assert_eq!(
            preview_session("1700000000_resume", &session)
                .unwrap()
                .resumable,
            1
        );
        assert_eq!(
            restore_session(&session).unwrap(),
            [format!("restored {}", target.display())]
        );
        assert_eq!(fs::read(target.join("b.txt")).unwrap(), b"second");
        fs::rename(&target, root.join("finished")).unwrap();
        assert!(matches!(
            interrupt_fixture_directory(&session, &backed, &target, |_| Err(
                std::io::Error::other("fixture interruption")
            )),
            Err(publish::Failure::PartialDirectory(_))
        ));
        let partial = root.join("partial");
        fs::rename(&target, &partial).unwrap();
        fs::create_dir(&target).unwrap();
        fs::write(target.join("keep.txt"), b"different root").unwrap();
        assert_eq!(
            preview_session("1700000000_resume", &session)
                .unwrap()
                .existing,
            1
        );
        assert_eq!(
            restore_session(&session).unwrap(),
            [format!(
                "skipped existing restore target: {}",
                target.display()
            )]
        );
        assert_eq!(
            fs::read(target.join("keep.txt")).unwrap(),
            b"different root"
        );
        assert!(!target.join("b.txt").exists());
        fs::rename(&target, root.join("other-root")).unwrap();
        // Reclaim the missing path. The crashed attempt and the other root stay intact.
        assert_eq!(
            restore_session(&session).unwrap(),
            [format!("restored {}", target.display())]
        );
        assert_eq!(fs::read(target.join("b.txt")).unwrap(), b"second");
        assert_eq!(fs::read(backed.join("b.txt")).unwrap(), b"second");
        assert_eq!(fs::read(partial.join("a.txt")).unwrap(), b"first");
    }

    #[cfg(windows)]
    #[test]
    fn restore_ignores_late_named_streams_and_checks_the_authenticated_default_stream() {
        let root = crate::test_support::TempDir::new("restore-named-streams");
        let _store = crate::path_seal::TestStore::new(root.join("seals"));
        let source = root.subdir("source");
        fs::write(source.join("a.txt"), b"backed up").unwrap();
        let session = root.join("1700000000_dir");
        let backed = back_up_fixture_directory(&source, &session);
        fs::write(backed.join("a.txt:FixtureMetadata"), b"unsealed stream").unwrap();
        fs::remove_dir_all(&source).unwrap();

        let msgs = restore_session(&session).unwrap();
        assert!(msgs.iter().any(|m| m.starts_with("restored ")), "{msgs:?}");
        assert_eq!(fs::read(source.join("a.txt")).unwrap(), b"backed up");
        assert!(!source.join("a.txt:FixtureMetadata").exists());
        assert_eq!(
            fs::read(backed.join("a.txt:FixtureMetadata")).unwrap(),
            b"unsealed stream"
        );

        fs::remove_dir_all(&source).unwrap();
        fs::write(backed.join("a.txt"), b"modified default stream").unwrap();
        let msgs = restore_session(&session).unwrap();
        assert!(
            msgs.iter().any(|m| m.contains("digest mismatch")),
            "{msgs:?}"
        );
        assert!(!source.exists());
    }

    #[cfg(windows)]
    #[test]
    fn legacy_directory_inventory_still_refuses_unrecorded_files_and_named_streams() {
        let root = crate::test_support::TempDir::new("restore-legacy-inventory");
        let _store = crate::path_seal::TestStore::new(root.join("seals"));
        let source = root.join("source");
        let session = root.subdir("1700000000_legacy");
        let files = session.join("files");
        let backed = files.join("payload");
        fs::create_dir_all(&backed).unwrap();
        let data = backed.join("a.txt");
        fs::write(&data, b"backed up").unwrap();
        let map = std::collections::BTreeMap::from([(
            "payload".into(),
            source.to_string_lossy().into_owned(),
        )]);
        fs::write(
            files.join("path_map.json"),
            serde_json::to_vec(&map).unwrap(),
        )
        .unwrap();
        let digests = std::collections::BTreeMap::from([(
            "files/payload/a.txt".into(),
            crate::path_seal::publication_file_digest(&data).unwrap(),
        )]);
        crate::path_seal::write_seal_with_files(
            &session,
            "",
            &map,
            &std::collections::BTreeMap::new(),
            Some(digests),
        )
        .unwrap();

        let extra = backed.join("injected.txt");
        fs::write(&extra, b"unexpected").unwrap();
        let rows = restore_session(&session).unwrap();
        assert!(
            rows.iter()
                .any(|row| row.contains("unrecorded backup file")),
            "{rows:?}"
        );
        fs::remove_file(extra).unwrap();
        fs::write(backed.join("a.txt:FixtureMetadata"), b"unexpected stream").unwrap();
        let rows = restore_session(&session).unwrap();
        assert!(
            rows.iter().any(|row| row.contains("named data streams")),
            "{rows:?}"
        );
        assert!(!source.exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_changed_manifest_is_deferred_by_listing_and_refused_before_restore_or_removal() {
        let _env = crate::backup::lock_backup_env();
        let root = crate::test_support::TempDir::new("restore-manifest-status");
        let _store = crate::path_seal::TestStore::new(root.join("seals"));
        let _backup = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", root.join("Backup"));
        let source = root.subdir("source");
        fs::write(source.join("a.txt"), b"backed up").unwrap();
        let backup_root = root.subdir("Backup");
        let name = "1700000000_dir";
        let session = backup_root.join(name);
        back_up_fixture_directory(&source, &session);
        let manifest = session.join(crate::path_seal::FILE_MANIFEST_NAME);
        assert_eq!(session_status(&session), SessionStatus::PendingVerification);
        assert!(preview_session(name, &session).is_ok());

        for bytes in [None, Some(b"{}".as_slice())] {
            if let Some(bytes) = bytes {
                fs::write(&manifest, bytes).unwrap();
            } else {
                fs::remove_file(&manifest).unwrap();
            }
            let status = if bytes.is_some() {
                SessionStatus::PendingVerification
            } else {
                SessionStatus::MissingMetadata
            };
            assert_eq!(session_status(&session), status);
            assert!(list_session_names_at(&backup_root).unwrap().is_empty());
            let rows = list_session_info_at(&backup_root).unwrap();
            assert_eq!((rows[0].status, rows[0].size_kb), (status, None));
            assert!(preview_session(name, &session)
                .unwrap_err()
                .contains("file_manifest"));
            assert!(restore_session(&session)
                .unwrap_err()
                .contains("file_manifest"));
            assert!(delete_session_with_status(name, Some(SessionStatus::Unsealed)).is_err());
            assert!(delete_session_with_status(name, Some(SessionStatus::Verified)).is_err());
            assert!(delete_session_by_name(name).is_err());
            assert!(session.is_dir());
        }
    }

    #[cfg(windows)]
    #[test]
    fn missing_backup_metadata_protects_payload_from_removal_and_retention() {
        let _env = crate::backup::lock_backup_env();
        let root = crate::test_support::TempDir::new("backup-session-protection");
        let seals = root.subdir("seals");
        let _store = crate::path_seal::TestStore::new(seals.clone());
        let backups = root.subdir("Backup");
        let _backup = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", &backups);
        let source = root.subdir("source");
        fs::write(source.join("a.txt"), b"payload").unwrap();

        let no_seal = "1700000000_no_seal";
        let no_map = "1700000001_no_map";
        let verified = "1700000002_complete";
        for name in [no_seal, no_map, verified] {
            back_up_fixture_directory(&source, &backups.join(name));
        }
        let empty = "1700000003_empty";
        fs::create_dir_all(backups.join(empty).join("files")).unwrap();
        fs::create_dir_all(backups.join(empty).join("registry")).unwrap();
        let legacy = "1700000004_legacy";
        fs::create_dir_all(backups.join(legacy).join("files")).unwrap();
        fs::write(
            backups.join(legacy).join("files/legacy.bin"),
            b"legacy payload",
        )
        .unwrap();
        fs::write(seals.join(format!("{legacy}.seal.json")), b"RSEAL1").unwrap();
        fs::remove_file(seals.join(format!("{no_seal}.seal.json"))).unwrap();
        fs::remove_file(backups.join(no_map).join("files/path_map.json")).unwrap();

        let rows: std::collections::BTreeMap<_, _> = list_session_info()
            .unwrap()
            .into_iter()
            .map(|row| (row.name.clone(), row))
            .collect();
        assert_eq!(rows[no_seal].status, SessionStatus::MissingMetadata);
        assert_eq!(rows[no_map].status, SessionStatus::MissingMetadata);
        assert_eq!(rows[verified].status, SessionStatus::PendingVerification);
        assert_eq!(rows[empty].status, SessionStatus::Unsealed);
        assert_eq!(rows[legacy].status, SessionStatus::Legacy);
        assert_eq!(Path::new(&rows[no_map].folder), backups.join(no_map));
        assert_eq!(preview_by_name(no_map).unwrap_err(), "seal:map_missing");
        for name in [no_seal, no_map, legacy] {
            assert!(delete_session_by_name(name).is_err());
            assert!(delete_session_with_status(name, Some(SessionStatus::Unsealed)).is_err());
            assert!(delete_session_with_status(name, Some(SessionStatus::Verified)).is_err());
        }
        assert_eq!(prune_old_sessions_at(7, Some(1_800_000_000)), 2);
        for name in [no_seal, no_map, legacy] {
            assert!(backups.join(name).is_dir());
        }
        for name in [verified, empty] {
            assert!(!backups.join(name).exists());
        }
    }

    #[cfg(windows)]
    #[test]
    fn complete_session_restores_files_without_using_unrecorded_snapshots() {
        let root = crate::test_support::TempDir::new("restore-recorded-only");
        let _store = crate::path_seal::TestStore::new(root.join("seals"));
        let source = root.subdir("source");
        fs::write(source.join("a.txt"), b"recorded file").unwrap();
        let session = root.join("1700000000_session");
        back_up_fixture_directory(&source, &session);
        fs::write(session.join("path.json"), b"unrecorded path").unwrap();
        fs::create_dir_all(session.join("registry/extra")).unwrap();
        fs::write(
            session.join("registry/extra/export.reg"),
            b"unrecorded registry bytes",
        )
        .unwrap();
        let inputs = validate_session(&session, || false).unwrap();
        assert!(inputs.path_snapshot.is_none());
        assert!(inputs.imports.is_empty());
        fs::remove_dir_all(&source).unwrap();
        let rows = restore_session(&session).unwrap();
        assert_eq!(rows, [format!("restored {}", source.display())]);
        assert_eq!(fs::read(source.join("a.txt")).unwrap(), b"recorded file");
    }

    #[cfg(windows)]
    #[test]
    fn manifest_restores_only_the_recorded_files_from_a_directory_with_extra_content() {
        let root = crate::test_support::TempDir::new("restore-extra-member");
        let _store = crate::path_seal::TestStore::new(root.join("seals"));
        let source = root.subdir("source");
        fs::write(source.join("a.txt"), b"backed up").unwrap();
        let session = root.join("1700000000_dir");
        let backed = back_up_fixture_directory(&source, &session);
        fs::write(backed.join("injected.txt"), b"not backed up").unwrap();
        fs::remove_dir_all(&source).unwrap();

        let msgs = restore_session(&session).expect("the session itself is authentic");
        assert!(msgs.iter().any(|m| m.starts_with("restored ")), "{msgs:?}");
        assert_eq!(fs::read(source.join("a.txt")).unwrap(), b"backed up");
        assert!(
            !source.join("injected.txt").exists(),
            "an unbacked file must never be written back"
        );
    }

    #[cfg(windows)]
    #[test]
    fn restore_commits_only_staged_verified_bytes_if_the_source_changes() {
        let root = crate::test_support::TempDir::new("restore-staged-race");
        let _store = crate::path_seal::TestStore::new(root.join("seals"));
        let source = root.subdir("source");
        fs::write(source.join("a.txt"), b"authentic").unwrap();
        let session = root.join("1700000000_dir");
        let backed = back_up_fixture_directory(&source, &session);
        fs::remove_dir_all(&source).unwrap();

        let msgs = restore_with_before_copy(&session, |public| {
            assert_eq!(public, backed);
            fs::write(public.join("a.txt"), b"tampered after verification").unwrap();
            fs::write(public.join("injected.txt"), b"added after verification").unwrap();
        })
        .unwrap();

        assert!(msgs.iter().any(|m| m.starts_with("restored ")), "{msgs:?}");
        assert_eq!(fs::read(source.join("a.txt")).unwrap(), b"authentic");
        assert!(!source.join("injected.txt").exists());
        assert!(fs::read_dir(root.join("seals")).unwrap().all(|entry| !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("stage_")));
    }

    #[cfg(windows)]
    #[test]
    fn a_late_directory_keeps_its_files_and_streams_until_moved_aside() {
        let root = crate::test_support::TempDir::new("restore-late-directory");
        let _store = crate::path_seal::TestStore::new(root.join("seals"));
        let source = root.subdir("source");
        fs::write(source.join("a.txt"), b"backed up").unwrap();
        fs::create_dir(source.join("empty")).unwrap();
        let session = root.join("1700000000_dir");
        back_up_fixture_directory(&source, &session);
        fs::remove_dir_all(&source).unwrap();
        assert_eq!(
            preview_session("1700000000_dir", &session)
                .unwrap()
                .existing,
            0
        );

        let rows = restore_with_before_copy(&session, |_| {
            fs::create_dir(&source).unwrap();
            fs::write(source.join("a.txt"), b"created during restore").unwrap();
            fs::write(source.join("a.txt:NewMetadata"), b"named stream").unwrap();
        })
        .unwrap();
        assert_eq!(
            rows,
            [format!(
                "skipped existing restore target: {}",
                source.display()
            )]
        );
        assert_eq!(
            fs::read(source.join("a.txt")).unwrap(),
            b"created during restore"
        );
        assert_eq!(
            fs::read(source.join("a.txt:NewMetadata")).unwrap(),
            b"named stream"
        );
        assert!(!source.join("empty").exists());

        let preserved = root.join("preserved");
        fs::rename(&source, &preserved).unwrap();
        assert_eq!(
            restore_session(&session).unwrap(),
            [format!("restored {}", source.display())]
        );
        assert_eq!(fs::read(source.join("a.txt")).unwrap(), b"backed up");
        assert!(source.join("empty").is_dir());
        assert_eq!(
            fs::read(preserved.join("a.txt:NewMetadata")).unwrap(),
            b"named stream"
        );
    }

    #[cfg(windows)]
    #[test]
    fn restore_preserves_an_occupied_file_and_continues_with_other_entries() {
        use crate::scanner::ItemKind;
        let root = crate::test_support::TempDir::new("restore-occupied-file");
        let _store = crate::path_seal::TestStore::new(root.join("seals"));
        let target = root.join("late.txt");
        let sibling = root.join("sibling.txt");
        let named = root.join("late.txt:NewMetadata");
        fs::write(&target, b"backed up target").unwrap();
        fs::write(&sibling, b"backed up sibling").unwrap();
        let session = root.subdir("1700000000_files");
        let items = [
            restore_fixture_item(&target, ItemKind::File),
            restore_fixture_item(&sibling, ItemKind::File),
        ];
        let (ok, failed, errors) = crate::backup::backup_items(&items, &session);
        assert_eq!((ok, failed), (2, 0), "{errors:?}");
        let regular_permissions = fs::metadata(&target).unwrap().permissions();
        fs::remove_file(&target).unwrap();
        fs::remove_file(&sibling).unwrap();

        let mut first = true;
        let rows = restore_with_before_copy(&session, |_| {
            if std::mem::take(&mut first) {
                fs::write(&target, b"new live file").unwrap();
                fs::write(&named, b"keep this stream").unwrap();
                let mut perms = fs::metadata(&target).unwrap().permissions();
                perms.set_readonly(true);
                fs::set_permissions(&target, perms).unwrap();
            }
        })
        .unwrap();
        assert_eq!(
            rows,
            [
                format!("skipped existing restore target: {}", target.display()),
                format!("restored {}", sibling.display()),
            ]
        );
        assert_eq!(fs::read(&target).unwrap(), b"new live file");
        assert_eq!(fs::read(&named).unwrap(), b"keep this stream");
        assert_eq!(fs::read(&sibling).unwrap(), b"backed up sibling");
        assert!(fs::metadata(&target).unwrap().permissions().readonly());
        fs::set_permissions(&target, regular_permissions).unwrap();

        // A directory at the original file's name is a conflict as well.
        fs::rename(&target, root.join("preserved.txt")).unwrap();
        fs::create_dir(&target).unwrap();
        fs::write(target.join("keep.txt"), b"existing directory contents").unwrap();
        let rows = restore_session(&session).unwrap();
        assert!(
            rows.iter()
                .all(|row| row.starts_with("skipped existing restore target: ")),
            "{rows:?}"
        );
        assert_eq!(
            fs::read(target.join("keep.txt")).unwrap(),
            b"existing directory contents"
        );
        assert_eq!(
            fs::read(root.join("preserved.txt:NewMetadata")).unwrap(),
            b"keep this stream"
        );
    }

    #[cfg(windows)]
    #[test]
    fn restore_does_not_write_through_a_parent_junction() {
        let root = crate::test_support::TempDir::new("restore-parent-junction");
        let _store = crate::path_seal::TestStore::new(root.join("seals"));
        let parent = root.subdir("source");
        let target = parent.join("a.txt");
        fs::write(&target, b"backed up").unwrap();
        let session = root.subdir("1700000000_file");
        let item = restore_fixture_item(&target, crate::scanner::ItemKind::File);
        let (ok, failed, errors) = crate::backup::backup_items(&[item], &session);
        assert_eq!((ok, failed), (1, 0), "{errors:?}");
        fs::remove_dir_all(&parent).unwrap();
        let outside = root.subdir("outside");
        let junction = std::process::Command::new(crate::regops::sys_tool("cmd.exe"))
            .args(["/c", "mklink", "/J"])
            .arg(&parent)
            .arg(&outside)
            .output()
            .unwrap();
        assert!(junction.status.success(), "{:?}", junction.stderr);
        let rows = restore_session(&session).unwrap();
        assert!(
            rows.iter()
                .any(|row| row.starts_with("restore failed for ")),
            "{rows:?}"
        );
        assert!(!outside.join("a.txt").exists());
        fs::remove_dir(&parent).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn manifest_ignores_added_directories_but_refuses_missing_or_replaced_directories() {
        let root = crate::test_support::TempDir::new("restore-directory-manifest");
        let _store = crate::path_seal::TestStore::new(root.join("seals"));
        let source = root.subdir("source");
        fs::create_dir(source.join("original-empty")).unwrap();
        fs::write(source.join("a.txt"), b"authentic").unwrap();
        let session = root.join("1700000000_dir");
        let backed = back_up_fixture_directory(&source, &session);
        fs::remove_dir_all(&source).unwrap();
        fs::create_dir(backed.join("added-empty")).unwrap();
        fs::write(backed.join("added-empty/injected.txt"), b"unexpected").unwrap();
        let msgs = restore_session(&session).unwrap();
        assert!(msgs.iter().any(|m| m.starts_with("restored ")), "{msgs:?}");
        assert!(!source.join("added-empty").exists());
        assert!(source.join("original-empty").is_dir());
        assert_eq!(fs::read(source.join("a.txt")).unwrap(), b"authentic");
        fs::remove_dir_all(&source).unwrap();
        fs::remove_dir(backed.join("original-empty")).unwrap();
        let msgs = restore_session(&session).unwrap();
        assert!(
            msgs.iter().any(|m| m.contains("missing recorded file")),
            "{msgs:?}"
        );
        assert!(!source.exists());
        fs::write(backed.join("original-empty"), b"wrong type").unwrap();
        let msgs = restore_session(&session).unwrap();
        assert!(
            msgs.iter()
                .any(|m| m.contains("type differs from the manifest")),
            "{msgs:?}"
        );
        assert!(!source.exists());

        let replaced = backed.join("original-empty");
        fs::remove_file(&replaced).unwrap();
        let outside = root.subdir("outside");
        let junction = std::process::Command::new(crate::regops::sys_tool("cmd.exe"))
            .args(["/c", "mklink", "/J"])
            .arg(&replaced)
            .arg(&outside)
            .output()
            .unwrap();
        assert!(junction.status.success(), "{:?}", junction.stderr);
        let msgs = restore_session(&session).unwrap();
        assert!(
            msgs.iter().any(|m| m.starts_with("restore failed for ")),
            "{msgs:?}"
        );
        assert!(!source.exists());
        fs::remove_dir(&replaced).unwrap();
    }

    #[cfg(windows)]
    fn large_manifest_roundtrip(file_count: usize) {
        let root = crate::test_support::TempDir::new("restore-large-manifest");
        let _store = crate::path_seal::TestStore::new(root.join("seals"));
        let source = root.subdir("source");
        let file_name = |i| format!("{i:05}_long-but-ordinary-产品-payload-name.txt");
        for i in 0..file_count {
            fs::write(source.join(file_name(i)), b"x").unwrap();
        }
        let session = root.join("1700000000_dir");
        back_up_fixture_directory(&source, &session);
        let manifest_path = session.join(crate::path_seal::FILE_MANIFEST_NAME);
        assert!(manifest_path.metadata().unwrap().len() > 128 * 1024);
        let seal = crate::path_seal::verified_seal(&session).unwrap();
        assert!(seal.file_digests.is_none() && seal.file_manifest_digest.is_some());
        fs::remove_dir_all(&source).unwrap();
        let msgs = restore_session(&session).unwrap();
        assert!(msgs.iter().any(|m| m.starts_with("restored ")), "{msgs:?}");
        assert_eq!(fs::read_dir(&source).unwrap().count(), file_count);
        assert_eq!(
            fs::read(source.join(file_name(file_count - 1))).unwrap(),
            b"x"
        );
        fs::write(manifest_path, b"{}").unwrap();
        fs::write(source.join(file_name(0)), b"must remain").unwrap();
        assert_eq!(
            restore_session(&session).unwrap_err(),
            "seal:file_manifest_mismatch"
        );
        assert_eq!(fs::read(source.join(file_name(0))).unwrap(), b"must remain");
    }

    #[cfg(windows)]
    #[test]
    fn a_manifest_for_1500_small_files_roundtrips_beyond_the_seal_limit() {
        large_manifest_roundtrip(1500);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "explicit large backup and restore capacity check using 10,000 temporary files"]
    fn a_manifest_for_10000_small_files_roundtrips() {
        large_manifest_roundtrip(10_000);
    }

    /// a recorded Machine scope without snapshot evidence must not
    /// unlock the system PATH — it degrades to the evidence-based fallback.
    #[test]
    fn path_restore_scopes_machine_requires_evidence() {
        use crate::backup::PathSnapshotItem;
        let forged = PathSnapshotItem {
            entry: r"C:\vendor\tool".into(),
            scopes: vec!["Machine".into()],
            user_path: String::new(),
            machine_path: String::new(),
        };
        assert_eq!(
            super::path_restore_scopes(&forged),
            vec!["User".to_string()]
        );

        let evidence = PathSnapshotItem {
            entry: r"C:\vendor\tool".into(),
            scopes: vec!["Machine".into(), "User".into()],
            user_path: r"C:\vendor\tool;C:\Windows".into(),
            machine_path: r"C:\Windows;C:\vendor\tool".into(),
        };
        assert_eq!(
            super::path_restore_scopes(&evidence),
            vec!["Machine".to_string(), "User".to_string()]
        );

        let partial = PathSnapshotItem {
            entry: r"C:\vendor\tool".into(),
            scopes: vec!["Machine".into(), "User".into()],
            user_path: r"C:\vendor\tool".into(),
            machine_path: r"C:\Windows".into(),
        };
        assert_eq!(
            super::path_restore_scopes(&partial),
            vec!["User".to_string()]
        );
    }

    /// short-name requests and trailing-dot segments must not be
    /// misread as redirects. Vacuous when the volume has 8.3 generation off.
    #[cfg(windows)]
    #[test]
    fn same_dir_path_matches_short_and_normalized_forms() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let base = std::env::temp_dir().join(format!(
            "remova_LongDirName_{}_{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&base).unwrap();
        let pin = crate::fsutil::pin_dir_resolved(&base).unwrap();
        let resolved = pin.final_path().to_string();
        drop(pin);
        assert!(super::same_dir_path(&resolved, &base));
        if let Some(short) = crate::fsutil::short_path_form(&base) {
            if short != resolved {
                // Production direction: a = by-handle resolved (long), b = the
                // short-name request.
                assert!(
                    super::same_dir_path(&resolved, Path::new(&short)),
                    "resolved form must match the short-name request: {short}"
                );
            }
        } else {
            eprintln!("skip: volume has no 8.3 aliases");
        }
        assert!(super::same_dir_path(
            &format!("{}.", base.to_string_lossy()),
            &base
        ));
        let _ = fs::remove_dir_all(&base);
    }
}
