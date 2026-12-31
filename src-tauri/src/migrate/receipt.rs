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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    restored: bool,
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

#[cfg(all(test, windows))]
thread_local! {
    static FIXTURE_ROOT: std::cell::RefCell<Option<PathBuf>>= const {std::cell::RefCell::new(None)};
}

// Production keeps a single receipt directory per account, independent
// of the destination. Share one isolated fixture across nested paths too.
#[cfg(all(test, windows))]
pub(super) struct TestReceipts(Option<PathBuf>);
#[cfg(all(test, windows))]
impl TestReceipts {
    pub(super) fn under(root: &Path) -> Self {
        Self(FIXTURE_ROOT.replace(Some(root.join("receipts"))))
    }
}
#[cfg(all(test, windows))]
impl Drop for TestReceipts {
    fn drop(&mut self) {
        FIXTURE_ROOT.replace(self.0.take());
    }
}

fn receipt_root(_target: &Path) -> io::Result<PathBuf> {
    #[cfg(all(test, windows))]
    if let Some(root) = FIXTURE_ROOT.with_borrow(Clone::clone) {
        return Ok(root);
    }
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

fn reminder_root(root: &Path) -> PathBuf {
    root.with_file_name("migration-reminders")
}

// Reminder metadata never participates in migration authorization. Bind it
// to the published receipt version, so replacing that receipt retires it.
#[cfg(windows)]
#[derive(Clone, Serialize, Deserialize)]
#[serde(from = "ReminderRecord", into = "ReminderRecord")]
struct CopyReminder {
    revision: String,
    // Missing evidence is neither an affirmative rollback nor a fresh copy.
    source_restored: Option<bool>,
    dismissed: bool,
}

// Older readers require a boolean. Preserve the third state separately so
// they can still honor dismissal, without claiming a rollback on upgrade.
#[cfg(windows)]
#[derive(Serialize, Deserialize)]
struct ReminderRecord {
    revision: String,
    source_restored: Option<bool>,
    #[serde(default)]
    restoration_unknown: bool,
    dismissed: bool,
}

#[cfg(windows)]
impl From<CopyReminder> for ReminderRecord {
    fn from(value: CopyReminder) -> Self {
        Self {
            revision: value.revision,
            source_restored: Some(value.source_restored.unwrap_or(false)),
            restoration_unknown: value.source_restored.is_none(),
            dismissed: value.dismissed,
        }
    }
}

#[cfg(windows)]
impl From<ReminderRecord> for CopyReminder {
    fn from(value: ReminderRecord) -> Self {
        Self {
            revision: value.revision,
            source_restored: value.source_restored.filter(|_| !value.restoration_unknown),
            dismissed: value.dismissed,
        }
    }
}

#[cfg(windows)]
impl CopyReminder {
    fn read(root: &Path, saved: &Receipt) -> io::Result<(PathBuf, Self)> {
        use std::os::windows::fs::MetadataExt;

        let name = identity_filename(saved.target_id);
        let primary = root.join(&name);
        let pins = match fsutil::pin_local_scan_path(&primary) {
            Ok(pins) => pins,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fsutil::pin_local_scan_path(&root.join(receipt_filename(&saved.target)))?
            }
            Err(error) => return Err(error),
        };
        let pin = pins.last().ok_or_else(|| io::Error::other(UNVERIFIED))?;
        let metadata = fsutil::pin_metadata(pin)?;
        if !metadata.is_file()
            || !saved.complete
            || saved.cleanup_pending
            || saved.transition.is_some()
        {
            return Err(io::Error::other(UNVERIFIED));
        }
        // The listing has already resolved and parsed the authoritative
        // receipt. Only its filesystem revision is needed for display here.
        let (volume, file) = pin.file_identity()?;
        let modified = metadata.last_write_time();
        let revision = format!("{volume}-{file}-{modified}");
        let note = reminder_root(root).join(name);
        let existing = fsutil::read_local_scan_text_with_limit(&note, 2048)
            .ok()
            .and_then(|text| serde_json::from_str::<Self>(&text).ok())
            .filter(|entry| entry.revision == revision);
        Ok((
            note,
            existing.unwrap_or(Self {
                revision,
                source_restored: saved.restored.then_some(true),
                dismissed: false,
            }),
        ))
    }

    fn save(&self, path: &Path) -> io::Result<()> {
        let parent = path.parent().ok_or_else(|| io::Error::other(UNVERIFIED))?;
        let _pins = fsutil::create_dirs_pinned(parent)?;
        fsutil::write_index_record(path, &serde_json::to_vec(self)?, true)
    }
}

#[cfg(windows)]
pub(super) fn copy_display(saved: &Receipt, target: &Path) -> Option<bool> {
    if saved.restored {
        return Some(true);
    }
    let root = receipt_root(target).ok()?;
    CopyReminder::read(&root, saved).ok()?.1.source_restored
}

#[cfg(windows)]
pub(super) fn dismiss_copy_reminder(
    source: &Path,
    target: &Path,
    revision: &str,
) -> Result<(), String> {
    let _guard = crate::executor::cleanup_lock()?;
    let changed = || "migrate:reminder_changed".to_owned();
    let saved = Receipt::load(source, target).ok_or_else(changed)?;
    if saved.transition.is_some() || super::state_of(source, target) != MigrationState::Copied {
        return Err(changed());
    }
    let root = receipt_root(target).map_err(|_| changed())?;
    let (path, mut reminder) = CopyReminder::read(&root, &saved).map_err(|_| changed())?;
    if reminder.revision != revision {
        return Err(changed());
    }
    if !reminder.dismissed {
        reminder.dismissed = true;
        reminder
            .save(&path)
            .map_err(|_| "migrate:reminder_save_failed".to_owned())?;
    }
    Ok(())
}

fn comparison_key(path: &str) -> String {
    migration_path_key(Path::new(path))
}

type DirectoryId = (u32, u64);
const LEGACY_LIMIT: usize = 4096;
const FULL: &str = "target_migration_capacity";
const OCCUPIED: &str = "target_migration_conflict";
const UNVERIFIED: &str = "target_migration_unverified";

// A spelling is interchangeable only while both local paths open as
// the recorded directory. Neither the ID alone nor a UI notice authorizes a
// renamed directory, a replacement, a junction, or an unresolved suffix.
fn verified_long_directory(path: &Path, expected: DirectoryId) -> Option<String> {
    #[cfg(windows)]
    {
        if !path.as_os_str().as_encoded_bytes().contains(&b'~') {
            return None;
        }
        let expanded = fsutil::expand_short_prefix(path)?;
        if expanded.uncertain_tail != 0
            || fsutil::local_directory_id(path).ok()? != expected
            || fsutil::local_directory_id(Path::new(&expanded.spelling)).ok()? != expected
        {
            return None;
        }
        Some(expanded.spelling)
    }
    #[cfg(not(windows))]
    {
        let _ = (path, expected);
        None
    }
}

fn target_key(path: &Path, id: DirectoryId) -> String {
    match verified_long_directory(path, id) {
        Some(long) => comparison_key(&long),
        None => migration_path_key(path),
    }
}

// The source itself may be absent or a junction after cutover. Its leaf
// determines the backup and cleanup siblings and must never be substituted.
// Only an ordinary parent proven to be the same directory can be expanded.
fn verified_source_path(source: &Path) -> Option<PathBuf> {
    let parent = source.parent()?;
    if !parent.as_os_str().as_encoded_bytes().contains(&b'~') {
        return None;
    }
    let parent_id = fsutil::local_directory_id(parent).ok()?;
    let expanded = verified_long_directory(parent, parent_id)?;
    Some(PathBuf::from(expanded).join(source.file_name()?))
}

fn source_key(source: &str) -> String {
    let path = Path::new(source);
    migration_path_key(verified_source_path(path).as_deref().unwrap_or(path))
}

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
            if previous.location_key() != saved.location_key()
                || previous.source_id != saved.source_id
                || previous.origin_key() != saved.origin_key()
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
    let _pins = match fsutil::pin_local_scan_path(root) {
        Ok(pins) => pins,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(PendingMigrations::default())
        }
        Err(error) => return Err(error),
    };
    Ok(pending_entries(root, locations, std::fs::read_dir(root)?))
}

fn pending_entries(
    root: &Path,
    locations: impl Fn(&[(&str, &Path)]) -> Vec<String>,
    entries: impl Iterator<Item = io::Result<std::fs::DirEntry>>,
) -> PendingMigrations {
    const ENTRY_LIMIT: usize = 256;
    const RESULT_LIMIT: usize = 24;
    let mut result = PendingMigrations::default();
    let mut seen = std::collections::HashSet::new();
    let mut include = |result: &mut PendingMigrations, mut saved: Receipt| {
        if seen.contains(&saved.target_id) {
            return;
        }
        if let Some(original) = saved.copy_source_name() {
            saved.source = original;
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
            #[cfg(windows)]
            let reminder = if state == MigrationState::Copied && saved.transition.is_none() {
                CopyReminder::read(root, &saved)
                    .ok()
                    .map(|(_, reminder)| reminder)
            } else {
                None
            };
            #[cfg(windows)]
            if reminder.as_ref().is_some_and(|entry| entry.dismissed) {
                return;
            }
            result.entries.push(PendingMigration {
                manual_only,
                source: saved.source,
                target: saved.target,
                state,
                #[cfg(windows)]
                source_restored: saved.restored
                    || reminder
                        .as_ref()
                        .is_some_and(|entry| entry.source_restored == Some(true)),
                #[cfg(windows)]
                copy_reminder: reminder.map(|entry| entry.revision),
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
    let mut aliases = std::collections::HashMap::<_, LegacyChoice>::new();
    let mut complete = true;
    // A current receipt is authoritative regardless of enumeration order.
    // Do not defer the remaining current rows just because an older name
    // for the same directory was encountered.
    let mut current_names = std::collections::HashSet::new();
    for (index, entry) in entries.enumerate() {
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
        if !receipt_name(&name) || current_names.contains(&name) {
            continue;
        }
        let Ok(saved) = Receipt::read(&entry.path()) else {
            result.incomplete = true;
            continue;
        };
        let id = saved.target_id;
        let current_name = std::ffi::OsString::from(identity_filename(id));
        if current_names.contains(&current_name) {
            continue;
        }
        let saved = if name == current_name {
            saved
        } else {
            // A legacy file can appear first. Prefer the current file only
            // after checking the target. A damaged record blocks fallback.
            let key = (id, saved.location_key());
            if let Some(choice) = aliases.get_mut(&key) {
                choice.add(saved);
                continue;
            }
            if index >= ENTRY_LIMIT {
                continue;
            }
            match Receipt::read(&root.join(&current_name)) {
                Ok(primary) if primary.target_id == id && primary.location_key() == key.1 => {
                    primary
                }
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    let mut choice = LegacyChoice::default();
                    choice.add(saved);
                    order.push(Candidate::Legacy(id, key.1.clone()));
                    aliases.insert(key, choice);
                    continue;
                }
                _ => {
                    result.incomplete = true;
                    continue;
                }
            }
        };
        current_names.insert(current_name);
        if order.is_empty() {
            include(&mut result, saved);
        } else if index < ENTRY_LIMIT {
            order.push(Candidate::Current(saved));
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
                let Ok(Some(selected)) = Receipt::resolve(root, id, &key, || {
                    if !complete {
                        return Err(UNVERIFIED);
                    }
                    Ok(aliases
                        .remove(&(id, key.clone()))
                        .ok_or(UNVERIFIED)?
                        .finish())
                }) else {
                    result.incomplete = true;
                    continue;
                };
                selected
            }
        };
        include(&mut result, saved);
    }
    result
}

// Workspaces and temporary roots may themselves use short names. Compute
// the expected spelling through the OS, independently of the receipt parser,
// and require it to identify the original object.
#[cfg(all(test, windows))]
fn expected_current_path(path: &Path) -> String {
    let full = fsutil::long_path_form(path).expect("fixture must have a long path");
    assert_eq!(
        fsutil::local_directory_id(Path::new(&full)).unwrap(),
        fsutil::local_directory_id(path).unwrap()
    );
    full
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
        entry.state == MigrationState::Copied
            && entry.target == expected_current_path(&target)
            && entry.source == expected_current_path(&source)
    }));
    assert!(pending.entries.iter().any(|entry| {
        entry.state == MigrationState::CopyPending
            && entry.target == expected_current_path(&idle_target)
            && entry.source == expected_current_path(&idle_source)
    }));
}

#[cfg(all(test, windows))]
#[test]
fn dismissed_copy_reminders_survive_downgrade_without_inventing_a_transition() {
    #[derive(Deserialize)]
    struct Legacy {
        source_restored: bool,
        dismissed: bool,
    }
    for state in [None, Some(false), Some(true)] {
        let reminder = CopyReminder {
            revision: "r".into(),
            source_restored: state,
            dismissed: true,
        };
        let file = crate::test_support::TempDir::new("reminder-roundtrip");
        let path = file.join("reminder.json");
        reminder.save(&path).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let legacy: Legacy = serde_json::from_slice(&bytes).unwrap();
        assert!(legacy.dismissed);
        assert_eq!(legacy.source_restored, state == Some(true));
        let current: CopyReminder = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(current.source_restored, state);
        assert!(current.dismissed);
        let prior = serde_json::json!({"revision":"r","source_restored":state,"dismissed":true});
        assert_eq!(
            serde_json::from_value::<CopyReminder>(prior)
                .unwrap()
                .source_restored,
            state
        );
    }
}

