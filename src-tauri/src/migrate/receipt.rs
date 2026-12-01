use super::{lower, state_of, MigrationState, PendingMigration, PendingMigrations};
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

fn comparison_key(path: &str) -> String {
    lower(Path::new(path)).replace('/', "\\")
}

pub(super) fn pending() -> io::Result<PendingMigrations> {
    pending_at(&receipt_root(Path::new("unused/receipt"))?)
}

fn pending_at(root: &Path) -> io::Result<PendingMigrations> {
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
        let saved = fsutil::read_local_scan_text(&entry.path())
            .ok()
            .and_then(|text| serde_json::from_str::<Receipt>(&text).ok());
        let Some(saved) =
            saved.filter(|saved| name == std::ffi::OsStr::new(&receipt_filename(&saved.target)))
        else {
            result.incomplete = true;
            continue;
        };
        let source = saved.source;
        let target = saved.target;
        if !super::migration_location_rejections(&[
            ("source", Path::new(&source)),
            ("target", Path::new(&target)),
        ])
        .is_empty()
            || saved.source_id == saved.target_id
            || fsutil::local_directory_id(Path::new(&target)).ok() != Some(saved.target_id)
        {
            result.incomplete = true;
            continue;
        }
        if !seen.insert((saved.source_id, saved.target_id)) {
            continue;
        }
        let state = state_of(Path::new(&source), Path::new(&target));
        if !matches!(
            state,
            MigrationState::Absent | MigrationState::Idle | MigrationState::Finished
        ) {
            result.entries.push(PendingMigration {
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

impl Receipt {
    fn find(target: &Path, matches: impl Fn(&Self) -> bool) -> Option<Self> {
        let root = receipt_root(target).ok()?;
        let canonical = receipt_filename(&comparison_key(&target.to_string_lossy()));
        let read = |path: &Path| {
            let saved: Self =
                serde_json::from_str(&fsutil::read_local_scan_text(path).ok()?).ok()?;
            if path.file_name()? != std::ffi::OsStr::new(&receipt_filename(&saved.target)) {
                return None;
            }
            matches(&saved).then_some(saved)
        };
        let requested = receipt_filename(&target.to_string_lossy());
        if let Some(saved) = read(&root.join(&requested)).or_else(|| read(&root.join(&canonical))) {
            return Some(saved);
        }

        // Older versions hashed the spelling supplied by the caller, including
        // any forward slashes. Discover that key without guessing its spelling.
        let _pins = fsutil::pin_local_scan_path(&root).ok()?;
        std::fs::read_dir(root)
            .ok()?
            .take(4096)
            .filter_map(Result::ok)
            .find_map(|entry| {
                let name = entry.file_name();
                let (digest, extension) = name.to_str()?.rsplit_once('.')?;
                if name == std::ffi::OsStr::new(&canonical)
                    || extension != "json"
                    || digest.len() != 64
                    || !digest.bytes().all(|byte| byte.is_ascii_hexdigit())
                {
                    return None;
                }
                read(&entry.path())
            })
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
        let path = root.join(receipt_filename(&self.target));
        fsutil::write_bytes_atomic(&path, &serde_json::to_vec(self)?)
    }
}
