use super::{migration_path_key, state_of, MigrationState, PendingMigration, PendingMigrations};
use crate::fsutil;
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

/// The receipt lets an interrupted copy resume after restart. It is never
/// permission to overwrite a file; every existing target entry is checked.
#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Receipt {
    source: String,
    target: String,
    source_id: (u32, u64),
    target_id: (u32, u64),
    pub(super) complete: bool,
    #[serde(default)]
    cleanup_pending: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    transition: Option<Transition>,
}

#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Transition {
    Cutover,
    Rollback,
}

fn receipt_root(_target: &Path) -> io::Result<PathBuf> {
    #[cfg(test)]
    let root = _target
        .parent()
        .ok_or_else(|| io::Error::other("no fixture parent"))?
        .join("receipts");
    #[cfg(all(windows, not(test)))]
    let root = crate::sysops::known_folder(&windows::Win32::UI::Shell::FOLDERID_LocalAppData)
        .ok_or_else(|| io::Error::other("LocalAppData is unavailable"))?
        .join("Remova")
        .join("migration-copies");
    #[cfg(all(not(windows), not(test)))]
    let root = return Err(io::Error::other("directory migration requires Windows"));
    Ok(root)
}

fn receipt_filename(key: &str) -> String {
    format!("{}.json", crate::path_seal::map_digest(key.as_bytes()))
}

fn identity_filename((volume, file): (u32, u64)) -> String {
    receipt_filename(&format!("directory:{volume}:{file}"))
}

fn comparison_key(path: &str) -> String {
    migration_path_key(Path::new(path))
}

pub(super) fn pending() -> io::Result<PendingMigrations> {
    pending_at(&receipt_root(Path::new("unused/receipt"))?)
}

fn pending_at(root: &Path) -> io::Result<PendingMigrations> {
    pending_at_with_locations(root, super::migration_location_rejections)
}