#[cfg(all(test, windows))]
#[test]
fn copied_status_reads_one_authority_and_never_promotes_an_uncertain_copy() {
    for mode in ["modern", "legacy", "full", "blocked", "corrupt"] {
        let tmp = crate::test_support::TempDir::new("copy-status");
        let source = tmp.subdir("source");
        let target = tmp.subdir("target");
        std::fs::write(target.join("keep"), b"retained").unwrap();
        let mut copy = Receipt::new(&source, &target).unwrap();
        copy.complete = true;
        let root = receipt_root(&target).unwrap();
        let notes = reminder_root(&root);
        let note = notes.join(identity_filename(copy.target_id));
        if mode == "blocked" {
            std::fs::write(&notes, b"occupied").unwrap();
        }
        copy.save(&target).unwrap();
        if mode == "blocked" || mode == "corrupt" {
            copy.clone().complete_rollback(&target).unwrap();
            if mode == "corrupt" {
                std::fs::write(&note, b"broken").unwrap();
            }
            let value = serde_json::to_value(super::status(&source, &target)).unwrap();
            assert_eq!(
                value,
                serde_json::json!({"source_restored":false}),
                "{mode}"
            );
            assert_eq!(super::state_of(&source, &target), MigrationState::Copied);
            assert!(!Receipt::load(&source, &target).unwrap().restored);
            assert_eq!(std::fs::read(target.join("keep")).unwrap(), b"retained");
            continue;
        }
        if mode != "modern" {
            legacy_copy_record(&target);
        }
        if mode == "full" {
            fill_history(&root);
        }
        RECEIPT_READS.set(0);
        assert_eq!(super::state_of(&source, &target), MigrationState::Copied);
        let one = RECEIPT_READS.get();
        RECEIPT_READS.set(0);
        let _ = super::status(&source, &target);
        assert_eq!(RECEIPT_READS.get(), one, "{mode}");
    }
}

#[cfg(all(test, windows))]
#[test]
fn rollback_copy_reminder_is_separate_from_the_receipt_and_scoped_to_its_revision() {
    let tmp = crate::test_support::TempDir::new("dismiss-migration-reminder");
    let source = tmp.subdir("source");
    let target = tmp.subdir("target");
    let other_target = tmp.subdir("other");
    for directory in [&source, &target] {
        std::fs::write(directory.join("keep.txt"), b"same data").unwrap();
    }
    let mut copy = Receipt::new(&source, &target).unwrap();
    copy.complete = true;
    copy.save(&target).unwrap();
    let other_source = tmp.subdir("other-source");
    Receipt::new(&other_source, &other_target)
        .unwrap()
        .save(&other_target)
        .unwrap();
    let root = receipt_root(&target).unwrap();
    let first = pending_at(&root)
        .unwrap()
        .entries
        .into_iter()
        .find(|entry| entry.state == MigrationState::Copied)
        .unwrap();
    assert!(!first.source_restored);
    let first_revision = first.copy_reminder.unwrap();

    copy.clone().complete_rollback(&target).unwrap();
    let restored = pending_at(&root)
        .unwrap()
        .entries
        .into_iter()
        .find(|entry| entry.state == MigrationState::Copied)
        .unwrap();
    assert!(restored.source_restored);
    let current_display = || serde_json::to_value(super::status(&source, &target)).unwrap();
    assert_eq!(
        current_display(),
        serde_json::json!({"source_restored":true})
    );
    assert!(
        !Receipt::load(&source, &target).unwrap().restored,
        "a nonempty target remains reserved"
    );
    let revision = restored.copy_reminder.unwrap();
    assert_ne!(first_revision, revision);
    assert!(dismiss_copy_reminder(&source, &target, &first_revision).is_err());
    assert!(dismiss_copy_reminder(&other_source, &other_target, &revision).is_err());

    let receipt_path = root.join(identity_filename(copy.target_id));
    let before = std::fs::read(&receipt_path).unwrap();
    dismiss_copy_reminder(&source, &target, &revision).unwrap();
    dismiss_copy_reminder(&source, &target, &revision).unwrap();
    assert_eq!(std::fs::read(&receipt_path).unwrap(), before);
    for directory in [&source, &target] {
        assert_eq!(
            std::fs::read(directory.join("keep.txt")).unwrap(),
            b"same data"
        );
    }
    assert_eq!(
        current_display(),
        serde_json::json!({"source_restored":true})
    );
    let remaining = pending_at(&root).unwrap().entries;
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].state, MigrationState::CopyPending);
    assert!(remaining[0].copy_reminder.is_none());

    copy.save(&target).unwrap();
    let fresh = pending_at(&root)
        .unwrap()
        .entries
        .into_iter()
        .find(|entry| entry.state == MigrationState::Copied)
        .unwrap();
    assert!(!fresh.source_restored);
    assert_eq!(current_display(), "copied");
    assert_ne!(fresh.copy_reminder.as_deref(), Some(revision.as_str()));
    assert!(dismiss_copy_reminder(&source, &target, &revision).is_err());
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
    static SOURCE_OBSERVATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static RECEIPT_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static CANCEL_ON_READ: std::cell::Cell<Option<(usize, u32)>> = const { std::cell::Cell::new(None) };
}

