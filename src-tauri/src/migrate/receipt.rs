use super::{migration_path_key, state_from, MigrationState, PendingMigration, PendingMigrations};
use crate::fsutil;
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

/// The receipt lets an interrupted copy resume after restart. It is never
/// permission to overwrite a file; every existing target entry is checked.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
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

type DirectoryId = (u32, u64);
const LEGACY_LIMIT: usize = 4096;

fn receipt_name(name: &std::ffi::OsStr) -> bool {
    name.to_str()
        .and_then(|value| value.strip_suffix(".json"))
        .is_some_and(|digest| {
            digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
}

// Resolve aliases before phase filters so an old copy cannot shadow cleanup.
// The same precedence and ambiguity rules apply to listing and execution.
#[derive(Default)]
struct LegacyChoice {
    best: Option<Receipt>,
    ambiguous: bool,
}

impl LegacyChoice {
    fn add(&mut self, saved: Receipt) {
        let phase = |receipt: &Receipt| {
            (
                receipt.cleanup_pending,
                receipt.transition.is_some(),
                receipt.complete,
            )
        };
        if let Some(previous) = &self.best {
            if previous.source_id != saved.source_id
                || comparison_key(&previous.source) != comparison_key(&saved.source)
                || (phase(previous) == phase(&saved) && previous.transition != saved.transition)
            {
                self.ambiguous = true;
            }
            if phase(previous) > phase(&saved)
                || (phase(previous) == phase(&saved) && previous.target <= saved.target)
            {
                return;
            }
        }
        self.best = Some(saved);
    }
    fn finish(self) -> Option<Receipt> {
        if self.ambiguous {
            None
        } else {
            self.best
        }
    }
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
    let mut include = |result: &mut PendingMigrations, saved: Receipt| {
        if seen.contains(&saved.target_id) {
            return;
        }
        let source = &saved.source;
        let target = &saved.target;
        let rejections = locations(&[("source", Path::new(source)), ("target", Path::new(target))]);
        let manual_only = rejections
            .iter()
            .any(|reason| reason == "migration_volume_unsupported");
        if rejections
            .iter()
            .any(|reason| reason != "migration_volume_unsupported")
            || saved.source_id == saved.target_id
            || fsutil::local_directory_id(Path::new(target)).ok() != Some(saved.target_id)
        {
            result.incomplete = true;
            return;
        }
        seen.insert(saved.target_id);
        let state = if manual_only {
            MigrationState::Inconsistent
        } else {
            state_from(Path::new(source), Path::new(target), Lookup::Listed(&saved))
        };
        if !matches!(
            state,
            MigrationState::Absent | MigrationState::Idle | MigrationState::Finished
        ) {
            result.entries.push(PendingMigration {
                manual_only,
                source: saved.source,
                target: saved.target,
                state,
            });
        }
    };

    // Preserve listing order and selection limits. Beyond the listing limit
    // only look for aliases of a candidate we already saw. Never retain the
    // entire legacy directory or reuse a batch across requests.
    enum Candidate {
        Current(Receipt),
        Legacy(DirectoryId, String),
    }
    let mut order = Vec::new();
    let mut aliases = std::collections::HashMap::new();
    let mut complete = true;
    for (index, entry) in std::fs::read_dir(root)?.enumerate() {
        if result.entries.len() >= RESULT_LIMIT {
            result.incomplete = true;
            break;
        }
        if index >= ENTRY_LIMIT {
            result.incomplete = true;
            if aliases.is_empty() {
                break;
            }
            if index >= LEGACY_LIMIT {
                complete = false;
                break;
            }
        }
        let Ok(entry) = entry else {
            result.incomplete = true;
            complete = false;
            continue;
        };
        let name = entry.file_name();
        if !receipt_name(&name) {
            continue;
        }
        let Ok(saved) = Receipt::read(&entry.path()) else {
            result.incomplete = true;
            continue;
        };
        let id = saved.target_id;
        if name == std::ffi::OsStr::new(&identity_filename(id)) {
            if order.is_empty() {
                // Current-only listings can stream and stop as soon as the view is full.
                include(&mut result, saved);
            } else if index < ENTRY_LIMIT {
                order.push(Candidate::Current(saved));
            }
            continue;
        }
        let key = (id, comparison_key(&saved.target));
        if index < ENTRY_LIMIT && !aliases.contains_key(&key) {
            order.push(Candidate::Legacy(id, key.1.clone()));
            aliases.insert(key.clone(), LegacyChoice::default());
        }
        if let Some(choice) = aliases.get_mut(&key) {
            choice.add(saved);
        }
    }

    for candidate in order {
        if result.entries.len() >= RESULT_LIMIT {
            result.incomplete = true;
            break;
        }
        let saved = match candidate {
            Candidate::Current(current) => current,
            Candidate::Legacy(id, key) => {
                let Some(selected) = Receipt::resolve(root, id, &key, || {
                    if !complete {
                        return None;
                    }
                    aliases.remove(&(id, key.clone()))?.finish()
                }) else {
                    result.incomplete = true;
                    continue;
                };
                selected
            }
        };
        include(&mut result, saved);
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

#[cfg(test)]
thread_local! {
    static RECEIPT_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(all(test, windows))]
#[test]
fn current_receipts_stop_at_the_visible_limit_and_refresh_after_a_change() {
    let tmp = crate::test_support::TempDir::new("pending-limit");
    let root = tmp.subdir("receipts");
    let mut originals = Vec::new();
    for index in 0..32 {
        let source = tmp.subdir(&format!("source-{index}"));
        let target = tmp.subdir(&format!("target-{index}"));
        let saved = Receipt::new(&source, &target).unwrap();
        saved.save(&target).unwrap();
        originals.push(saved);
    }
    RECEIPT_READS.set(0);
    let pending = pending_at(&root).unwrap();
    assert!(pending.incomplete);
    assert_eq!(pending.entries.len(), 24);
    assert!(pending
        .entries
        .iter()
        .all(|row| row.state == MigrationState::CopyPending));
    assert_eq!(RECEIPT_READS.get(), 24);
    let first = &pending.entries[0];
    let target = Path::new(&first.target);
    let source = Path::new(&first.source);
    for mut current in originals {
        current.complete = true;
        current.save(Path::new(&current.target)).unwrap();
    }
    assert_eq!(super::state_of(source, target), MigrationState::Copied);
    let next = pending_at(&root).unwrap();
    assert_eq!(next.entries.len(), 24);
    assert!(next
        .entries
        .iter()
        .all(|row| row.state == MigrationState::Copied));
}

#[cfg(all(test, windows))]
#[test]
fn one_listing_reads_each_legacy_receipt_once_and_refreshes_the_next_listing() {
    let tmp = crate::test_support::TempDir::new("pending-batch");
    let root = tmp.subdir("receipts");
    let mut targets = Vec::new();
    for index in 0..24 {
        let source = tmp.subdir(&format!("source-{index}"));
        let target = tmp.subdir(&format!("target-{index}"));
        let mut receipt = Receipt::new(&source, &target).unwrap();
        receipt.complete = true;
        let path = root.join(receipt_filename(&receipt.target));
        let bytes = serde_json::to_vec(&receipt).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        targets.push((receipt, path, bytes));
    }
    RECEIPT_READS.set(0);
    let pending = pending_at(&root).unwrap();
    let reads = RECEIPT_READS.get();
    eprintln!(
        "legacy rows={} successful reads={reads}",
        pending.entries.len()
    );
    assert!(!pending.incomplete);
    assert_eq!(pending.entries.len(), targets.len());
    for (saved, path, bytes) in &targets {
        assert!(pending.entries.iter().any(|row| row.source == saved.source
            && row.target == saved.target
            && row.state == MigrationState::Copied));
        assert_eq!(std::fs::read(path).unwrap(), *bytes);
    }
    assert_eq!(reads, targets.len());
    let (receipt, _, _) = &mut targets[0];
    receipt.complete = false;
    receipt.save(Path::new(&receipt.target)).unwrap();
    let refreshed = pending_at(&root).unwrap();
    assert_eq!(refreshed.entries.len(), targets.len());
    let row = refreshed
        .entries
        .iter()
        .find(|row| row.target == targets[0].0.target)
        .unwrap();
    assert_eq!(row.state, MigrationState::CopyPending);
}

#[cfg(all(test, windows))]
#[test]
fn pending_legacy_aliases_need_agreement_and_never_replace_a_broken_identity_record() {
    let tmp = crate::test_support::TempDir::new("pending-aliases");
    let root = tmp.subdir("receipts");
    let source = tmp.subdir("First");
    let other = tmp.subdir("Second");
    let target = tmp.subdir("Target");
    let put = |saved: &Receipt| {
        std::fs::write(
            root.join(receipt_filename(&saved.target)),
            serde_json::to_vec(saved).unwrap(),
        )
        .unwrap();
    };
    let mut first = Receipt::new(&source, &target).unwrap();
    put(&first);
    let mut alias = Receipt::new(&source, &target).unwrap();
    alias.target = alias.target.replace('\\', "/");
    alias.complete = true;
    put(&alias);
    let matched = pending_at(&root).unwrap();
    assert!(!matched.incomplete);
    assert_eq!(matched.entries.len(), 1);
    assert_eq!(matched.entries[0].state, MigrationState::Copied);
    alias.source = other.to_string_lossy().into_owned();
    alias.source_id = fsutil::local_directory_id(&other).unwrap();
    put(&alias);
    let conflict = pending_at(&root).unwrap();
    assert!(conflict.incomplete && conflict.entries.is_empty());
    assert!(Receipt::load(&source, &target).is_none());
    first.complete = true;
    first.save(&target).unwrap();
    let selected = pending_at(&root).unwrap();
    assert_eq!(selected.entries.len(), 1);
    assert_eq!(Path::new(&selected.entries[0].source), source);
    let identity = root.join(identity_filename(first.target_id));
    std::fs::write(&identity, b"bad").unwrap();
    let broken = pending_at(&root).unwrap();
    assert!(broken.incomplete && broken.entries.is_empty());
    assert!(Receipt::load(&source, &target).is_none());
    assert_eq!(std::fs::read(identity).unwrap(), b"bad");
}

impl Receipt {
    fn read(path: &Path) -> io::Result<Self> {
        let saved: Self = serde_json::from_str(&fsutil::read_local_scan_text(path)?)?;
        if path.file_name().is_some_and(|name| {
            name == std::ffi::OsStr::new(&identity_filename(saved.target_id))
                || name == std::ffi::OsStr::new(&receipt_filename(&saved.target))
        }) {
            #[cfg(test)]
            RECEIPT_READS.set(RECEIPT_READS.get() + 1);
            Ok(saved)
        } else {
            Err(io::Error::other(
                "migration receipt does not match its name",
            ))
        }
    }

    fn authoritative(target: &Path, target_id: DirectoryId) -> Option<Self> {
        let root = receipt_root(target).ok()?;
        let key = comparison_key(&target.to_string_lossy());
        Self::resolve(&root, target_id, &key, || {
            // A single operation must inspect the current directory again.
            let _pins = fsutil::pin_local_scan_path(&root).ok()?;
            let mut legacy = LegacyChoice::default();
            for (index, entry) in std::fs::read_dir(&root).ok()?.enumerate() {
                if index >= LEGACY_LIMIT {
                    return None;
                }
                let entry = entry.ok()?;
                if !receipt_name(&entry.file_name()) {
                    continue;
                }
                let Ok(saved) = Self::read(&entry.path()) else {
                    continue;
                };
                if saved.target_id == target_id && comparison_key(&saved.target) == key {
                    legacy.add(saved);
                }
            }
            legacy.finish()
        })
    }

    // A damaged or mismatched current record must never fall back to an
    // older spelling. Only a missing identity file permits legacy lookup.
    fn resolve(
        root: &Path,
        id: DirectoryId,
        key: &str,
        legacy: impl FnOnce() -> Option<Self>,
    ) -> Option<Self> {
        match Self::read(&root.join(identity_filename(id))) {
            Ok(saved) => {
                (saved.target_id == id && comparison_key(&saved.target) == key).then_some(saved)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => legacy(),
            Err(_) => None,
        }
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
        Lookup::Live.load(source, target)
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
    pub(super) fn complete_transition(mut self, target: &Path) -> io::Result<()> {
        self.transition = None;
        self.save(target)
    }

    pub(super) fn save(&self, target: &Path) -> io::Result<()> {
        let root = receipt_root(target)?;
        let _pins = fsutil::create_dirs_pinned(&root)?;
        let path = root.join(identity_filename(self.target_id));
        fsutil::write_bytes_atomic(&path, &serde_json::to_vec(self)?)
    }
}

// Listing can reuse its selected record for status only. Callers that
// authorize copy, rollback or cleanup always use the live lookup.
pub(super) enum Lookup<'a> {
    Live,
    Listed(&'a Receipt),
}

impl Lookup<'_> {
    fn find(&self, target: &Path, matches: impl Fn(&Receipt) -> bool) -> Option<Receipt> {
        let id = fsutil::local_directory_id(target).ok()?;
        let saved = match self {
            Self::Live => Receipt::authoritative(target, id)?,
            Self::Listed(saved) => {
                if saved.target_id != id
                    || comparison_key(&saved.target) != comparison_key(&target.to_string_lossy())
                {
                    return None;
                }
                (*saved).clone()
            }
        };
        matches(&saved).then_some(saved)
    }
    pub(super) fn load(&self, source: &Path, target: &Path) -> Option<Receipt> {
        let current = Receipt::new(source, target).ok()?;
        let source_key = comparison_key(&source.to_string_lossy());
        let target_key = comparison_key(&current.target);
        let mut saved = self.find(target, |saved| {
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

    #[cfg(windows)]
    pub(super) fn interrupted(
        &self,
        source: &Path,
        target: &Path,
        source_id: (u32, u64),
        target_id: (u32, u64),
    ) -> Option<Receipt> {
        let source = comparison_key(&source.to_string_lossy());
        let target_key = comparison_key(&target.to_string_lossy());
        self.find(target, |receipt| {
            receipt.complete
                && receipt.transition.is_some()
                && !receipt.cleanup_pending
                && comparison_key(&receipt.source) == source
                && comparison_key(&receipt.target) == target_key
                && receipt.source_id == source_id
                && receipt.target_id == target_id
        })
    }

    pub(super) fn matches_cleanup(
        &self,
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
            self.find(target, |receipt| {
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
        &self,
        source: &Path,
        targets: [&Path; 2],
        target_id: (u32, u64),
        misplaced_id: (u32, u64),
    ) -> bool {
        let source = comparison_key(&source.to_string_lossy());
        targets.into_iter().any(|target| {
            let target_key = comparison_key(&target.to_string_lossy());
            self.find(target, |receipt| {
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
}