fn pending_at_with_locations(
    root: &Path,
    locations: impl Fn(&[(&str, &Path)]) -> Vec<String>,
) -> io::Result<PendingMigrations> {
    const ENTRY_LIMIT: usize = 256;
    const RESULT_LIMIT: usize = 24;
    let _pins = match fsutil::pin_local_scan_path(root) {
        Ok(pins) => pins,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(PendingMigrations::default())
        }
        Err(error) => return Err(error),
    };
    let mut result = PendingMigrations::default();
    let mut seen = std::collections::HashSet::new();
    for (index, entry) in std::fs::read_dir(root)?.enumerate() {
        if index >= ENTRY_LIMIT || result.entries.len() >= RESULT_LIMIT {
            result.incomplete = true;
            break;
        }
        let Ok(entry) = entry else {
            result.incomplete = true;
            continue;
        };
        let name = entry.file_name();
        if !name
            .to_str()
            .and_then(|value| value.strip_suffix(".json"))
            .is_some_and(|digest| {
                digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
        {
            continue;
        }
        let Ok(saved) = Receipt::read(&entry.path()) else {
            result.incomplete = true;
            continue;
        };
        if seen.contains(&saved.target_id) {
            continue;
        }
        let Some(saved) = Receipt::authoritative(Path::new(&saved.target), saved.target_id) else {
            result.incomplete = true;
            continue;
        };
        let source = saved.source;
        let target = saved.target;
        let rejections = locations(&[
            ("source", Path::new(&source)),
            ("target", Path::new(&target)),
        ]);
        let manual_only = rejections
            .iter()
            .any(|reason| reason == "migration_volume_unsupported");
        if rejections
            .iter()
            .any(|reason| reason != "migration_volume_unsupported")
            || saved.source_id == saved.target_id
            || fsutil::local_directory_id(Path::new(&target)).ok() != Some(saved.target_id)
        {
            result.incomplete = true;
            continue;
        }
        seen.insert(saved.target_id);
        let state = if manual_only {
            MigrationState::Inconsistent
        } else {
            state_of(Path::new(&source), Path::new(&target))
        };
        if !matches!(
            state,
            MigrationState::Absent | MigrationState::Idle | MigrationState::Finished
        ) {
            result.entries.push(PendingMigration {
                manual_only,
                source,
                target,
                state,
            });
        }
    }
    Ok(result)
}

#[cfg(all(test, windows))]
#[test]
fn pending_receipts_include_verified_copy_and_flag_unreadable_entries() {
    let tmp = crate::test_support::TempDir::new("pending-moves");
    let source = tmp.subdir("Source-MixedCase");
    let target = tmp.subdir("Target-MixedCase");
    let idle_source = tmp.subdir("idle-source");
    let idle_target = tmp.subdir("idle-target");
    let mut copy = Receipt::new(&source, &target).unwrap();
    copy.complete = true;
    copy.save(&target).unwrap();
    Receipt::new(&idle_source, &idle_target)
        .unwrap()
        .save(&idle_target)
        .unwrap();
    let root = receipt_root(&target).unwrap();
    std::fs::write(root.join(format!("{}.json", "0".repeat(64))), "bad").unwrap();

    let pending = pending_at(&root).unwrap();
    assert!(pending.incomplete);
    assert_eq!(pending.entries.len(), 2);
    assert!(pending.entries.iter().any(|entry| {
        entry.state == MigrationState::Copied && entry.target == target.to_string_lossy()
    }));
    assert!(pending.entries.iter().any(|entry| {
        entry.state == MigrationState::CopyPending && entry.target == idle_target.to_string_lossy()
    }));
}

#[cfg(all(test, windows))]
#[test]
fn verified_legacy_volume_receipt_is_listed_for_manual_recovery() {
    let tmp = crate::test_support::TempDir::new("pending-legacy-volume");
    let source = tmp.subdir("source");
    let target = tmp.subdir("target");
    let receipt = Receipt::new(&source, &target).unwrap();
    let root = receipt_root(&target).unwrap();
    std::fs::create_dir(&root).unwrap();
    std::fs::write(
        root.join(receipt_filename(&receipt.target)),
        serde_json::to_vec(&receipt).unwrap(),
    )
    .unwrap();
    let pending =
        pending_at_with_locations(&root, |_| vec!["migration_volume_unsupported".into()]).unwrap();
    assert_eq!(pending.entries.len(), 1);
    let entry = &pending.entries[0];
    assert!(entry.manual_only);
    assert_eq!(Path::new(&entry.source), source);
    assert_eq!(Path::new(&entry.target), target);
    assert!(
        pending_at_with_locations(&root, |_| vec!["target_not_local_fixed".into()])
            .unwrap()
            .entries
            .is_empty()
    );
    assert!(!super::supported_filesystem("ReFS"));
}

impl Receipt {
    fn read(path: &Path) -> io::Result<Self> {
        let saved: Self = serde_json::from_str(&fsutil::read_local_scan_text(path)?)?;
        if path.file_name().is_some_and(|name| {
            name == std::ffi::OsStr::new(&identity_filename(saved.target_id))
                || name == std::ffi::OsStr::new(&receipt_filename(&saved.target))
        }) {
            Ok(saved)
        } else {
            Err(io::Error::other(
                "migration receipt does not match its name",
            ))
        }
    }

    fn authoritative(target: &Path, target_id: (u32, u64)) -> Option<Self> {
        let root = receipt_root(target).ok()?;
        let key = comparison_key(&target.to_string_lossy());
        let matches_target =
            |saved: &Self| saved.target_id == target_id && comparison_key(&saved.target) == key;
        match Self::read(&root.join(identity_filename(target_id))) {
            Ok(saved) => return matches_target(&saved).then_some(saved),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }

        // Legacy receipts were keyed by spelling. Resolve aliases before
        // applying phase filters so an old copy cannot shadow cleanup.
        let _pins = fsutil::pin_local_scan_path(&root).ok()?;
        let mut best: Option<Self> = None;
        let mut ambiguous = false;
        for entry in std::fs::read_dir(root)
            .ok()?
            .take(4096)
            .filter_map(Result::ok)
        {
            if entry.path().extension() != Some(std::ffi::OsStr::new("json")) {
                continue;
            }
            let Ok(saved) = Self::read(&entry.path()) else {
                continue;
            };
            if !matches_target(&saved) {
                continue;
            }
            let phase = |receipt: &Self| {
                (
                    receipt.cleanup_pending,
                    receipt.transition.is_some(),
                    receipt.complete,
                )
            };
            if let Some(previous) = &best {
                if previous.source_id != saved.source_id
                    || comparison_key(&previous.source) != comparison_key(&saved.source)
                    || (phase(previous) == phase(&saved) && previous.transition != saved.transition)
                {
                    ambiguous = true;
                }
                if phase(previous) > phase(&saved)
                    || (phase(previous) == phase(&saved) && previous.target <= saved.target)
                {
                    continue;
                }
            }
            best = Some(saved);
        }
        if ambiguous {
            None
        } else {
            best
        }
    }

    fn find(target: &Path, matches: impl Fn(&Self) -> bool) -> Option<Self> {
        let saved = Self::authoritative(target, fsutil::local_directory_id(target).ok()?)?;
        matches(&saved).then_some(saved)
    }

    pub(super) fn new(source: &Path, target: &Path) -> io::Result<Self> {
        Ok(Self {
            source: source.to_string_lossy().into_owned(),
            target: target.to_string_lossy().into_owned(),
            source_id: fsutil::local_directory_id(source)?,
            target_id: fsutil::local_directory_id(target)?,
            complete: false,
            cleanup_pending: false,
            transition: None,
        })
    }

    pub(super) fn load(source: &Path, target: &Path) -> Option<Self> {
        Self::load_with_source_at(source, source, target)
    }

    pub(super) fn load_with_source_at(
        source: &Path,
        source_location: &Path,
        target: &Path,
    ) -> Option<Self> {
        let current = Self::new(source_location, target).ok()?;
        let source_key = comparison_key(&source.to_string_lossy());
        let target_key = comparison_key(&current.target);
        let mut saved = Self::find(target, |saved| {
            !saved.cleanup_pending
                && comparison_key(&saved.source) == source_key
                && comparison_key(&saved.target) == target_key
                && saved.source_id == current.source_id
                && saved.target_id == current.target_id
        })?;
        saved.source = source.to_string_lossy().into_owned();
        saved.target = current.target;
        Some(saved)
    }

    pub(super) fn prepare_cleanup(
        source: &Path,
        target: &Path,
        source_id: (u32, u64),
        target_id: (u32, u64),
    ) -> io::Result<()> {
        Self {
            source: source.to_string_lossy().into_owned(),
            target: target.to_string_lossy().into_owned(),
            source_id,
            target_id,
            complete: true,
            cleanup_pending: true,
            transition: None,
        }
        .save(target)
    }

    #[cfg(windows)]
    pub(super) fn prepare_transition(
        source: &Path,
        target: &Path,
        source_id: (u32, u64),
        target_id: (u32, u64),
        transition: Transition,
    ) -> io::Result<Self> {
        let receipt = Self {
            source: source.to_string_lossy().into_owned(),
            target: target.to_string_lossy().into_owned(),
            source_id,
            target_id,
            complete: true,
            cleanup_pending: false,
            transition: Some(transition),
        };
        receipt.save(target)?;
        Ok(receipt)
    }

    #[cfg(windows)]
    pub(super) fn interrupted(
        source: &Path,
        target: &Path,
        source_id: (u32, u64),
        target_id: (u32, u64),
    ) -> Option<Self> {
        let source = comparison_key(&source.to_string_lossy());
        let target_key = comparison_key(&target.to_string_lossy());
        Self::find(target, |receipt| {
            receipt.complete
                && receipt.transition.is_some()
                && !receipt.cleanup_pending
                && comparison_key(&receipt.source) == source
                && comparison_key(&receipt.target) == target_key
                && receipt.source_id == source_id
                && receipt.target_id == target_id
        })
    }

    #[cfg(windows)]
    pub(super) fn complete_transition(mut self, target: &Path) -> io::Result<()> {
        self.transition = None;
        self.save(target)
    }

    pub(super) fn matches_cleanup(
        source: &Path,
        targets: [&Path; 2],
        source_id: (u32, u64),
        target_id: (u32, u64),
    ) -> bool {
        // The current junction path is stable across equivalent requests.
        // Older receipts may have used the spelling supplied by the caller.
        let source = comparison_key(&source.to_string_lossy());
        targets.into_iter().any(|target| {
            let target_key = comparison_key(&target.to_string_lossy());
            Self::find(target, |receipt| {
                receipt.cleanup_pending
                    && receipt.complete
                    && comparison_key(&receipt.source) == source
                    && comparison_key(&receipt.target) == target_key
                    && receipt.source_id == source_id
                    && receipt.target_id == target_id
            })
            .is_some()
        })
    }

    pub(super) fn finished_with_other_backup(
        source: &Path,
        targets: [&Path; 2],
        target_id: (u32, u64),
        misplaced_id: (u32, u64),
    ) -> bool {
        let source = comparison_key(&source.to_string_lossy());
        targets.into_iter().any(|target| {
            let target_key = comparison_key(&target.to_string_lossy());
            Self::find(target, |receipt| {
                receipt.cleanup_pending
                    && receipt.complete
                    && comparison_key(&receipt.source) == source
                    && comparison_key(&receipt.target) == target_key
                    && receipt.target_id == target_id
                    && receipt.source_id != misplaced_id
            })
            .is_some()
        })
    }

    pub(super) fn save(&self, target: &Path) -> io::Result<()> {
        let root = receipt_root(target)?;
        let _pins = fsutil::create_dirs_pinned(&root)?;
        let path = root.join(identity_filename(self.target_id));
        fsutil::write_bytes_atomic(&path, &serde_json::to_vec(self)?)
    }
}