#[cfg(all(test, windows))]
#[test]
fn a_previous_copy_cannot_strand_the_next_move_from_the_same_source() {
    use super::{backup_path, copy_phase, cutover, finish, recover, rollback, state_of};
    let mut bad = Vec::new();
    for previous in ["copied", "rolled_back"] {
        for operation in ["rollback", "finish", "interrupt", "retry"] {
            let tmp = crate::test_support::TempDir::new("move-same-source");
            let _root = TestReceipts::under(tmp.path());
            let source = tmp.subdir("source");
            let first = tmp.join("previous");
            let second = tmp.join("current");
            let data = source.join("file");
            std::fs::write(&data, b"original").unwrap();
            let (src, a, b) = (
                source.to_str().unwrap(),
                first.to_str().unwrap(),
                second.to_str().unwrap(),
            );
            copy_phase(src, a).unwrap();
            if previous == "rolled_back" {
                assert!(cutover(src, a).ok);
                assert!(rollback(src, a).ok);
            }
            let root = receipt_root(&first).unwrap();
            let earlier = root.join(identity_filename(
                fsutil::local_directory_id(&first).unwrap(),
            ));
            let old = std::fs::read(&earlier).unwrap();
            copy_phase(src, b).unwrap();
            let current = Receipt::new(&source, &second).unwrap();
            if operation == "interrupt" {
                Receipt::prepare_transition(
                    &source,
                    &second,
                    current.source_id,
                    current.target_id,
                    Transition::Cutover,
                )
                .unwrap();
                std::fs::rename(&source, backup_path(&source)).unwrap();
            } else {
                let switch = cutover(src, b);
                if !switch.ok {
                    eprintln!("switch rejected: {:?}", switch.error);
                    bad.push((previous, operation));
                    continue;
                }
            }
            let observed = state_of(&source, &second);
            let ok = match operation {
                "interrupt" => observed == MigrationState::RecoveryPending && recover(src, b).ok,
                "finish" => {
                    observed == MigrationState::CutOver
                        && finish(src, b, true).is_ok()
                        && state_of(&source, &second) == MigrationState::Finished
                }
                "retry" => {
                    observed == MigrationState::CutOver
                        && rollback(src, b).ok
                        && cutover(src, a).ok
                        && rollback(src, a).ok
                }
                _ => observed == MigrationState::CutOver && rollback(src, b).ok,
            };
            eprintln!("prior={previous} next={operation} state={observed:?} completed={ok}");
            if operation != "retry" {
                assert_eq!(std::fs::read(&earlier).unwrap(), old);
            }
            assert_eq!(std::fs::read(first.join("file")).unwrap(), b"original");
            assert_eq!(std::fs::read(second.join("file")).unwrap(), b"original");
            if !ok {
                bad.push((previous, operation));
                continue;
            }
            assert!(!backup_path(&source).exists());
            assert_eq!(std::fs::read(&data).unwrap(), b"original");
            if operation != "finish" {
                assert_eq!(
                    fsutil::local_directory_id(&source).unwrap(),
                    current.source_id
                );
            }
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

#[cfg(all(test, windows))]
#[test]
fn inactive_move_history_does_not_change_when_the_source_becomes_a_link() {
    use super::{
        backup_path, copy_phase, cutover, finish, pending_path, plan, recover, rollback, state_of,
    };
    let mut failures = Vec::new();
    for layout in [
        "child-target",
        "same-name",
        "parent-target",
        "child-source",
        "archive-name",
        "pending-name",
    ] {
        for action in ["rollback", "finish", "interrupted"] {
            let tmp = crate::test_support::TempDir::new("move-history");
            let _root = TestReceipts::under(tmp.path());
            let source = tmp.subdir("Application root");
            let relative = if matches!(layout, "child-source" | "archive-name" | "pending-name") {
                std::fs::create_dir(source.join("Child")).unwrap();
                "Child"
            } else {
                ""
            };
            let original = if relative.is_empty() {
                source.clone()
            } else {
                source.join(relative)
            };
            std::fs::write(original.join("document"), b"preserve").unwrap();
            let first = match layout {
                "parent-target" => tmp.subdir("Container").join("Old"),
                "archive-name" => backup_path(&source),
                "pending-name" => pending_path(&source),
                _ => tmp.join("First destination"),
            };
            let (a, t1) = (original.to_str().unwrap(), first.to_str().unwrap());
            copy_phase(a, t1).unwrap();
            if action == "finish" {
                assert!(cutover(a, t1).ok);
                assert!(rollback(a, t1).ok);
            }
            let old_id = fsutil::local_directory_id(&first).unwrap();
            let record = receipt_root(&first)
                .unwrap()
                .join(identity_filename(old_id));
            let bytes = std::fs::read(&record).unwrap();
            let preserved = if matches!(
                layout,
                "parent-target" | "same-name" | "archive-name" | "pending-name"
            ) {
                let moved = tmp.join("Retained copy");
                std::fs::rename(&first, &moved).unwrap();
                moved
            } else {
                first.clone()
            };
            let second = match layout {
                "child-target" => first.join("New"),
                "same-name" => first.clone(),
                "parent-target" => first.parent().unwrap().to_path_buf(),
                _ => tmp.join("Second destination"),
            };
            let (src, dst) = (source.to_str().unwrap(), second.to_str().unwrap());
            let decision = plan(src, dst);
            assert!(
                decision.rejections.is_empty(),
                "{layout} {action}: {:?}",
                decision.rejections
            );
            copy_phase(src, dst).unwrap();
            let active = Receipt::new(&source, &second).unwrap();
            assert_ne!(active.target_id, old_id);
            if action == "interrupted" {
                Receipt::prepare_transition(
                    &source,
                    &second,
                    active.source_id,
                    active.target_id,
                    Transition::Cutover,
                )
                .unwrap();
                std::fs::rename(&source, backup_path(&source)).unwrap();
            } else {
                let switch = cutover(src, dst);
                assert!(switch.ok, "{layout} {action}: {:?}", switch.error);
            }
            let state = state_of(&source, &second);
            let ok = match action {
                "interrupted" => state == MigrationState::RecoveryPending && recover(src, dst).ok,
                "finish" => {
                    state == MigrationState::CutOver
                        && finish(src, dst, true).is_ok()
                        && state_of(&source, &second) == MigrationState::Finished
                }
                _ => state == MigrationState::CutOver && rollback(src, dst).ok,
            };
            eprintln!("layout={layout} action={action} state={state:?} done={ok}");
            if !ok {
                failures.push((layout, action));
            }
            assert_eq!(std::fs::read(record).unwrap(), bytes);
            assert_eq!(fsutil::local_directory_id(&preserved).unwrap(), old_id);
            assert_eq!(
                std::fs::read(preserved.join("document")).unwrap(),
                b"preserve"
            );
            assert_eq!(
                fsutil::local_directory_id(&second).unwrap(),
                active.target_id
            );
            assert_eq!(
                std::fs::read(second.join(relative).join("document")).unwrap(),
                b"preserve"
            );
            if ok {
                assert_eq!(
                    std::fs::read(original.join("document")).unwrap(),
                    b"preserve"
                );
                if action != "finish" {
                    assert_eq!(
                        fsutil::local_directory_id(&source).unwrap(),
                        active.source_id
                    );
                }
                assert!(!backup_path(&source).exists() && !pending_path(&source).exists());
            }
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[cfg(all(test, windows))]
#[test]
fn switching_one_source_cannot_capture_a_different_active_move_in_a_previous_copy() {
    use super::{backup_path, copy_phase, cutover, plan, recover, rollback, state_of};
    let mut wrong = Vec::new();
    for variant in ["independent", "interrupted", "child", "child-interrupted"] {
        let tmp = crate::test_support::TempDir::new("independent-roots");
        let _root = TestReceipts::under(tmp.path());
        let source = tmp.subdir("Source");
        let original = if variant.starts_with("child") {
            tmp.subdir("Source\\nested")
        } else {
            source.clone()
        };
        let history = tmp.join("First copy");
        let next = tmp.join("Live move");
        let other = tmp.subdir("Other source");
        let other_dst = history.join("Next folder");
        std::fs::write(original.join("one"), b"first").unwrap();
        std::fs::write(other.join("two"), b"second").unwrap();
        let (a, b, c, d) = (
            source.to_str().unwrap(),
            next.to_str().unwrap(),
            other.to_str().unwrap(),
            other_dst.to_str().unwrap(),
        );
        copy_phase(original.to_str().unwrap(), history.to_str().unwrap()).unwrap();
        let record = receipt_root(&history).unwrap().join(identity_filename(
            fsutil::local_directory_id(&history).unwrap(),
        ));
        let saved = std::fs::read(&record).unwrap();
        copy_phase(c, d).unwrap();
        assert!(cutover(c, d).ok);
        assert_eq!(state_of(&other, &other_dst), MigrationState::CutOver);
        let external = tmp.subdir("External");
        assert!(
            !plan(
                external.to_str().unwrap(),
                other_dst.join("blocked").to_str().unwrap()
            )
            .ok
        );
        copy_phase(a, b).unwrap();
        let interrupted = variant.ends_with("interrupted");
        if interrupted {
            let active = Receipt::new(&source, &next).unwrap();
            Receipt::prepare_transition(
                &source,
                &next,
                active.source_id,
                active.target_id,
                Transition::Cutover,
            )
            .unwrap();
            std::fs::rename(&source, backup_path(&source)).unwrap();
        } else {
            assert!(cutover(a, b).ok);
        }
        let state = state_of(&other, &other_dst);
        let restored = rollback(c, d).ok;
        eprintln!("independent move {variant}: {state:?}, rollback={restored}");
        if state != MigrationState::CutOver || !restored {
            wrong.push(variant);
        }
        // Never admit another operation to a real reservation.
        assert!(
            !plan(
                external.to_str().unwrap(),
                next.join("blocked").to_str().unwrap()
            )
            .ok
        );
        assert!(
            !plan(
                external.to_str().unwrap(),
                backup_path(&source).join("blocked").to_str().unwrap()
            )
            .ok
        );
        assert!(if interrupted {
            recover(a, b).ok
        } else {
            rollback(a, b).ok
        });
        if !restored {
            assert!(rollback(c, d).ok);
        }
        assert_eq!(std::fs::read(&record).unwrap(), saved);
        assert_eq!(std::fs::read(original.join("one")).unwrap(), b"first");
        assert_eq!(std::fs::read(history.join("one")).unwrap(), b"first");
        assert_eq!(std::fs::read(other.join("two")).unwrap(), b"second");
        assert_eq!(std::fs::read(other_dst.join("two")).unwrap(), b"second");
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[cfg(all(test, windows))]
#[test]
fn publication_never_strands_new_or_legacy_moves_at_the_receipt_limit() {
    use super::{copy_phase, cutover, plan, rollback, state_of};
    let tmp = crate::test_support::TempDir::new("move-space");
    let _root = TestReceipts::under(tmp.path());
    let from = tmp.subdir("Legacy origin");
    let to = tmp.join("Legacy copy");
    let (a, b) = (from.to_str().unwrap(), to.to_str().unwrap());
    std::fs::write(from.join("file"), b"existing").unwrap();
    copy_phase(a, b).unwrap();
    let root = receipt_root(&to).unwrap();
    let current = root.join(identity_filename(fsutil::local_directory_id(&to).unwrap()));
    // Legacy filenames authenticate the persisted spelling, even when the
    // caller reached the same directory through a short parent.
    let entry = Receipt::read(&current).unwrap();
    let old = root.join(receipt_filename(&entry.target));
    std::fs::rename(current, &old).unwrap();
    assert!(Receipt::read(&old).unwrap() == entry);
    assert_eq!(state_of(&from, &to), MigrationState::Copied);
    std::fs::write(root.join(".remova-guard-0-0"), []).unwrap();
    for index in 0..LEGACY_LIMIT - 3 {
        std::fs::write(root.join(index.to_string()), []).unwrap();
    }
    let count = || std::fs::read_dir(&root).unwrap().count();
    assert_eq!(count(), LEGACY_LIMIT - 1);
    let second = tmp.subdir("Next origin");
    std::fs::write(second.join("marker"), b"second").unwrap();
    let dst = tmp.join("Next copy");
    let (c, d) = (second.to_str().unwrap(), dst.to_str().unwrap());
    assert!(plan(c, d).ok);
    copy_phase(c, d).unwrap();
    assert_eq!(count(), LEGACY_LIMIT);
    assert!(cutover(c, d).ok);
    let third = tmp.subdir("Not yet moved");
    std::fs::write(third.join("safe"), b"retain").unwrap();
    let dest = tmp.join("Not yet created");
    let (e, f) = (third.to_str().unwrap(), dest.to_str().unwrap());
    let decision = plan(e, f);
    let attempt = copy_phase(e, f);
    eprintln!(
        "limit {LEGACY_LIMIT}: planned={} copied={} entries={}",
        decision.ok,
        attempt.is_ok(),
        count()
    );
    if dest.exists() {
        // Re-establish the exact boundary independently for the legacy operation.
        if let Ok(id) = fsutil::local_directory_id(&dest) {
            let created = root.join(identity_filename(id));
            if created.exists() {
                std::fs::rename(created, tmp.join("extra-receipt")).unwrap();
            }
        }
    }
    assert_eq!(count(), LEGACY_LIMIT);
    let switched = cutover(a, b);
    let observed = state_of(&from, &to);
    eprintln!(
        "legacy switch={} reason={:?} observed={observed:?} entries={}",
        switched.ok,
        switched.error,
        count()
    );
    assert!(!decision.ok && attempt.is_err() && !dest.exists());
    assert_eq!(std::fs::read(third.join("safe")).unwrap(), b"retain");
    assert!(switched.ok && observed == MigrationState::CutOver);
    assert_eq!(count(), LEGACY_LIMIT);
    assert!(rollback(a, b).ok);
    assert!(rollback(c, d).ok);
    assert_eq!(std::fs::read(from.join("file")).unwrap(), b"existing");
    assert_eq!(std::fs::read(second.join("marker")).unwrap(), b"second");
    assert_eq!(count(), LEGACY_LIMIT);
    // A late arrival can consume the last available slot after planning.
    std::fs::rename(root.join("0"), tmp.join("reserved")).unwrap();
    assert!(plan(e, f).ok);
    std::fs::create_dir(&dest).unwrap();
    let late = Receipt::new(&third, &dest).unwrap();
    std::fs::rename(tmp.join("reserved"), root.join("0")).unwrap();
    assert!(late.save(&dest).is_err());
    assert_eq!(count(), LEGACY_LIMIT);
    assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 0);
}

#[cfg(all(test, windows))]
fn legacy_copy_record(target: &Path) -> PathBuf {
    let root = receipt_root(target).unwrap();
    let primary = root.join(identity_filename(
        fsutil::local_directory_id(target).unwrap(),
    ));
    let mut saved = Receipt::read(&primary).unwrap();
    saved.source = comparison_key(&saved.source);
    saved.target = comparison_key(&saved.target);
    let file = root.join(receipt_filename(&saved.target));
    assert!(!file.exists() && !saved.restored);
    std::fs::write(&file, serde_json::to_vec(&saved).unwrap()).unwrap();
    assert!(Receipt::read(&file).unwrap() == saved);
    std::fs::remove_file(primary).unwrap();
    file
}

#[cfg(all(test, windows))]
fn fill_history(root: &Path) {
    for index in std::fs::read_dir(root).unwrap().count()..LEGACY_LIMIT {
        std::fs::write(root.join(format!("retained-{index}")), []).unwrap();
    }
    assert_eq!(std::fs::read_dir(root).unwrap().count(), LEGACY_LIMIT);
}

#[cfg(all(test, windows))]
#[test]
fn active_moves_use_one_authority_across_legacy_mixed_and_full_history() {
    use super::{backup_path, copy_phase, cutover, rollback, state_of};
    let mut failures = Vec::new();
    for mode in ["legacy", "full", "modern", "ambiguous", "damaged", "alias"] {
        let tmp = crate::test_support::TempDir::new("move-upgrade");
        let _root = TestReceipts::under(tmp.path());
        let a = tmp.subdir("Earlier app");
        let historical = tmp.join("First copy");
        let live = tmp.join("Current copy");
        let b = tmp.subdir("Second app");
        let nested = historical.join("Child");
        let (src, dst, other, child) = (
            a.to_str().unwrap(),
            live.to_str().unwrap(),
            b.to_str().unwrap(),
            nested.to_str().unwrap(),
        );
        std::fs::write(a.join("a"), b"earlier").unwrap();
        std::fs::write(b.join("b"), b"second").unwrap();
        copy_phase(src, historical.to_str().unwrap()).unwrap();
        copy_phase(other, child).unwrap();
        assert!(cutover(other, child).ok);
        copy_phase(src, dst).unwrap();
        let root = receipt_root(&live).unwrap();
        if mode == "full" {
            legacy_copy_record(&live);
            fill_history(&root);
            assert_eq!(state_of(&a, &live), MigrationState::Copied);
        }
        assert!(cutover(src, dst).ok);
        if !matches!(mode, "modern" | "full") {
            legacy_copy_record(&historical);
            legacy_copy_record(&nested);
            let file = legacy_copy_record(&live);
            let mut entry = Receipt::read(&file).unwrap();
            if matches!(mode, "ambiguous" | "alias") {
                entry.target = entry.target.replace('\\', "/");
                if mode == "ambiguous" {
                    entry.source_id.1 ^= 1;
                }
                std::fs::write(
                    root.join(receipt_filename(&entry.target)),
                    serde_json::to_vec(&entry).unwrap(),
                )
                .unwrap();
            }
            if mode == "damaged" {
                std::fs::write(root.join(identity_filename(entry.target_id)), b"damaged").unwrap();
            }
        }
        let state = state_of(&b, &nested);
        let outcome = rollback(other, child);
        let blocked = matches!(mode, "ambiguous" | "damaged");
        eprintln!("history={mode} state={state:?} rollback={}", outcome.ok);
        if blocked {
            assert!(!outcome.ok);
            assert_eq!(std::fs::read(backup_path(&b).join("b")).unwrap(), b"second");
        } else if state != MigrationState::CutOver || !outcome.ok {
            failures.push(mode);
        } else {
            assert!(!backup_path(&b).exists());
            assert_eq!(std::fs::read(b.join("b")).unwrap(), b"second");
            assert!(rollback(src, dst).ok);
        }
        assert_eq!(std::fs::read(nested.join("b")).unwrap(), b"second");
        assert_eq!(std::fs::read(historical.join("a")).unwrap(), b"earlier");
        assert_eq!(std::fs::read(live.join("a")).unwrap(), b"earlier");
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[cfg(all(test, windows))]
#[test]
fn recovered_legacy_transitions_do_not_override_current_ownership() {
    use super::{backup_path, copy_phase, cutover, plan, recover, rollback, state_of};
    let tmp = crate::test_support::TempDir::new("move-transition");
    let _root = TestReceipts::under(tmp.path());
    let s = tmp.subdir("source");
    let a = tmp.join("first");
    let b = tmp.join("second");
    let (src, one, two) = (
        s.to_str().unwrap(),
        a.to_str().unwrap(),
        b.to_str().unwrap(),
    );
    std::fs::write(s.join("keep"), b"original").unwrap();
    copy_phase(src, one).unwrap();
    let old = Receipt::load(&s, &a).unwrap();
    Receipt::prepare_transition(&s, &a, old.source_id, old.target_id, Transition::Cutover).unwrap();
    let file = legacy_copy_record(&a);
    let bytes = std::fs::read(&file).unwrap();
    std::fs::rename(&s, backup_path(&s)).unwrap();
    assert_eq!(state_of(&s, &a), MigrationState::RecoveryPending);
    assert!(recover(src, one).ok);
    assert_eq!(fsutil::local_directory_id(&s).unwrap(), old.source_id);
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
    let decision = plan(src, two);
    eprintln!("after recovery: {:?}", decision.rejections);
    assert!(decision.ok);
    copy_phase(src, two).unwrap();
    assert!(cutover(src, two).ok && rollback(src, two).ok);
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
    assert_eq!(std::fs::read(s.join("keep")).unwrap(), b"original");
}

#[cfg(all(test, windows))]
#[test]
fn legacy_aliases_do_not_split_the_owner_when_reusing_the_last_slot() {
    use super::{copy_phase, cutover, rollback, state_of};
    let tmp = crate::test_support::TempDir::new("move-legacy-full");
    let _root = TestReceipts::under(tmp.path());
    let s = tmp.subdir("First source");
    let t = tmp.join("Old destination");
    let b = tmp.subdir("New source");
    let root = receipt_root(&t).unwrap();
    let (src, dst, other) = (
        s.to_str().unwrap(),
        t.to_str().unwrap(),
        b.to_str().unwrap(),
    );
    std::fs::write(b.join("keep"), b"reused").unwrap();
    copy_phase(src, dst).unwrap();
    let old = legacy_copy_record(&t);
    let mut alias = Receipt::read(&old).unwrap();
    let short = fsutil::short_path_form(&t).filter(|name| comparison_key(name) != alias.target);
    eprintln!("distinct legacy short name={}", short.is_some());
    if let Some(name) = short {
        let mut alternate = alias.clone();
        alternate.target = comparison_key(&name);
        assert_eq!(alternate.location_key(), alias.location_key());
        std::fs::write(
            root.join(receipt_filename(&alternate.target)),
            serde_json::to_vec(&alternate).unwrap(),
        )
        .unwrap();
    }
    alias.target = alias.target.replace('\\', "/");
    let alternative = root.join(receipt_filename(&alias.target));
    std::fs::write(&alternative, serde_json::to_vec(&alias).unwrap()).unwrap();
    fill_history(&root);
    assert!(cutover(src, dst).ok);
    assert!(rollback(src, dst).ok);
    let copied = copy_phase(other, dst);
    eprintln!(
        "reuse result={:?} payload={} state={:?}",
        copied.as_ref().err(),
        t.join("keep").exists(),
        state_of(&b, &t)
    );
    assert!(copied.is_ok());
    assert!(Receipt::load(&s, &t).is_none());
    assert!(Receipt::load(&b, &t).unwrap().complete);
    assert_eq!(state_of(&b, &t), MigrationState::Copied);
    assert!(cutover(other, dst).ok && rollback(other, dst).ok);
    assert_eq!(std::fs::read_dir(root).unwrap().count(), LEGACY_LIMIT);
    assert_eq!(std::fs::read(t.join("keep")).unwrap(), b"reused");
    assert_eq!(std::fs::read(b.join("keep")).unwrap(), b"reused");
    assert_eq!(std::fs::read_dir(s).unwrap().count(), 0);
}

#[cfg(all(test, windows))]
#[test]
fn interrupted_atomic_writes_leave_the_last_good_move_recoverable() {
    use super::{copy_phase, cutover, rollback, state_of};
    let tmp = crate::test_support::TempDir::new("move-staging");
    let _root = TestReceipts::under(tmp.path());
    let source = tmp.subdir("Original");
    let target = tmp.join("Active");
    let (a, b) = (source.to_str().unwrap(), target.to_str().unwrap());
    std::fs::write(source.join("marker"), b"preserved").unwrap();
    copy_phase(a, b).unwrap();
    assert!(cutover(a, b).ok);
    let root = receipt_root(&target).unwrap();
    let id = fsutil::local_directory_id(&target).unwrap();
    let file = root.join(identity_filename(id));
    let original = std::fs::read(&file).unwrap();
    let entry = Receipt::read(&file).unwrap();
    let foreign = root.join(".remova-tmp-0-0");
    std::fs::write(&foreign, b"unrelated").unwrap();
    fill_history(&root);
    let staged = fsutil::interrupt_publication(|| {
        let _ = Receipt::prepare_transition(
            &source,
            &target,
            entry.source_id,
            id,
            Transition::Rollback,
        );
    });
    let left: Receipt = serde_json::from_slice(&std::fs::read(&staged).unwrap()).unwrap();
    assert!(left.transition == Some(Transition::Rollback) && left.same_owner(&entry));
    assert_eq!(std::fs::read(&file).unwrap(), original);
    let state = state_of(&source, &target);
    eprintln!(
        "interruption entries={} state={state:?}",
        std::fs::read_dir(&root).unwrap().count()
    );
    assert_eq!(state, MigrationState::CutOver);
    assert!(rollback(a, b).ok);
    assert_eq!(
        fsutil::local_directory_id(&source).unwrap(),
        entry.source_id
    );
    assert_eq!(std::fs::read(source.join("marker")).unwrap(), b"preserved");
    assert_eq!(std::fs::read(&foreign).unwrap(), b"unrelated");
    assert!(staged.is_file());
    assert_eq!(std::fs::read_dir(root).unwrap().count(), LEGACY_LIMIT);
}

#[cfg(all(test, windows))]
#[test]
fn a_newer_copy_record_never_releases_a_different_live_owners_files() {
    use super::{backup_path, copy_phase, cutover, pending_path, plan};
    let mut failures = Vec::new();
    for phase in [
        "linked",
        "transition",
        "pending",
        "finished",
        "other-linked",
    ] {
        let tmp = crate::test_support::TempDir::new("move-mixed");
        let _root = TestReceipts::under(tmp.path());
        let a = tmp.subdir("First");
        let b = tmp.subdir("Second");
        let c = tmp.subdir("External");
        std::fs::write(c.join("private"), b"foreign").unwrap();
        let target = tmp.join("Shared destination");
        let (src, dst, other) = (
            a.to_str().unwrap(),
            target.to_str().unwrap(),
            c.to_str().unwrap(),
        );
        copy_phase(src, dst).unwrap();
        let record = Receipt::load(&a, &target).unwrap();
        let backup = backup_path(&a);
        let pending = pending_path(&a);
        if phase == "transition" {
            Receipt::prepare_transition(
                &a,
                &target,
                record.source_id,
                record.target_id,
                Transition::Cutover,
            )
            .unwrap();
            std::fs::rename(&a, &backup).unwrap();
        } else {
            assert!(cutover(src, dst).ok);
            if phase == "pending" {
                Receipt::prepare_cleanup(&a, &target, record.source_id, record.target_id).unwrap();
                std::fs::rename(&backup, &pending).unwrap();
            } else if phase == "finished" {
                super::finish(src, dst, true).unwrap();
            }
        }
        let legacy = legacy_copy_record(&target);
        let before = std::fs::read(&legacy).unwrap();
        // A subsequent installation recorded an empty second source by
        // directory identity while the original path receipt remained.
        let mut copy = Receipt::new(&b, &target).unwrap();
        copy.complete = true;
        let identity = receipt_root(&target)
            .unwrap()
            .join(identity_filename(copy.target_id));
        let bytes = serde_json::to_vec(&copy).unwrap();
        std::fs::write(&identity, &bytes).unwrap();
        if phase == "other-linked" {
            std::fs::rename(&b, backup_path(&b)).unwrap();
            super::make_junction(&b, &target).unwrap();
        }
        let mut candidates = vec![pending.clone(), backup.clone(), target.join("Nested")];
        for held in [&backup, &pending] {
            if held.is_dir() {
                candidates.push(held.join("Nested"));
            }
        }
        for candidate in candidates {
            let was = candidate.exists();
            let name = candidate.to_str().unwrap();
            let allowed = plan(other, name).ok;
            let wrote = copy_phase(other, name).is_ok();
            let arrived = candidate.join("private").exists();
            eprintln!(
                "mixed phase={phase} item={:?} plan={allowed} dispatched={wrote} payload={arrived}",
                candidate.strip_prefix(tmp.path()).unwrap()
            );
            if allowed || wrote || arrived || candidate.exists() != was {
                failures.push((phase, candidate));
            }
        }
        assert_eq!(std::fs::read(&identity).unwrap(), bytes);
        assert_eq!(std::fs::read(&legacy).unwrap(), before);
        assert_eq!(
            fsutil::local_directory_id(&target).unwrap(),
            record.target_id
        );
        if phase != "finished" {
            assert_eq!(
                fsutil::local_directory_id(if phase == "pending" {
                    &pending
                } else {
                    &backup
                })
                .unwrap(),
                record.source_id
            );
        }
        assert_eq!(std::fs::read(c.join("private")).unwrap(), b"foreign");
        let free = tmp.join("Independent");
        copy_phase(other, free.to_str().unwrap()).unwrap();
        assert_eq!(std::fs::read(free.join("private")).unwrap(), b"foreign");
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[cfg(all(test, windows))]
#[test]
fn no_move_can_use_its_record_store_as_input_output_or_recovery_space() {
    use super::{copy_phase, plan};
    let mut wrong = Vec::new();
    for mode in ["source", "target", "missing", "child", "ancestor", "normal"] {
        let tmp = crate::test_support::TempDir::new("move-own-files");
        let base = tmp.subdir("State container");
        let _root = TestReceipts::under(&base);
        let root = base.join("receipts");
        if mode != "missing" {
            std::fs::create_dir(&root).unwrap();
        }
        let original = tmp.subdir("App");
        std::fs::write(original.join("item"), b"unchanged").unwrap();
        let src = match mode {
            "source" => root.clone(),
            "ancestor" => base.clone(),
            _ => original.clone(),
        };
        let dst = match mode {
            "target" | "missing" => root.clone(),
            "child" => root.join("new"),
            _ => tmp.join("Other"),
        };
        let (s, t) = (src.to_str().unwrap(), dst.to_str().unwrap());
        let decision = plan(s, t);
        let run = copy_phase(s, t);
        let count = if root.is_dir() {
            std::fs::read_dir(&root).unwrap().count()
        } else {
            0
        };
        eprintln!(
            "storage {mode}: plan={} result={:?} entries={count}",
            decision.ok,
            run.as_ref().err()
        );
        assert_eq!(std::fs::read(original.join("item")).unwrap(), b"unchanged");
        if mode == "normal" {
            assert!(decision.ok && run.is_ok());
            assert_eq!(std::fs::read(dst.join("item")).unwrap(), b"unchanged");
            assert_eq!(count, 1);
        } else if decision.ok
            || !decision
                .rejections
                .iter()
                .any(|r| r == "migration_record_store")
            || run.is_ok()
            || count > 0
            || (dst.exists() && mode != "target")
        {
            wrong.push(mode);
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[cfg(all(test, windows))]
#[test]
fn one_location_observation_serves_both_legacy_checks_per_admission() {
    use super::{backup_path, copy_phase, cutover};
    let mut counts = Vec::new();
    for stage in ["switch", "cleanup"] {
        let tmp = crate::test_support::TempDir::new("move-observations");
        let _root = TestReceipts::under(tmp.path());
        let a = tmp.subdir("app");
        let b = tmp.join("destination");
        let c = tmp.subdir("other");
        let dst = tmp.join("free");
        let (s, t) = (a.to_str().unwrap(), b.to_str().unwrap());
        copy_phase(s, t).unwrap();
        let owner = Receipt::new(&a, &b).unwrap();
        if stage == "switch" {
            Receipt::prepare_transition(
                &a,
                &b,
                owner.source_id,
                owner.target_id,
                Transition::Cutover,
            )
            .unwrap();
            std::fs::rename(&a, backup_path(&a)).unwrap();
        } else {
            assert!(cutover(s, t).ok);
            Receipt::prepare_cleanup(&a, &b, owner.source_id, owner.target_id).unwrap();
        }
        let old = legacy_copy_record(&b);
        let primary = receipt_root(&b)
            .unwrap()
            .join(identity_filename(owner.target_id));
        for mixed in [false, true] {
            if mixed {
                std::fs::copy(&old, &primary).unwrap();
            }
            SOURCE_OBSERVATIONS.set(0);
            RECEIPT_READS.set(0);
            assert!(Receipt::for_copy(&c, &dst).unwrap().is_none());
            let observed = SOURCE_OBSERVATIONS.get();
            eprintln!(
                "{stage} mixed={mixed} records={} observations={observed}",
                RECEIPT_READS.get()
            );
            counts.push(observed);
            let before = observed;
            assert!(Receipt::for_copy(&c, &backup_path(&a).join("child")).is_err());
            assert!(SOURCE_OBSERVATIONS.get() > before);
            assert!(!dst.exists());
        }
    }
    assert_eq!(counts, [1, 2, 1, 2]);
}

#[cfg(all(test, windows))]
#[test]
fn an_old_copy_containing_the_index_is_not_offered_for_switching() {
    use super::{cutover, state_of, status};
    let tmp = crate::test_support::TempDir::new("index-in-source");
    let src = tmp.subdir("Earlier data");
    let dst = tmp.subdir("Old copy");
    let _root = TestReceipts::under(&src);
    let mut saved = Receipt::new(&src, &dst).unwrap();
    let root = receipt_root(&dst).unwrap();
    let name = identity_filename(saved.target_id);
    let copied = dst.join("receipts");
    std::fs::create_dir(&copied).unwrap();
    std::fs::write(copied.join(&name), serde_json::to_vec(&saved).unwrap()).unwrap();
    saved.complete = true;
    saved.save(&dst).unwrap();
    let before = std::fs::read(root.join(&name)).unwrap();
    let prior = std::fs::read(copied.join(&name)).unwrap();
    assert_ne!(before, prior);
    let listed = pending_at(&root).unwrap();
    let view = serde_json::to_value(status(&src, &dst)).unwrap();
    let switched = cutover(src.to_str().unwrap(), dst.to_str().unwrap());
    eprintln!(
        "list={:?} status={view} switch={:?}",
        listed.entries.first().map(|e| &e.state),
        switched.error
    );
    assert!(!switched.ok);
    assert_eq!(std::fs::read(root.join(&name)).unwrap(), before);
    assert_eq!(std::fs::read(copied.join(&name)).unwrap(), prior);
    assert_eq!(fsutil::local_directory_id(&src).unwrap(), saved.source_id);
    assert_eq!(view["reason"], "migration_record_store");
    assert_eq!(listed.entries.len(), 1);
    assert_eq!(listed.entries[0].state, MigrationState::Inconsistent);
    assert_eq!(state_of(&src, &dst), MigrationState::Inconsistent);
    assert!(switched.error.unwrap().contains("migration_record_store"));
}

#[cfg(all(test, windows))]
#[test]
fn pending_recoveries_share_one_listing_but_execution_still_rechecks() {
    let tmp = crate::test_support::TempDir::new("list-recoveries");
    let _root = TestReceipts::under(tmp.path());
    let root = tmp.subdir("receipts");
    for i in 0..8 {
        let source = tmp.subdir(&format!("source-{i}"));
        let target = tmp.subdir(&format!("target-{i}"));
        let current = Receipt::new(&source, &target).unwrap();
        Receipt::prepare_transition(
            &source,
            &target,
            current.source_id,
            current.target_id,
            Transition::Rollback,
        )
        .unwrap();
        std::fs::rename(&source, super::backup_path(&source)).unwrap();
    }
    RECEIPT_READS.set(0);
    let listed = pending_at(&root).unwrap();
    let reads = RECEIPT_READS.get();
    eprintln!("interrupted={} receipt_reads={reads}", listed.entries.len());
    assert_eq!(listed.entries.len(), 8);
    assert!(!listed.incomplete);
    assert!(listed
        .entries
        .iter()
        .all(|entry| entry.state == MigrationState::RecoveryPending));
    let entry = &listed.entries[0];
    let dest = Path::new(&entry.target);
    let path = root.join(identity_filename(fsutil::local_directory_id(dest).unwrap()));
    let bytes = std::fs::read(&path).unwrap();
    std::fs::write(&path, b"invalid").unwrap();
    assert!(!super::recover(&entry.source, &entry.target).ok);
    assert!(super::backup_path(Path::new(&entry.source)).exists());
    std::fs::write(&path, bytes).unwrap();
    assert!(super::recover(&entry.source, &entry.target).ok);
    assert_eq!(reads, 8);
}

#[cfg(all(test, windows))]
#[test]
fn a_bad_unrelated_record_does_not_strand_an_authenticated_move() {
    let tmp = crate::test_support::TempDir::new("partial-move-index");
    let _root = TestReceipts::under(tmp.path());
    let source = tmp.subdir("source");
    let target = tmp.join("target");
    let (src, dst) = (source.to_str().unwrap(), target.to_str().unwrap());
    std::fs::write(source.join("file"), b"keep").unwrap();
    super::copy_phase(src, dst).unwrap();
    assert!(super::cutover(src, dst).ok);
    let root = receipt_root(&target).unwrap();
    let corrupt = root.join(identity_filename((1, 2)));
    std::fs::write(&corrupt, b"unknown").unwrap();
    let standalone = tmp.subdir("independent");
    let plan = super::plan(
        standalone.to_str().unwrap(),
        tmp.join("another").to_str().unwrap(),
    );
    let state = super::state_of(&source, &target);
    let back = super::rollback(src, dst);
    eprintln!(
        "unreadable record: plan={:?} healthy state={state:?} rollback={}",
        plan.rejections, back.ok
    );
    assert!(!plan.ok && !tmp.join("another").exists());
    assert!(pending_at(&root).unwrap().incomplete);
    assert_eq!(std::fs::read(corrupt).unwrap(), b"unknown");
    assert_eq!(state, MigrationState::CutOver);
    assert!(back.ok);
    assert_eq!(std::fs::read(source.join("file")).unwrap(), b"keep");
}

#[cfg(all(test, windows))]
#[test]
fn occupying_the_old_name_does_not_unprotect_an_existing_recovery_copy() {
    let tmp = crate::test_support::TempDir::new("move-replaced-name");
    let _root = TestReceipts::under(tmp.path());
    let original = tmp.subdir("original");
    let target = tmp.join("target");
    let backup = super::backup_path(&original);
    let (src, dst) = (original.to_str().unwrap(), target.to_str().unwrap());
    super::copy_phase(src, dst).unwrap();
    assert!(super::cutover(src, dst).ok);
    let detached = tmp.join("detached");
    std::fs::rename(&original, &detached).unwrap();
    std::fs::create_dir(&original).unwrap();
    let other = tmp.subdir("other");
    std::fs::write(other.join("marker"), b"other").unwrap();
    let blocked = super::copy_phase(other.to_str().unwrap(), backup.to_str().unwrap()).is_err();
    std::fs::rename(&original, tmp.join("replacement")).unwrap();
    std::fs::rename(&detached, &original).unwrap();
    assert!(blocked && !backup.join("marker").exists());
    assert!(super::rollback(src, dst).ok);
}

#[cfg(all(test, windows))]
#[test]
fn a_recovery_started_during_capacity_check_reserves_its_future_sibling() {
    let tmp = crate::test_support::TempDir::new("move-late-recovery");
    let _root = TestReceipts::under(tmp.path());
    let source = tmp.subdir("original");
    let other = tmp.subdir("other");
    let target = tmp.subdir("target");
    let saved = Receipt::new(&source, &target).unwrap();
    let pending = super::pending_path(&source);
    std::fs::write(other.join("marker"), b"other").unwrap();
    let result = super::copy_phase_before_pin(
        other.to_str().unwrap(),
        pending.to_str().unwrap(),
        || {},
        |_| {
            Receipt::prepare_transition(
                &source,
                &target,
                saved.source_id,
                saved.target_id,
                Transition::Cutover,
            )
            .unwrap();
            // Publishing the transition reserves the sibling before
            // the actual rename, even while the parent is still held.
            Some(8192)
        },
    );
    assert!(result.is_err() && !pending.exists());
    std::fs::rename(&source, super::backup_path(&source)).unwrap();
    assert_eq!(
        super::state_of(&source, &target),
        MigrationState::RecoveryPending
    );
    assert!(super::recover(source.to_str().unwrap(), target.to_str().unwrap()).ok);
}

#[cfg(all(test, windows))]
#[test]
fn active_moves_reserve_their_link_names_and_whole_recovery_trees() {
    use super::{backup_path, copy_phase, cutover, finish, pending_path, plan, rollback, state_of};
    let mut failures = Vec::new();
    for mode in [
        "recreated",
        "absent",
        "finished",
        "backup",
        "descendant",
        "cleanup",
        "source",
        "inside-target",
        "back-to-back",
        "free",
    ] {
        let tmp = crate::test_support::TempDir::new("moves-reserve");
        let old = tmp.subdir("Original application");
        let src = tmp.subdir("another");
        let target = tmp.join("Application destination");
        let backup = backup_path(&old);
        let pending = pending_path(&old);
        let principal = old.to_str().unwrap();
        let dst = target.to_str().unwrap();
        std::fs::write(src.join("marker"), b"other data").unwrap();
        if matches!(mode, "descendant" | "cleanup" | "source" | "inside-target") {
            std::fs::write(old.join("original"), b"first").unwrap();
        }
        let _root = TestReceipts::under(tmp.path());
        copy_phase(principal, dst).unwrap();
        let identity = fsutil::local_directory_id(&target).unwrap();
        let path = tmp.join("receipts").join(identity_filename(identity));
        if mode != "free" {
            assert!(cutover(principal, dst).ok);
        }
        if mode == "finished" {
            finish(principal, dst, true).unwrap();
        }
        if mode == "back-to-back" {
            assert!(rollback(principal, dst).ok);
        }
        let bytes = std::fs::read(&path).unwrap();
        let displaced = tmp.join("relocated");
        let destination = match mode {
            "recreated" | "absent" | "finished" | "free" => {
                std::fs::rename(&target, &displaced).unwrap();
                if mode != "absent" {
                    std::fs::create_dir(&target).unwrap();
                }
                target.clone()
            }
            "backup" => backup.clone(),
            "descendant" => backup.join("child"),
            "inside-target" => target.join("child"),
            "cleanup" => pending.clone(),
            "source" => tmp.join("unused"),
            "back-to-back" => tmp.join("unrelated.bak"),
            _ => unreachable!(),
        };
        let from = if mode == "source" {
            backup.as_path()
        } else {
            src.as_path()
        };
        let (a, b) = (from.to_str().unwrap(), destination.to_str().unwrap());
        let before = destination.exists();
        let decision = plan(a, b);
        let copied = copy_phase(a, b).is_ok();
        let switched = mode == "source" && copied && cutover(a, b).ok;
        let seen = old.join("marker").exists() || old.join("child/marker").exists();
        let kept = std::fs::read(&path).unwrap() == bytes;
        let untouched = before == destination.exists() && !destination.join("marker").exists();
        eprintln!("{mode} plan={} copy={copied} switch={switched} old_sees_payload={seen} retained={kept} previous={:?}",decision.ok,state_of(&old,&target));
        if matches!(mode, "back-to-back" | "free") {
            assert!(decision.ok && copied && !seen && kept);
            assert_eq!(
                std::fs::read(destination.join("marker")).unwrap(),
                b"other data"
            );
            continue;
        }
        if matches!(mode, "recreated" | "absent" | "finished") && !copied {
            assert_eq!(state_of(&old, &target), MigrationState::Inconsistent);
            assert!(!rollback(principal, dst).ok);
            assert!(finish(principal, dst, true).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
            if before {
                std::fs::rename(&target, tmp.join("other-new")).unwrap();
            }
            std::fs::rename(&displaced, &target).unwrap();
        }
        let works = if mode == "finished" {
            state_of(&old, &target) == MigrationState::Finished
        } else {
            rollback(principal, dst).ok
        };
        eprintln!("{mode} original action available={works}");
        if decision.ok || copied || switched || seen || !kept || !untouched || !works {
            failures.push(mode);
        } else if matches!(mode, "descendant" | "cleanup" | "source" | "inside-target") {
            assert_eq!(std::fs::read(old.join("original")).unwrap(), b"first");
        }
        assert_eq!(std::fs::read(src.join("marker")).unwrap(), b"other data");
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[cfg(all(test, windows))]
#[test]
fn empty_targets_remain_bound_to_their_live_migration_and_recovery_records() {
    use super::{
        backup_path, copy_phase, cutover, finish, pending_path, plan, recover, rollback, state_of,
    };
    let mut results = Vec::new();
    for phase in [
        "cutover",
        "finished",
        "interrupted",
        "pending",
        "copied",
        "incomplete",
        "restored",
    ] {
        let tmp = crate::test_support::TempDir::new("migration-owner");
        let old = tmp.subdir("original source");
        let new = tmp.subdir("unrelated source");
        let target = tmp.subdir("Original destination");
        std::fs::write(new.join("marker"), b"new").unwrap();
        let (src, other, dst) = (
            old.to_str().unwrap(),
            new.to_str().unwrap(),
            target.to_str().unwrap(),
        );
        let original = Receipt::new(&old, &target).unwrap();
        let id = original.target_id;
        let root = receipt_root(&target).unwrap();
        let path = root.join(identity_filename(id));
        if phase == "incomplete" {
            original.save(&target).unwrap();
        } else {
            copy_phase(src, dst).unwrap();
        }
        if phase == "interrupted" {
            Receipt::prepare_transition(&old, &target, original.source_id, id, Transition::Cutover)
                .unwrap();
            std::fs::rename(&old, backup_path(&old)).unwrap();
            assert_eq!(state_of(&old, &target), MigrationState::RecoveryPending);
        } else if phase != "copied" && phase != "incomplete" {
            assert!(cutover(src, dst).ok);
            if phase == "finished" {
                finish(src, dst, true).unwrap();
            }
            if phase == "pending" {
                Receipt::prepare_cleanup(&old, &target, original.source_id, id).unwrap();
                std::fs::rename(backup_path(&old), pending_path(&old)).unwrap();
                assert_eq!(state_of(&old, &target), MigrationState::CleanupPending);
            }
            if phase == "restored" {
                assert!(rollback(src, dst).ok);
            }
        }
        let bytes = std::fs::read(&path).unwrap();
        let before = state_of(&old, &target);
        let alias = fsutil::short_path_form(&target).unwrap_or_else(|| dst.to_string());
        let allowed = plan(other, dst).ok;
        let alt = plan(other, &alias).ok;
        let changed = copy_phase(other, &alias).is_ok();
        let seen = old.join("marker").exists();
        let same = std::fs::read(&path).unwrap() == bytes;
        let after = state_of(&old, &target);
        let empty = std::fs::read_dir(&target).unwrap().next().is_none();
        let previous_works = match phase {
            "cutover" => rollback(src, dst).ok,
            "interrupted" => recover(src, dst).ok,
            "pending" => finish(src, dst, true).is_ok(),
            "copied" | "incomplete" => Receipt::load(&old, &target).is_some(),
            _ => true,
        };
        eprintln!("{phase} before={before:?} plan={allowed}/{alt} write={changed} visible_through_old={seen} same_receipt={same} after={after:?} empty={empty} original_action={previous_works}");
        assert_eq!(std::fs::read(new.join("marker")).unwrap(), b"new");
        assert_eq!(fsutil::local_directory_id(&target).unwrap(), id);
        let passed = if phase == "restored" {
            allowed
                && alt
                && changed
                && !seen
                && std::fs::read(target.join("marker")).unwrap() == b"new"
        } else {
            !allowed
                && !alt
                && !changed
                && !seen
                && same
                && before == after
                && empty
                && previous_works
        };
        if !passed {
            results.push(phase);
        }
    }
    assert!(results.is_empty(), "{results:?}");
}

#[cfg(all(test, windows))]
#[test]
fn resumed_copy_rechecks_the_target_owner_after_the_last_slow_probe() {
    let tmp = crate::test_support::TempDir::new("migration-resume-claim");
    let source = tmp.subdir("source");
    let other = tmp.subdir("owner");
    let target = tmp.subdir("target");
    std::fs::write(source.join("payload"), b"original").unwrap();
    let initial = Receipt::new(&source, &target).unwrap();
    initial.save(&target).unwrap();
    let path = receipt_root(&target)
        .unwrap()
        .join(identity_filename(initial.target_id));
    let foreign = serde_json::to_vec(&Receipt::new(&other, &target).unwrap()).unwrap();
    let result = super::copy_phase_before_pin(
        source.to_str().unwrap(),
        target.to_str().unwrap(),
        || {},
        |_| {
            std::fs::write(&path, &foreign).unwrap();
            Some(8192)
        },
    );
    assert!(result.is_err());
    assert_eq!(std::fs::read(&path).unwrap(), foreign);
    assert_eq!(std::fs::read(source.join("payload")).unwrap(), b"original");
    assert!(!target.join("payload").exists());
}

#[cfg(all(test, windows))]
#[test]
fn initial_publication_cannot_replace_a_claim_or_leave_a_temporary_file() {
    let tmp = crate::test_support::TempDir::new("migration-publish-claim");
    let index = tmp.subdir("index");
    let _pins = fsutil::create_dirs_pinned(&index).unwrap();
    let path = index.join("receipt");
    fsutil::write_index_record(&path, b"first", false).unwrap();
    assert!(fsutil::write_index_record(&path, b"second", false).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"first");
    assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1);
}

#[cfg(all(test, windows))]
#[test]
fn empty_target_claims_require_readable_unambiguous_current_ownership() {
    use super::{copy_phase, copy_phase_before_pin, plan};
    let mut wrong = Vec::new();
    for case in [
        "damaged",
        "late",
        "last",
        "legacy",
        "conflict",
        "moved",
        "new_identity",
        "fresh",
    ] {
        let tmp = crate::test_support::TempDir::new("migration-new-claim");
        let old = tmp.subdir("old-app");
        let new = tmp.subdir("new-app");
        let target = tmp.subdir("target");
        let root = tmp.subdir("receipts");
        std::fs::write(new.join("marker"), b"keep").unwrap();
        let previous = Receipt::new(&old, &target).unwrap();
        let path = root.join(identity_filename(previous.target_id));
        let entry = serde_json::to_vec(&previous).unwrap();
        let publish = || std::fs::write(&path, &entry).unwrap();
        let legacy = root.join(receipt_filename(&previous.target));
        match case {
            "damaged" => std::fs::write(&path, b"invalid").unwrap(),
            "legacy" | "conflict" => {
                std::fs::write(&legacy, &entry).unwrap();
                if case == "conflict" {
                    let mut other = Receipt::new(&new, &target).unwrap();
                    other.target = other.target.replace('\\', "/");
                    std::fs::write(
                        root.join(receipt_filename(&other.target)),
                        serde_json::to_vec(&other).unwrap(),
                    )
                    .unwrap();
                }
            }
            "moved" | "new_identity" => {
                publish();
                std::fs::rename(&target, tmp.join("other")).unwrap();
                std::fs::create_dir(&target).unwrap();
            }
            _ => {}
        }
        let dst = if case == "moved" {
            tmp.join("other")
        } else {
            target.clone()
        };
        let (src, dst_text) = (new.to_str().unwrap(), dst.to_str().unwrap());
        let ok = plan(src, dst_text).ok;
        let wrote = match case {
            "late" => copy_phase_before_pin(src, dst_text, publish, |_| Some(8192)).is_ok(),
            "last" => copy_phase_before_pin(
                src,
                dst_text,
                || {},
                |_| {
                    publish();
                    Some(8192)
                },
            )
            .is_ok(),
            _ => copy_phase(src, dst_text).is_ok(),
        };
        let original = match case {
            "damaged" => std::fs::read(&path).unwrap() == b"invalid",
            "legacy" | "conflict" => !path.exists() && std::fs::read(legacy).unwrap() == entry,
            "fresh" => true,
            _ => std::fs::read(&path).unwrap() == entry,
        };
        eprintln!("{case} plan={ok} write={wrote} retained={original}");
        let allow = matches!(case, "new_identity" | "fresh");
        assert_eq!(std::fs::read(new.join("marker")).unwrap(), b"keep");
        if wrote != allow
            || ok != (allow || matches!(case, "late" | "last"))
            || !original
            || dst.join("marker").exists() != allow
        {
            wrong.push(case);
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[cfg(all(test, windows))]
#[test]
fn cancelled_plans_and_copies_stop_old_receipt_reads_before_reusing_any_result() {
    use super::copy_operation::{begin, plan, Operation, CANCELLED};

    let tmp = crate::test_support::TempDir::new("cancel-legacy-receipts");
    let source = tmp.subdir("source");
    let root = tmp.subdir("receipts");
    std::fs::write(source.join("payload"), b"verified").unwrap();
    let mut records = Vec::new();
    const COUNT: usize = 8;
    for n in 0..COUNT {
        let target = tmp.subdir(&format!("target-{n}"));
        let old = Receipt::new(&source, &target).unwrap();
        let path = root.join(receipt_filename(&old.target));
        let bytes = serde_json::to_vec(&old).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        records.push((path, bytes));
    }
    let target = tmp.join("target-0");
    let src = source.to_str().unwrap();
    let dst = target.to_str().unwrap();
    super::TEST_LEDGER.with_borrow_mut(|rows| rows.clear());
    let mut actual = Vec::new();
    for (planning, at) in [(true, 1), (false, 1), (false, COUNT + 1)] {
        let id = begin(src.into(), dst.into()).unwrap();
        RECEIPT_READS.set(0);
        CANCEL_ON_READ.set(Some((at, id)));
        let error = if planning {
            plan(id, src, dst).err()
        } else {
            Operation::claim(id).unwrap().run().err()
        };
        CANCEL_ON_READ.set(None);
        let reads = RECEIPT_READS.get();
        eprintln!("planning={planning} cancel_at={at} reads={reads} result={error:?}");
        actual.push((reads, error));
        assert_eq!(Operation::claim(id).err().as_deref(), Some(CANCELLED));
        assert!(std::fs::read_dir(&target).unwrap().next().is_none());
        assert_eq!(std::fs::read(source.join("payload")).unwrap(), b"verified");
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), COUNT);
        for (path, expected) in &records {
            assert_eq!(&std::fs::read(path).unwrap(), expected);
        }
    }
    RECEIPT_READS.set(0);
    let normal = begin(src.into(), dst.into()).unwrap();
    assert!(plan(normal, src, dst).unwrap().ok);
    assert_eq!(RECEIPT_READS.get(), COUNT);
    let report = Operation::claim(normal).unwrap().run().unwrap();
    assert_eq!(report.files, 1);
    assert!(!super::plan(src, src).ok);
    let outcomes = super::TEST_LEDGER.with_borrow(|rows| {
        rows.iter()
            .filter(|(phase, _)| phase == "plan")
            .map(|(_, outcome)| outcome.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(outcomes, ["cancelled", "ok", "refused"]);
    assert_eq!(std::fs::read(target.join("payload")).unwrap(), b"verified");
    assert_eq!(super::state_of(&source, &target), MigrationState::Copied);
    assert_eq!(
        actual,
        [1, 1, COUNT + 1].map(|reads| (reads, Some(CANCELLED.into())))
    );
}

#[cfg(all(test, windows))]
#[test]
fn existing_copy_receipts_can_be_reviewed_under_the_original_source_name() {
    let tmp = crate::test_support::TempDir::new("pending-source-spelling");
    let source = tmp.subdir("Original application directory");
    let target = tmp.subdir("target");
    let alternate = fsutil::short_path_form(&source)
        .map(PathBuf::from)
        .unwrap_or_else(|| source.clone());
    let mut saved = Receipt::new(&alternate, &target).unwrap();
    let root = tmp.subdir("receipts");
    let receipt = root.join(identity_filename(saved.target_id));
    let expected = if alternate.file_name() == source.file_name() {
        saved.source.clone()
    } else {
        expected_current_path(&source)
    };
    eprintln!(
        "copy receipt has short leaf={}",
        alternate.file_name() != source.file_name()
    );
    for (complete, state) in [
        (false, MigrationState::CopyPending),
        (true, MigrationState::Copied),
    ] {
        saved.complete = complete;
        let bytes = serde_json::to_vec(&saved).unwrap();
        std::fs::write(&receipt, &bytes).unwrap();
        assert_eq!(super::state_of(&source, &target), state);
        let listed = pending_at(&root).unwrap();
        assert_eq!(listed.entries.len(), 1);
        assert_eq!(listed.entries[0].source, expected);
        assert_eq!(listed.entries[0].state, state);
        assert_eq!(std::fs::read(&receipt).unwrap(), bytes);
    }
    if alternate.file_name() != source.file_name() {
        saved.transition = Some(Transition::Cutover);
        std::fs::write(&receipt, serde_json::to_vec(&saved).unwrap()).unwrap();
        assert!(Receipt::load(&source, &target).is_none());
        assert!(Lookup::Live
            .interrupted(&source, &target, saved.source_id, saved.target_id)
            .is_none());
    }
    saved.transition = None;
    std::fs::write(&receipt, serde_json::to_vec(&saved).unwrap()).unwrap();
    std::fs::rename(&source, tmp.join("old source")).unwrap();
    std::fs::create_dir(&source).unwrap();
    assert!(Receipt::load(&source, &target).is_none());
    assert_eq!(super::state_of(&source, &target), MigrationState::Idle);
}

#[cfg(all(test, windows))]
#[test]
fn a_verified_short_parent_does_not_change_the_recovery_location() {
    let tmp = crate::test_support::TempDir::new("pending-parent");
    let dir = tmp.subdir("Original parent directory");
    let source = dir.join("source");
    let target = tmp.subdir("Original target directory");
    std::fs::create_dir(&source).unwrap();
    let parent =
        fsutil::short_path_form(&dir).unwrap_or_else(|| dir.to_string_lossy().into_owned());
    let alternate = Path::new(&parent).join("source");
    let target_alias =
        fsutil::short_path_form(&target).unwrap_or_else(|| target.to_string_lossy().into_owned());
    let alias = Path::new(&target_alias);
    let root = tmp.subdir("receipts");
    let mut old = Receipt::new(&alternate, alias).unwrap();
    old.complete = true;
    let legacy = root.join(receipt_filename(&old.target));
    std::fs::write(&legacy, serde_json::to_vec(&old).unwrap()).unwrap();
    eprintln!(
        "short parent={} target={} listed={:?}",
        parent.contains('~'),
        target_alias.contains('~'),
        super::state_of(&source, &target)
    );
    assert_eq!(super::state_of(&source, &target), MigrationState::Copied);
    assert_eq!(super::state_of(&alternate, alias), MigrationState::Copied);
    let incomplete = Receipt::new(&source, &target).unwrap();
    std::fs::write(
        root.join(receipt_filename(&incomplete.target)),
        serde_json::to_vec(&incomplete).unwrap(),
    )
    .unwrap();
    if old.target != incomplete.target {
        let listed = pending_at(&root).unwrap();
        assert_eq!(listed.entries.len(), 1);
        assert_eq!(listed.entries[0].state, MigrationState::Copied);
        assert!(!listed.incomplete);
    }
    old.save(alias).unwrap();
    let fresh = Receipt::read(&root.join(identity_filename(old.target_id))).unwrap();
    assert_eq!(
        comparison_key(&fresh.source),
        source_key(&source.to_string_lossy())
    );
    assert_eq!(
        comparison_key(&fresh.target),
        target_key(&target, old.target_id)
    );
    assert_eq!(fresh.source, expected_current_path(&source));
    assert_eq!(fresh.target, expected_current_path(&target));
    let second = tmp.subdir("different");
    assert!(Receipt::load(&second, &target).is_none());
    assert!(Receipt::load(&source, alias).unwrap().complete);
    let backup = super::backup_path(&source);
    std::fs::rename(&source, &backup).unwrap();
    assert_eq!(
        fsutil::local_directory_id(&super::backup_path(&alternate)).unwrap(),
        old.source_id
    );
    Receipt::prepare_transition(
        &alternate,
        alias,
        old.source_id,
        old.target_id,
        Transition::Rollback,
    )
    .unwrap();
    assert!(Lookup::Live
        .interrupted(&source, &target, old.source_id, old.target_id)
        .is_some());
    assert!(Lookup::Live
        .interrupted(&second, &target, old.source_id, old.target_id)
        .is_none());
    Receipt::prepare_cleanup(&alternate, alias, old.source_id, old.target_id).unwrap();
    assert!(Lookup::Live.matches_cleanup(
        &source,
        [&target, &target],
        old.source_id,
        old.target_id
    ));
    assert!(!Lookup::Live.matches_cleanup(
        &second,
        [&target, &target],
        old.source_id,
        old.target_id
    ));
}

#[cfg(all(test, windows))]
#[test]
fn covered_legacy_receipts_do_not_extend_a_full_listing() {
    let tmp = crate::test_support::TempDir::new("mixed-moves");
    let root = tmp.subdir("receipts");
    let mut pair = Vec::new();
    for n in 0..32 {
        let source = tmp.subdir(&format!("src-{n}"));
        let target = tmp.subdir(&format!("dst-{n}"));
        let mut receipt = Receipt::new(&source, &target).unwrap();
        if n == 0 {
            let legacy = root.join(receipt_filename(&receipt.target));
            std::fs::write(&legacy, serde_json::to_vec(&receipt).unwrap()).unwrap();
            pair.push(legacy);
            pair.push(root.join(identity_filename(receipt.target_id)));
        }
        receipt.complete = true;
        receipt.save(&target).unwrap();
    }
    let mut counts = Vec::new();
    for _ in 0..2 {
        let mut entries = std::fs::read_dir(&root)
            .unwrap()
            .collect::<io::Result<Vec<_>>>()
            .unwrap();
        entries.sort_by_key(|entry| pair.iter().position(|p| p == &entry.path()).unwrap_or(2));
        RECEIPT_READS.set(0);
        let list = pending_entries(
            &root,
            super::migration_location_rejections,
            entries.into_iter().map(Ok),
        );
        assert!(list.incomplete);
        assert_eq!(list.entries.len(), 24);
        assert!(list
            .entries
            .iter()
            .all(|r| r.state == MigrationState::Copied));
        assert_eq!(
            list.entries
                .iter()
                .filter(|r| r.target.ends_with("dst-0"))
                .count(),
            1
        );
        counts.push(RECEIPT_READS.get());
        pair.reverse();
    }
    eprintln!("mixed reads (legacy first, identity first)={counts:?}");
    assert_eq!(counts, [25, 25]);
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
    let expected = expected_current_path(Path::new(&targets[0].0.target));
    let row = refreshed
        .entries
        .iter()
        .find(|row| row.target == expected)
        .unwrap();
    assert_eq!(
        row.source,
        expected_current_path(Path::new(&targets[0].0.source))
    );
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
    assert_eq!(selected.entries[0].source, expected_current_path(&source));
    assert_eq!(selected.entries[0].target, expected_current_path(&target));
    assert_eq!(selected.entries[0].state, MigrationState::Copied);
    let identity = root.join(identity_filename(first.target_id));
    std::fs::write(&identity, b"bad").unwrap();
    let broken = pending_at(&root).unwrap();
    assert!(broken.incomplete && broken.entries.is_empty());
    assert!(Receipt::load(&source, &target).is_none());
    assert_eq!(std::fs::read(identity).unwrap(), b"bad");
}

// A move can claim the source, its two recovery siblings and the
// destination. A directory ID alone cannot protect a junction's future
// destination after a rename, or a child that has not been created yet.
struct Scope {
    source: super::Location,
    target: super::Location,
    backup: super::Location,
    pending: super::Location,
}

// During publication only the marker held by this exact output pin
// disappears on close. Count every other file, even a similarly named one.
fn entries(
    root: &Path,
    guard: Option<&std::ffi::OsStr>,
) -> io::Result<impl Iterator<Item = io::Result<std::fs::DirEntry>>> {
    let guard = guard.map(std::ffi::OsStr::to_owned);
    Ok(std::fs::read_dir(root)?.filter(move |entry| {
        !matches!((guard.as_ref(), entry), (Some(name), Ok(entry)) if *name == entry.file_name())
    }))
}

#[derive(Default)]
struct Selection {
    owner: Option<Receipt>,
    full: bool,
}

impl Selection {
    fn for_copy(self) -> Result<Option<Receipt>, &'static str> {
        if self.full && self.owner.is_none() {
            return Err(FULL);
        }
        Ok(self.owner)
    }
}

// A previous copy can contain a different, already registered move.
// Resolve those intersections only after seeing the complete set of
// independently verified live roots. Directory enumeration order is arbitrary.
#[derive(Default)]
struct DisplacedSources {
    disjoint_roots: std::collections::HashSet<String>,
    intersections: Vec<(String, bool)>,
}

impl DisplacedSources {
    fn resolved(&self) -> bool {
        self.intersections.iter().all(|(origin, below_link)| {
            let mut key = origin.as_str();
            loop {
                if self.disjoint_roots.contains(key) {
                    return true;
                }
                if !below_link {
                    return false;
                }
                let Some((parent, _)) = key.rsplit_once('\\') else {
                    return false;
                };
                key = parent;
            }
        })
    }
}

// Legacy effects remain provisional until every identity filename has
// been examined. Never grant authority merely because an alias came first.
#[derive(Default)]
struct LegacyScope {
    choice: LegacyChoice,
    // Only the authoritative generation can provide positive evidence.
    // A superseded transition may still have an actual link or archive.
    current: Restrictions,
    physical: Restrictions,
}

#[derive(Default)]
struct Restrictions {
    history: DisplacedSources,
    denied: bool,
    needs_owner: bool,
}

// Both interpretations of a legacy phase use a single observation. None
// of these path lookups survive this entry or authorize a subsequent write.
struct Observation<'a> {
    saved: &'a Receipt,
    metadata: io::Result<Option<std::fs::Metadata>>,
    origin: super::Location,
    siblings: std::cell::OnceCell<(super::Location, super::Location)>,
    destination: std::cell::OnceCell<super::Location>,
    link: std::cell::OnceCell<Option<super::Location>>,
}

impl<'a> Observation<'a> {
    fn read(saved: &'a Receipt) -> Self {
        let source = Path::new(&saved.source);
        #[cfg(test)]
        SOURCE_OBSERVATIONS.set(SOURCE_OBSERVATIONS.get() + 1);
        Self {
            saved,
            metadata: super::metadata_or_absent(source),
            origin: super::Location::read(source),
            siblings: Default::default(),
            destination: Default::default(),
            link: Default::default(),
        }
    }
}

impl Restrictions {
    fn observe(&mut self, observed: &Observation<'_>, scope: &Scope, authoritative: bool) {
        match scope.check(observed, authoritative, &mut self.history) {
            Ok(ScopeMatch::Clear) => {}
            Ok(ScopeMatch::NeedsOwner) => self.needs_owner = true,
            Err(_) => self.denied = true,
        }
    }
}

impl LegacyScope {
    fn observe(&mut self, saved: Receipt, scope: Option<&Scope>) {
        if let Some(scope) = scope {
            let observed = Observation::read(&saved);
            let phased = saved.transition.is_some() || saved.cleanup_pending;
            self.physical.observe(&observed, scope, !phased);
            if phased {
                self.current.observe(&observed, scope, true);
            }
        }
        self.choice.add(saved);
    }
}

enum ScopeMatch {
    Clear,
    NeedsOwner,
}

impl Scope {
    fn new(source: &Path, target: &Path) -> Self {
        use super::Location;
        Self {
            source: Location::read(source),
            target: Location::read(target),
            backup: Location::read(&super::backup_path(source)),
            pending: Location::read(&super::pending_path(source)),
        }
    }

    fn outside_store(source: &Path, target: &Path, root: &Path) -> Result<Self, &'static str> {
        let scope = Self::new(source, target);
        if scope.overlaps(&super::Location::read(root))
            || scope.overlaps(&super::Location::read(&reminder_root(root)))
        {
            return Err("migration_record_store");
        }
        Ok(scope)
    }

    fn overlaps(&self, reserved: &super::Location) -> bool {
        [&self.source, &self.target, &self.backup, &self.pending]
            .into_iter()
            .any(|p| p.same(reserved) || p.contains(reserved) || reserved.contains(p))
    }

    fn owns(&self, receipt: &Receipt, displaced: bool) -> bool {
        let source = Path::new(&receipt.source);
        if !self.source.same(&super::Location::read(source))
            || self.target.id != Some(receipt.target_id)
        {
            return false;
        }
        // An ordinary source can resume its own copy, but cannot dismiss
        // a reservation on the strength of a historical copy alone.
        if self.source.id == Some(receipt.source_id) {
            return !displaced;
        }
        Self::active_move(
            receipt,
            &self.backup,
            &self.pending,
            &super::metadata_or_absent(source),
        )
    }

    fn active_move(
        receipt: &Receipt,
        backup: &super::Location,
        pending: &super::Location,
        metadata: &io::Result<Option<std::fs::Metadata>>,
    ) -> bool {
        let source = Path::new(&receipt.source);
        let original_held =
            backup.id == Some(receipt.source_id) || pending.id == Some(receipt.source_id);
        let cleaned = receipt.cleanup_pending && backup.id.is_none() && pending.id.is_none();
        if !receipt.complete || !(original_held || cleaned) {
            return false;
        }
        match metadata {
            Ok(None) => original_held && receipt.transition.is_some(),
            Ok(Some(md)) if super::meta_is_reparse(md) => {
                super::junction_target(source, Path::new(&receipt.target))
                    .is_ok_and(|(_, id)| id == receipt.target_id)
            }
            _ => false,
        }
    }

    fn check(
        &self,
        observed: &Observation<'_>,
        authoritative: bool,
        history: &mut DisplacedSources,
    ) -> Result<ScopeMatch, &'static str> {
        use super::Location;
        let saved = observed.saved;
        let phase = authoritative && (saved.transition.is_some() || saved.cleanup_pending);
        let source = Path::new(&saved.source);
        let metadata = &observed.metadata;
        let linked = matches!(metadata, Ok(Some(md)) if super::meta_is_reparse(md));
        let origin = &observed.origin;
        if !linked && origin.id == Some(saved.source_id) && !phase {
            // No switch has taken place, or the original root is back.
            // Destination ownership is checked separately by directory ID.
            return Ok(ScopeMatch::Clear);
        }
        let (backup, pending) = observed.siblings.get_or_init(|| {
            (
                Location::read(&super::backup_path(source)),
                Location::read(&super::pending_path(source)),
            )
        });
        let in_recovery = backup.id == Some(saved.source_id) || pending.id == Some(saved.source_id);
        if !linked && !in_recovery && !phase && metadata.is_ok() {
            return Ok(ScopeMatch::Clear);
        }
        let destination = observed
            .destination
            .get_or_init(|| Location::read(Path::new(&saved.target)));
        // The originating operation may continue only at its verified
        // destination. A replacement at that address is a different object.
        if self.source.same(origin)
            && self.target.same(destination)
            && self.target.id == Some(saved.target_id)
        {
            return Ok(ScopeMatch::Clear);
        }
        // Switching a tree changes how the old source *and every child*
        // can be inspected. A copy-only record observed there must not
        // inherit the active link or archive. Resolve that relationship
        // using the current transaction, independent of target geometry.
        // An accessible child with its own link, an interrupted transition
        // or a pending cleanup still owns its whole reservation.
        if !phase
            && (self.source.same(origin) || (metadata.is_err() && self.source.contains(origin)))
        {
            return Ok(ScopeMatch::NeedsOwner);
        }
        if [origin, backup, pending]
            .into_iter()
            .any(|p| self.overlaps(p))
        {
            return Err(OCCUPIED);
        }
        if linked {
            if let Some(actual) = observed.link.get_or_init(|| {
                fsutil::inspect_local_directory_link(source)
                    .ok()
                    .flatten()
                    .map(|path| Location::read(&path))
            }) {
                if self.overlaps(actual) {
                    return Err(OCCUPIED);
                }
            }
        }
        if self.overlaps(destination) {
            if phase {
                return Err(OCCUPIED);
            }
            // Only a dormant destination is eligible. The source, actual
            // junction, both siblings and live destination remain reserved.
            history
                .intersections
                .push((origin.resolved.clone(), metadata.is_err()));
        } else if authoritative
            && destination.id == Some(saved.target_id)
            && Self::active_move(saved, backup, pending, metadata)
        {
            history.disjoint_roots.insert(origin.resolved.clone());
        }
        Ok(ScopeMatch::Clear)
    }
}

impl Receipt {
    // Before cutover an older copy may have been started with an 8.3 leaf.
    // Offer the original name only while both spellings still open the
    // recorded, ordinary directory. Never reinterpret a recovery sibling.
    fn copy_source_name(&self) -> Option<String> {
        if self.cleanup_pending || self.transition.is_some() {
            return None;
        }
        let path = Path::new(&self.source);
        let original = verified_long_directory(path, self.source_id)?;
        // Parent-only aliases do not change the recovery names. Keep the
        // spelling of those records in the listing, including manual moves.
        (path.file_name() != Path::new(&original).file_name()).then_some(original)
    }

    fn origin_key(&self) -> String {
        match self.copy_source_name() {
            Some(name) => comparison_key(&name),
            None => source_key(&self.source),
        }
    }

    fn location_key(&self) -> String {
        target_key(Path::new(&self.target), self.target_id)
    }

    fn parse(path: &Path) -> io::Result<Self> {
        let saved: Self = serde_json::from_str(&fsutil::read_local_scan_text(path)?)?;
        #[cfg(test)]
        {
            let reads = RECEIPT_READS.get() + 1;
            RECEIPT_READS.set(reads);
            if let Some((at, id)) = CANCEL_ON_READ.get() {
                if reads == at {
                    super::copy_operation::cancel(id).unwrap();
                }
            }
        }
        Ok(saved)
    }

    fn check_name(&self, path: &Path) -> io::Result<()> {
        if path.file_name().is_some_and(|name| {
            name == std::ffi::OsStr::new(&identity_filename(self.target_id))
                || name == std::ffi::OsStr::new(&receipt_filename(&self.target))
        }) {
            Ok(())
        } else {
            Err(io::Error::other(
                "migration receipt does not match its name",
            ))
        }
    }

    fn read(path: &Path) -> io::Result<Self> {
        let saved = Self::parse(path)?;
        saved.check_name(path)?;
        Ok(saved)
    }

    fn authoritative(target: &Path, target_id: DirectoryId) -> Result<Option<Self>, &'static str> {
        let root = receipt_root(target).map_err(|_| UNVERIFIED)?;
        let key = target_key(target, target_id);
        Self::resolve(&root, target_id, &key, || {
            Self::scan(&root, Some((target_id, &key)), None, None).map(|found| found.owner)
        })
    }

    // Live admission needs both the authoritative destination record and
    // the locations reserved by other operations. Inspect each file once.
    fn for_request(
        source: &Path,
        target: &Path,
        id: Option<DirectoryId>,
    ) -> Result<Selection, &'static str> {
        let root = receipt_root(target).map_err(|_| UNVERIFIED)?;
        let scope = Scope::outside_store(source, target, &root)?;
        let key = id.map(|id| target_key(target, id));
        Self::scan(&root, id.zip(key.as_deref()), Some(&scope), None)
    }

    pub(super) fn check_record_location(source: &Path, target: &Path) -> Result<(), &'static str> {
        let root = receipt_root(target).map_err(|_| UNVERIFIED)?;
        Scope::outside_store(source, target, &root).map(|_| ())
    }

    pub(super) fn check_scope(source: &Path, target: &Path) -> Result<(), &'static str> {
        let id = fsutil::local_directory_id(target).ok();
        Self::for_request(source, target, id).map(|_| ())
    }

    fn scan(
        root: &Path,
        wanted: Option<(DirectoryId, &str)>,
        scope: Option<&Scope>,
        guard: Option<&std::ffi::OsStr>,
    ) -> Result<Selection, &'static str> {
        let _pins = match fsutil::pin_local_scan_path(root) {
            Ok(pins) => pins,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Selection::default()),
            Err(_) => return Err(UNVERIFIED),
        };
        let primary = wanted.map(|(id, _)| identity_filename(id));
        let mut current = None;
        let mut legacy = std::collections::HashMap::<DirectoryId, LegacyScope>::new();
        let mut verified = std::collections::HashSet::new();
        let mut damaged = std::collections::HashSet::new();
        let mut unreadable = false;
        let mut full = false;
        let mut needs_owner = false;
        let mut displaced = DisplacedSources::default();
        for (index, entry) in entries(root, guard).map_err(|_| UNVERIFIED)?.enumerate() {
            super::check_copy_active()?;
            if index >= LEGACY_LIMIT {
                return Err(UNVERIFIED);
            }
            full = index + 1 == LEGACY_LIMIT;
            let entry = entry.map_err(|_| UNVERIFIED)?;
            let name = entry.file_name();
            if !receipt_name(&name) {
                continue;
            }
            let is_primary = primary
                .as_ref()
                .is_some_and(|p| name == std::ffi::OsStr::new(p));
            let Ok(saved) = Self::parse(&entry.path()) else {
                if is_primary {
                    return Err(UNVERIFIED);
                }
                damaged.insert(name);
                unreadable = true;
                continue;
            };
            super::check_copy_active()?;
            let same_id = wanted.is_some_and(|(id, _)| saved.target_id == id);
            if saved.check_name(&entry.path()).is_err() {
                if is_primary || same_id {
                    return Err(UNVERIFIED);
                }
                damaged.insert(name);
                continue;
            }
            let id = saved.target_id;
            if is_primary && !same_id {
                return Err(OCCUPIED);
            }
            if name == std::ffi::OsStr::new(&identity_filename(id)) {
                // The current owner decides authority, independently of
                // which older sources still have live files to protect.
                verified.insert(id);
                if let Some(scope) = scope {
                    needs_owner |= matches!(
                        scope.check(&Observation::read(&saved), true, &mut displaced)?,
                        ScopeMatch::NeedsOwner
                    );
                }
                if is_primary {
                    if !same_id || !wanted.is_some_and(|(_, key)| saved.location_key() == key) {
                        return Err(OCCUPIED);
                    }
                    current = Some(saved);
                }
            } else if scope.is_some() || same_id {
                let group = legacy.entry(id).or_default();
                if same_id && wanted.is_some_and(|(_, key)| saved.location_key() != key) {
                    group.choice.ambiguous = true;
                }
                group.observe(saved, scope);
            }
        }
        let mut fallback = None;
        for (id, group) in legacy {
            super::check_copy_active()?;
            let superseded = verified.contains(&id);
            let broken = damaged.contains(std::ffi::OsStr::new(&identity_filename(id)));
            let candidate = group.choice.finish().filter(|_| !broken && !superseded);
            // Physical reservations can veto a change in every generation.
            // The recorded phase applies only without a verified successor.
            for restriction in
                std::iter::once(group.physical).chain((!superseded).then_some(group.current))
            {
                if restriction.denied {
                    return Err(OCCUPIED);
                }
                needs_owner |= restriction.needs_owner;
                displaced
                    .intersections
                    .extend(restriction.history.intersections);
                if candidate.is_some() {
                    displaced
                        .disjoint_roots
                        .extend(restriction.history.disjoint_roots);
                }
            }
            if !superseded && wanted.is_some_and(|(target_id, _)| id == target_id) {
                fallback = Some(candidate.ok_or(UNVERIFIED)?);
            }
        }
        let selected = match current {
            Some(owner) => Some(owner),
            None if unreadable => return Err(UNVERIFIED),
            None => fallback,
        };
        if let (Some(paths), Some(owner)) = (scope, &selected) {
            // A different origin may only reuse a target with a real,
            // ordinary source. A link or missing origin cannot claim the
            // newer record as its own evidence for recovery.
            if paths.source.id.is_none()
                && !paths
                    .source
                    .same(&super::Location::read(Path::new(&owner.source)))
            {
                return Err(OCCUPIED);
            }
        }
        if !displaced.resolved() {
            return Err(OCCUPIED);
        }
        if (needs_owner || unreadable || !displaced.intersections.is_empty())
            && !scope
                .zip(selected.as_ref())
                .is_some_and(|(paths, owner)| paths.owns(owner, needs_owner))
        {
            return Err(if unreadable { UNVERIFIED } else { OCCUPIED });
        }
        Ok(Selection {
            owner: selected,
            full,
        })
    }

    // Absence is the only outcome that authorizes a new claim. Never
    // turn a conflicting owner, failed read or partial search into absence.
    fn resolve(
        root: &Path,
        id: DirectoryId,
        key: &str,
        legacy: impl FnOnce() -> Result<Option<Self>, &'static str>,
    ) -> Result<Option<Self>, &'static str> {
        match Self::read(&root.join(identity_filename(id))) {
            Ok(saved) if saved.target_id == id && saved.location_key() == key => Ok(Some(saved)),
            Ok(_) => Err(OCCUPIED),
            Err(error) if error.kind() == io::ErrorKind::NotFound => legacy(),
            Err(_) => Err(UNVERIFIED),
        }
    }

    pub(super) fn same_owner(&self, current: &Self) -> bool {
        self.source_id == current.source_id
            && self.target_id == current.target_id
            && self.location_key() == current.location_key()
            && self.origin_key() == source_key(&current.source)
    }

    // A completed copy and a completed rollback both leave two directories.
    // Only a verified return to the original source can free an empty target.
    fn reusable(&self, target: &Path) -> bool {
        if !self.restored || !self.complete || self.transition.is_some() || self.cleanup_pending {
            return false;
        }
        let source = Path::new(&self.source);
        fsutil::local_directory_id(source).ok() == Some(self.source_id)
            && [super::backup_path(source), super::pending_path(source)]
                .iter()
                .all(|p| matches!(super::metadata_or_absent(p), Ok(None)))
            && std::fs::read_dir(target).is_ok_and(|mut entries| entries.next().is_none())
    }

    pub(super) fn new(source: &Path, target: &Path) -> io::Result<Self> {
        Ok(Self {
            source: source.to_string_lossy().into_owned(),
            target: target.to_string_lossy().into_owned(),
            source_id: fsutil::local_directory_id(source)?,
            target_id: fsutil::local_directory_id(target)?,
            complete: false,
            cleanup_pending: false,
            restored: false,
            transition: None,
        })
    }

    // A cancelled search must never be interpreted as permission to start
    // a fresh copy or as a missing receipt when the target is checked again.
    pub(super) fn for_copy(source: &Path, target: &Path) -> Result<Option<Self>, &'static str> {
        super::check_copy_active()?;
        let Ok(current) = Self::new(source, target) else {
            // A missing child may still be the recorded destination of an
            // existing junction or an interrupted transaction.
            return Self::for_request(source, target, None)?.for_copy();
        };
        current.copy_owner(target)
    }

    pub(super) fn copy_owner(&self, target: &Path) -> Result<Option<Self>, &'static str> {
        super::check_copy_active()?;
        let ownership = Self::for_request(Path::new(&self.source), target, Some(self.target_id));
        super::check_copy_active()?;
        let Some(mut saved) = ownership?.for_copy()? else {
            return Ok(None);
        };
        if saved.same_owner(self) && !saved.cleanup_pending {
            saved.source.clone_from(&self.source);
            saved.target.clone_from(&self.target);
            saved.restored = false;
            return Ok(Some(saved));
        }
        if saved.reusable(target) {
            return Ok(None);
        }
        Err(OCCUPIED)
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
            restored: false,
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
            restored: false,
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

    #[cfg(windows)]
    pub(super) fn complete_rollback(mut self, target: &Path) -> io::Result<()> {
        self.restored = std::fs::read_dir(target).is_ok_and(|mut entries| entries.next().is_none());
        self.transition = None;
        self.save_with_display(target, true)
    }

    pub(super) fn save(&self, target: &Path) -> io::Result<()> {
        self.save_with_display(target, false)
    }

    fn save_with_display(&self, target: &Path, rolled_back: bool) -> io::Result<()> {
        let root = receipt_root(target)?;
        let pins = fsutil::create_dirs_pinned(&root)?;
        let path = root.join(identity_filename(self.target_id));
        let mut replace = match Self::read(&path) {
            Ok(old) if old.same_owner(self) || (!self.complete && old.reusable(target)) => true,
            Ok(_) => return Err(io::Error::other(OCCUPIED)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => false,
            Err(_) => return Err(io::Error::other(UNVERIFIED)),
        };
        // Creation must fit the very same bounded enumeration that will
        // authorize the next step. Recheck here, under the transaction lock,
        // since a plan alone reserves no space. Replacements consume no slot.
        if !replace {
            let guard = pins.last().and_then(fsutil::DirPin::guard_name);
            let mut count = 0;
            for entry in entries(&root, guard)?.take(LEGACY_LIMIT) {
                super::check_copy_active().map_err(io::Error::other)?;
                entry?;
                count += 1;
            }
            if count == LEGACY_LIMIT {
                // No new slot: promote the verified owner without copying or
                // overwriting a competing identity. After an interruption the
                // same original bytes are valid under either filename.
                let key = target_key(target, self.target_id);
                let old = Self::scan(&root, Some((self.target_id, &key)), None, guard)
                    .map_err(io::Error::other)?
                    .owner
                    .ok_or_else(|| io::Error::other(FULL))?;
                if !(old.same_owner(self) || (!self.complete && old.reusable(target))) {
                    return Err(io::Error::other(OCCUPIED));
                }
                #[cfg(windows)]
                {
                    let parent = pins.last().ok_or_else(|| io::Error::other(UNVERIFIED))?;
                    let name = receipt_filename(&old.target);
                    let held = fsutil::pin_file_for_rename(parent, &name)?;
                    let verified: Receipt = serde_json::from_str(&held.read_scan_text()?)?;
                    if verified != old {
                        return Err(io::Error::other(UNVERIFIED));
                    }
                    super::finishing::rename_to_sibling(&held, &root.join(name), &path)?;
                    replace = true;
                }
                #[cfg(not(windows))]
                return Err(io::Error::other(FULL));
            }
        }
        // Persist a verified long spelling when possible, so a subsequent
        // reassignment of the short name cannot redirect a pending record.
        let target = verified_long_directory(Path::new(&self.target), self.target_id);
        let source = verified_source_path(Path::new(&self.source));
        let bytes = if target.is_none() && source.is_none() {
            serde_json::to_vec(self)?
        } else {
            let mut normalized = self.clone();
            if let Some(long) = target {
                normalized.target = long;
            }
            if let Some(long) = source {
                normalized.source = long.to_string_lossy().into_owned();
            }
            serde_json::to_vec(&normalized)?
        };
        fsutil::write_index_record(&path, &bytes, replace)?;
        // Existing releases reject unknown receipt fields. Keep the display
        // hint revision-bound and outside the authorization record. Losing it
        // must leave a neutral copy, never a suggested cutover.
        #[cfg(windows)]
        if self.complete && !self.cleanup_pending && self.transition.is_none() {
            let note = CopyReminder::read(&root, self).and_then(|(path, mut reminder)| {
                reminder.source_restored = Some(rolled_back);
                reminder.dismissed = false;
                reminder.save(&path)
            });
            if note.is_err() {
                eprintln!("migration reminder: copy status unavailable");
            }
        }
        Ok(())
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
            Self::Live => Receipt::authoritative(target, id).ok()??,
            Self::Listed(saved) => {
                if saved.target_id != id || saved.location_key() != target_key(target, id) {
                    return None;
                }
                (*saved).clone()
            }
        };
        matches(&saved).then_some(saved)
    }
    pub(super) fn load(&self, source: &Path, target: &Path) -> Option<Receipt> {
        let current = Receipt::new(source, target).ok()?;
        let mut saved = self.find(target, |saved| {
            !saved.cleanup_pending && saved.same_owner(&current)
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
        let source = source_key(&source.to_string_lossy());
        let target_key = target_key(target, target_id);
        self.find(target, |receipt| {
            receipt.complete
                && receipt.transition.is_some()
                && !receipt.cleanup_pending
                && source_key(&receipt.source) == source
                && receipt.location_key() == target_key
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
        let source = source_key(&source.to_string_lossy());
        targets.into_iter().any(|target| {
            let target_key = target_key(target, target_id);
            self.find(target, |receipt| {
                receipt.cleanup_pending
                    && receipt.complete
                    && source_key(&receipt.source) == source
                    && receipt.location_key() == target_key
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
        let source = source_key(&source.to_string_lossy());
        targets.into_iter().any(|target| {
            let target_key = target_key(target, target_id);
            self.find(target, |receipt| {
                receipt.cleanup_pending
                    && receipt.complete
                    && source_key(&receipt.source) == source
                    && receipt.location_key() == target_key
                    && receipt.target_id == target_id
                    && receipt.source_id != misplaced_id
            })
            .is_some()
        })
    }
}
