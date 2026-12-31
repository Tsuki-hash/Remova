//! Junction directory migration — move without delete, gated per phase.
//!
//! Four phases, each independently runnable and gate-checked:
//!
//! - Plan: admission and sizes. Writes only the audit ledger.
//! - Copy: starts in an empty target and records the directory identities for
//!   resume. Existing files must already match; a copy never replaces them.
//! - Cutover: inside the destructive transaction lock — incremental top-up,
//!   rename to `.bak`, junction, write-through probe; any failure rolls the
//!   rename back.
//! - Finish: drop the backup only while its matching target entries are held.
//!
//! Rollback refuses diverged trees. The ledger appends one JSON line per phase.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub(crate) mod copy_operation;
#[cfg(windows)]
pub(crate) mod finishing;
#[cfg(windows)]
mod junction;
mod receipt;
#[cfg(windows)]
mod rollback;
#[cfg(windows)]
pub(crate) mod security;
#[cfg(windows)]
mod streams;

/// Copy is re-runnable; this cap only bounds one pass.
const COPY_FILE_CAP: usize = 200_000;
/// Plan-phase walk bound for the hardlink scan; beyond it the migration is
/// refused rather than guessed about.
const PLAN_FILE_CAP: u64 = 100_000;
const SOURCE_TOO_DEEP: &str = "source_tree_too_deep";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationPlan {
    pub source: String,
    pub target: String,
    pub ok: bool,
    /// Admission refusals, as stable codes the UI localises.
    pub rejections: Vec<String>,
    pub source_kb: i64,
    /// True when the size estimate hit the walk cap and is a lower bound; the
    /// UI must present it as an estimate, never as a confirmed capacity.
    #[serde(default)]
    pub source_kb_capped: bool,
    pub file_count: u64,
    pub target_free_kb: i64,
    /// False when the free-space query failed: the plan then refuses instead
    /// of silently skipping the capacity check.
    #[serde(default = "default_true")]
    pub free_space_known: bool,
    /// The target root does not exist yet or its permissions cannot be read.
    /// Copy still verifies each destination directory before writing payloads.
    #[serde(default)]
    pub root_permissions_pending: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationCopyReport {
    pub files: u64,
    pub source_kb: i64,
    /// Protocol-compat field: the copy cap now aborts the pass with an Err
    /// (see `copy_phase`), so this is always false on a successful report.
    pub files_capped: bool,
    /// Relative paths skipped because they are reparse points (recorded,
    /// never followed). These travel in the ledger, not in the copy.
    pub reparse_skipped: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationCutoverReport {
    pub ok: bool,
    pub junction: String,
    pub backup: String,
    /// True when the rename/junction failed and was rolled back cleanly.
    pub rolled_back: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationFinishReport {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice_paths: Option<[String; 2]>,
    pub removed_bak: bool,
    /// Files still only in the backup (verification refused the delete).
    pub missing_in_target: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationRollbackReport {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice_paths: Option<[String; 2]>,
    pub ok: bool,
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<MigrationRecovery>,
}

/// Preserve the original message for older readers. File names are separate
/// values, never parts of a comma-delimited reason list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationRecovery {
    pub restored: bool,
    pub backup: String,
    pub target: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MigrationState {
    /// No source, no backup, no junction.
    Absent,
    /// Source is a plain directory (nothing started, or rolled back).
    Idle,
    /// Both directory identities are recorded; copying can be resumed.
    CopyPending,
    /// Target populated by Copy; source untouched.
    Copied,
    /// Source is a junction to the target and the backup exists.
    #[serde(rename = "cutover", alias = "cut_over")]
    CutOver,
    /// Junction in place, backup gone (finish completed).
    Finished,
    /// A combination that does not match any phase — needs manual attention.
    Inconsistent,
    /// The verified rollback copy was committed for removal. Cleanup can be retried.
    CleanupPending,
    /// The original name is free and both verified directory identities remain.
    RecoveryPending,
}

#[derive(Debug, Serialize)]
pub struct PendingMigration {
    pub manual_only: bool,
    pub source: String,
    pub target: String,
    pub state: MigrationState,
    #[cfg(windows)]
    pub source_restored: bool,
    #[cfg(windows)]
    pub copy_reminder: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct PendingMigrations {
    pub entries: Vec<PendingMigration>,
    pub incomplete: bool,
}

pub fn pending_migrations() -> Result<PendingMigrations, String> {
    receipt::pending().map_err(|error| error.to_string())
}

pub fn dismiss_migration_reminder(
    source: &str,
    target: &str,
    revision: &str,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        receipt::dismiss_copy_reminder(Path::new(source), Path::new(target), revision)
    }
    #[cfg(not(windows))]
    {
        let _ = (source, target, revision);
        Err("directory migration requires Windows".into())
    }
}

use copy_operation::{cancelled as copy_cancelled, CANCELLED};

fn lower(p: &Path) -> String {
    p.to_string_lossy()
        .to_lowercase()
        .trim_end_matches(['\\', '/'])
        .to_string()
}

fn migration_path_key(path: &Path) -> String {
    lower(&path.components().collect::<PathBuf>()).replace('/', "\\")
}

fn junction_target(source: &Path, target: &Path) -> std::io::Result<(PathBuf, (u32, u64))> {
    #[cfg(windows)]
    {
        let target = junction::Target::open(target)?;
        let junction = junction::Junction::open(source, false)?;
        let linked = junction.verify_target(&target)?;
        Ok((linked.path().into(), target.receipt_id()?))
    }
    #[cfg(not(windows))]
    {
        let _ = (source, target);
        Err(std::io::Error::other(
            "directory migration requires Windows",
        ))
    }
}

// Equivalence hints only for replacing an in-memory notice after a verified
// migration. Never dispatch an operation with these spellings. The source can
// itself be a junction, so expand only its ordinary parent directories.
fn notice_paths(source: &Path, target: &Path) -> Option<[String; 2]> {
    #[cfg(windows)]
    {
        let expand = |p: &Path| {
            crate::fsutil::expand_short_prefix(p)
                .filter(|name| name.uncertain_tail == 0)
                .map(|name| name.spelling)
        };
        let parent = expand(source.parent()?);
        let destination = expand(target);
        if parent.is_none() && destination.is_none() {
            return None;
        }
        let origin = match parent {
            Some(dir) => PathBuf::from(dir).join(source.file_name()?),
            None => source.to_owned(),
        };
        Some([
            origin.to_str()?.to_owned(),
            destination.unwrap_or(target.to_str()?.to_owned()),
        ])
    }
    #[cfg(not(windows))]
    {
        let _ = (source, target);
        None
    }
}

fn sibling_suffix(path: &Path, suffix: &str) -> PathBuf {
    let Some(name) = path.file_name() else {
        return path.join(suffix);
    };
    let mut name = name.to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

fn backup_path(source: &Path) -> PathBuf {
    sibling_suffix(source, ".bak")
}

fn pending_path(source: &Path) -> PathBuf {
    sibling_suffix(source, ".bak.cleanup")
}

fn is_reparse(p: &Path) -> bool {
    crate::fsutil::is_reparse_point(p)
}

/// Reparse-ness straight from metadata already in hand (no second probe).
fn meta_is_reparse(md: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        md.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        md.file_type().is_symlink()
    }
}

fn meta_is_directory(md: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;
        md.file_attributes() & FILE_ATTRIBUTE_DIRECTORY.0 != 0
    }
    #[cfg(not(windows))]
    {
        md.is_dir() || md.file_type().is_symlink()
    }
}

/// True when any directory ABOVE `p` is a reparse point: a source reached
/// through a junction would make the migration operate on the junction's
/// destination, not the path the user typed.
fn ancestors_have_reparse(p: &Path) -> bool {
    p.ancestors().skip(1).any(is_reparse)
}

/// Admitted paths have no mount or junction in their parent chain. Query the
/// local drive itself so capacity probing never opens the supplied leaf.
fn free_kb_for_target(target: &Path) -> Option<i64> {
    free_kb_of(target.ancestors().last()?)
}

/// Byte-for-byte comparison of two files, streaming in 64 KiB chunks. This is
/// the copy gate: a same-length file with different content must never be
/// mistaken for a completed copy.
fn files_equal(a: &Path, b: &Path) -> Result<bool, String> {
    #[cfg(not(windows))]
    use std::fs::File::open;
    #[cfg(windows)]
    use streams::open;
    let fa = open(a).map_err(|e| format!("{}: {e}", a.display()))?;
    let fb = open(b).map_err(|e| format!("{}: {e}", b.display()))?;
    readers_equal(fa, fb).map_err(|err| err.to_string())
}

#[cfg(windows)]
use streams::equal as readers_equal;

#[cfg(not(windows))]
fn readers_equal(mut fa: std::fs::File, mut fb: std::fs::File) -> std::io::Result<bool> {
    use std::io::Read;
    fn read_fill(f: &mut std::fs::File, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut n = 0;
        while n < buf.len() {
            match f.read(&mut buf[n..]) {
                Ok(0) => break,
                Ok(k) => n += k,
                Err(e) => return Err(e),
            }
        }
        Ok(n)
    }
    let mut ba = [0u8; 64 * 1024];
    let mut bb = [0u8; 64 * 1024];
    loop {
        // A large file comparison must honour a cancel request; without this
        // one multi-GB file kept the copy/cutover unresponsive until it ended.
        if copy_cancelled() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "migrate:cancelled",
            ));
        }
        let na = read_fill(&mut fa, &mut ba)?;
        let nb = read_fill(&mut fb, &mut bb)?;
        if na != nb {
            return Ok(false);
        }
        if na == 0 {
            return Ok(true);
        }
        if ba[..na] != bb[..nb] {
            return Ok(false);
        }
    }
}

// Comparison only. Keep the exact original paths for operations and for
// deriving the two sibling names. Compare the verified prefix even when the
// new destination does not yet have a directory ID of its own.
type DirectoryId = (u32, u64);
struct Location {
    literal: String,
    resolved: String,
    ancestors: Vec<DirectoryId>,
    id: Option<DirectoryId>,
}

impl Location {
    fn read(path: &Path) -> Self {
        let literal = migration_path_key(path);
        #[cfg(windows)]
        let expanded = path
            .as_os_str()
            .as_encoded_bytes()
            .contains(&b'~')
            .then(|| crate::fsutil::expand_short_prefix(path))
            .flatten()
            .map(|name| migration_path_key(Path::new(&name.spelling)));
        #[cfg(not(windows))]
        let expanded: Option<String> = None;
        let (ancestors, id) = match crate::fsutil::path_id_chain(path) {
            Ok(mut ids) => {
                let id = ids.pop();
                (ids, id)
            }
            Err(_) => (
                path.parent()
                    .and_then(|p| crate::fsutil::path_id_chain(p).ok())
                    .unwrap_or_default(),
                None,
            ),
        };
        Self {
            resolved: expanded.unwrap_or_else(|| literal.clone()),
            literal,
            ancestors,
            id,
        }
    }

    fn same(&self, other: &Self) -> bool {
        self.literal == other.literal
            || self.resolved == other.resolved
            || self.id.is_some_and(|id| other.id == Some(id))
            // A future child has no ID. Two local drive names can still
            // denote the same parent directory.
            || (self.id.is_none() && other.id.is_none()
                && self.ancestors.last().is_some_and(|id| other.ancestors.last()==Some(id))
                && self.literal.rsplit('\\').next()==other.literal.rsplit('\\').next())
    }

    fn contains(&self, child: &Self) -> bool {
        child.literal.starts_with(&format!("{}\\", self.literal))
            || child.resolved.starts_with(&format!("{}\\", self.resolved))
            || self.id.is_some_and(|id| child.ancestors.contains(&id))
    }

    fn protected(&self, roots: &[Self]) -> bool {
        roots
            .iter()
            .any(|root| root.same(self) || root.contains(self))
    }
}

// The final source component determines both sibling names and the
// replacement junction. A DOS alias of that component is not its real name.
// Inspect the entry, including a junction, without following the final link.
#[cfg(windows)]
fn original_entry(path: &Path) -> std::io::Result<Option<PathBuf>> {
    match crate::fsutil::open_local_scan_leaf(path, 0x80, 7) {
        Ok((_parents, pin)) => pin.original_spelling(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn check_locations(
    source: &Path,
    target: &Path,
    archive: Option<&Path>,
    roots: &crate::triage::TriageRoots,
    rej: &mut Vec<String>,
) {
    #[cfg(windows)]
    for entry in std::iter::once(source).chain(archive) {
        match original_entry(entry) {
            Ok(None) => {}
            Ok(Some(_)) => {
                rej.push("source_short_name".into());
                break;
            }
            Err(_) => {
                rej.push("migration_directory_mode_unavailable".into());
                break;
            }
        }
    }
    let src = Location::read(source);
    let dst = Location::read(target);
    if src.same(&dst) {
        rej.push("same_path".into());
    }
    if src.contains(&dst) || dst.contains(&src) {
        rej.push("nested_paths".into());
    }
    let backup = backup_path(source);
    let pending = pending_path(source);
    if [&backup, &pending].into_iter().any(|path| {
        let reserved = Location::read(path);
        reserved.same(&dst) || reserved.contains(&dst) || dst.contains(&reserved)
    }) {
        rej.push("backup_path_taken".into());
    }
    let data = program_data_root();
    let protected = [roots.windows.as_path(), data.as_path()].map(Location::read);
    if src.protected(&protected) {
        rej.push("source_protected_tree".into());
    }
    if dst.protected(&protected) {
        rej.push("target_protected_tree".into());
    }
    if archive.is_some_and(|p| Location::read(p).protected(&protected)) {
        rej.push("backup_protected_tree".into());
    }
    if src.literal.contains("\\windowsapps\\") || src.resolved.contains("\\windowsapps\\") {
        rej.push("source_msix".into());
    }
}

// Revalidate the relationship using the handles held across the first
// possible creation. A spelling check made before pinning is insufficient.
#[cfg(windows)]
fn disjoint_copy_roots(
    source: &[crate::fsutil::DirPin],
    target_parent: &[crate::fsutil::DirPin],
    existing: Option<&crate::fsutil::DirPin>,
) -> Result<(), String> {
    let id = |pin: &crate::fsutil::DirPin| pin.file_identity().map_err(|error| error.to_string());
    let source_id = id(source.last().ok_or("source_missing")?)?;
    for ancestor in target_parent {
        if id(ancestor)? == source_id {
            return Err("admission refused: nested_paths".into());
        }
    }
    if let Some(target) = existing {
        let target_id = id(target)?;
        if source_id == target_id {
            return Err("admission refused: same_path".into());
        }
        for ancestor in source {
            if id(ancestor)? == target_id {
                return Err("admission refused: nested_paths".into());
            }
        }
    }
    Ok(())
}

fn program_data_root() -> PathBuf {
    std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
}

/// Free kilobytes on the volume holding `path` (0 when unavailable — the
/// plan then skips the free-space check instead of guessing).
fn free_kb_of(path: &Path) -> Option<i64> {
    #[cfg(windows)]
    {
        crate::fsutil::available_space_bytes(path).map(|free| (free / 1024) as i64)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}

/// Admission for both Plan and Cutover. Pure-ish: filesystem probes only.
///
/// The path strings are ultimately passed to `cmd.exe /c mklink /J` at the
/// cutover phase. std quotes each argument so cmd metacharacters inside a
/// quoted arg stay literal — but a path containing `&` can still terminate
/// the quoted region if the path also has no spaces (std only quotes when the
/// arg contains whitespace). Rejecting these characters at admission is the
/// cheapest defence; a native reparse-point API would be the full fix.
fn path_has_cmd_metachars(path_lower: &str) -> bool {
    path_lower
        .chars()
        .any(|c| matches!(c, '<' | '>' | '&' | '|' | '^' | '%' | '\u{0}'))
}

fn migration_location_rejections(paths: &[(&str, &Path)]) -> Vec<String> {
    #[cfg(windows)]
    let libraries = crate::safety::libraries::Guard::new();
    let protected = crate::yarn_classic::state_parent();
    let mut rejections = Vec::new();
    for &(label, path) in paths {
        let raw = path.to_string_lossy();
        if path_has_cmd_metachars(&raw) {
            rejections.push(format!("{label}_cmd_metachar"));
        } else if !path
            .parent()
            .is_some_and(|parent| crate::fsutil::is_local_drive_path(&parent.to_string_lossy()))
        {
            rejections.push(format!("{label}_not_local_fixed"));
        } else if protected
            .is_some_and(|parent| crate::yarn_classic::is_state_path(path, parent, true))
        {
            rejections.push(format!("{label}_protected_tree"));
        } else if !migration_volume_supported(path) {
            rejections.push("migration_volume_unsupported".into());
        } else {
            // Reject before copying the first byte, including the sibling
            // names used for reversible cutover and finalization.
            #[cfg(windows)]
            if libraries.check_path(path).is_err()
                || (label == "source"
                    && (libraries.check_path(&backup_path(path)).is_err()
                        || libraries.check_path(&pending_path(path)).is_err()))
            {
                rejections.push(format!("{label}_protected_tree"));
            }
        }
    }
    rejections
}

fn migration_volume_supported(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::GetVolumeInformationW;
        let Some(root) = path.ancestors().last().and_then(Path::to_str) else {
            return false;
        };
        let wide = crate::fsutil::to_wide(root);
        let mut name = [0u16; 32];
        if unsafe {
            GetVolumeInformationW(
                PCWSTR(wide.as_ptr()),
                None,
                None,
                None,
                None,
                Some(&mut name),
            )
        }
        .is_err()
        {
            return false;
        }
        // The compatibility receipts use NTFS's 64-bit file indexes.
        let length = name
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(name.len());
        supported_filesystem(&String::from_utf16_lossy(&name[..length]))
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

#[cfg(windows)]
fn supported_filesystem(name: &str) -> bool {
    name.eq_ignore_ascii_case("NTFS")
}

fn copy_admission(
    source: &Path,
    target: &Path,
    roots: &crate::triage::TriageRoots,
) -> (Option<receipt::Receipt>, Vec<String>) {
    let refused = migration_location_rejections(&[("source", source), ("target", target)]);
    if !refused.is_empty() {
        return (None, refused);
    }
    match receipt::Receipt::for_copy(source, target) {
        Ok(previous) => {
            let reasons = check_local_admission(source, target, roots, previous.is_some());
            (previous, reasons)
        }
        Err(reason) => {
            // A receipt refusal and a geometric conflict can both apply.
            // Keep the same path diagnostics as live admission without
            // attempting a copy or continuing a cancelled inventory.
            let mut reasons = Vec::new();
            if reason != CANCELLED && !copy_cancelled() {
                check_locations(source, target, None, roots, &mut reasons);
            }
            reasons.push(reason.into());
            (None, reasons)
        }
    }
}

fn check_admission(
    source: &Path,
    target: &Path,
    roots: &crate::triage::TriageRoots,
    allow_populated_target: bool,
) -> Vec<String> {
    let refused = migration_location_rejections(&[("source", source), ("target", target)]);
    if !refused.is_empty() {
        return refused;
    }
    let mut reasons = check_local_admission(source, target, roots, allow_populated_target);
    if let Err(reason) = receipt::Receipt::check_record_location(source, target) {
        reasons.push(reason.into());
    }
    reasons
}

fn check_local_admission(
    source: &Path,
    target: &Path,
    roots: &crate::triage::TriageRoots,
    allow_populated_target: bool,
) -> Vec<String> {
    let mut rej = Vec::new();
    #[cfg(windows)]
    if !crate::restore::publish::automatic_file_restore_supported() {
        return vec!["target_publication_unsupported".into()];
    }
    let tgt_l = migration_path_key(target);
    check_locations(source, target, None, roots, &mut rej);
    let source_md = metadata_or_absent(source);
    match source_md {
        Ok(None) | Err(_) => rej.push("source_missing".into()),
        Ok(Some(md)) => {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if md.file_attributes() & 0x400 != 0 {
                    rej.push("source_is_reparse".into());
                }
            }
            #[cfg(not(windows))]
            if md.file_type().is_symlink() {
                rej.push("source_is_reparse".into());
            }
        }
    }
    if rej.is_empty()
        && (source.join("Squirrel.exe").is_file() || source.join("SquirrelSetup.exe").is_file())
    {
        rej.push("source_squirrel_updater".into());
    }
    // A pre-existing backup blocks a clean rename target choice.
    if !rej.iter().any(|reason| reason == "backup_path_taken")
        && [backup_path(source), pending_path(source)]
            .iter()
            .any(|path| std::fs::symlink_metadata(path).is_ok())
    {
        rej.push("backup_path_taken".into());
    }
    // Target: must be absent or an empty directory, on a local fixed drive,
    // and its parent must exist.
    if !crate::fsutil::is_local_drive_path(&tgt_l) {
        rej.push("target_not_local_fixed".into());
    } else {
        match std::fs::symlink_metadata(target) {
            Err(_) => {
                if !target
                    .parent()
                    .is_some_and(crate::fsutil::local_scan_is_dir)
                {
                    rej.push("target_parent_missing".into());
                }
            }
            Ok(md) => {
                if meta_is_reparse(&md) {
                    rej.push("target_is_reparse".into());
                } else if !allow_populated_target
                    && std::fs::read_dir(target)
                        .map(|mut entries| entries.next().is_some())
                        .unwrap_or(true)
                {
                    rej.push("target_not_empty".into());
                }
            }
        }
    }
    // Reaching the source or target through a junction/mount point would make
    // every phase operate on the link destination rather than the typed path.
    if ancestors_have_reparse(source) {
        rej.push("source_ancestor_reparse".into());
    }
    if ancestors_have_reparse(target) {
        rej.push("target_ancestor_reparse".into());
    }
    rej
}

/// Path-shape re-check for the destructive tail (finish/rollback). The full
/// plan admission cannot apply — the source is already a junction — so every
/// path these phases may touch is verified here instead, inside the exclusive
/// lock, right before any delete or rename.
fn check_destructive(source: &Path, target: &Path, backup: &Path) -> Vec<String> {
    let mut rejected = check_recovery_paths(source, target, backup);
    if rejected.is_empty() {
        if let Err(reason) = receipt::Receipt::check_scope(source, target) {
            rejected.push(reason.into());
        }
    }
    rejected
}

fn check_recovery_paths(source: &Path, target: &Path, backup: &Path) -> Vec<String> {
    let mut rej = migration_location_rejections(&[
        ("source", source),
        ("target", target),
        ("backup", backup),
    ]);
    if !rej.is_empty() {
        return rej;
    }
    let tgt_l = migration_path_key(target);
    let roots = crate::triage::roots_from_env();
    check_locations(source, target, Some(backup), &roots, &mut rej);
    for (label, p) in [("source", source), ("target", target), ("backup", backup)] {
        // The source itself is a junction at this point; ancestors are not.
        if ancestors_have_reparse(p) {
            rej.push(format!("{label}_ancestor_reparse"));
        }
    }
    if !crate::fsutil::is_local_drive_path(&tgt_l) {
        rej.push("target_not_local_fixed".into());
    }
    match std::fs::symlink_metadata(target) {
        Err(_) => rej.push("target_missing".into()),
        Ok(md) => {
            if meta_is_reparse(&md) {
                rej.push("target_is_reparse".into());
            } else if !md.is_dir() {
                rej.push("target_not_directory".into());
            }
        }
    }
    match std::fs::symlink_metadata(backup) {
        Err(_) => rej.push("backup_missing".into()),
        Ok(md) => {
            if meta_is_reparse(&md) {
                rej.push("backup_is_reparse".into());
            } else if !md.is_dir() {
                rej.push("backup_not_directory".into());
            }
        }
    }
    rej
}

#[cfg(windows)]
pub(crate) fn source_encrypted(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_ENCRYPTED;
    metadata.file_attributes() & FILE_ATTRIBUTE_ENCRYPTED.0 != 0
}

#[cfg(windows)]
fn check_automatic_attributes(
    metadata: &std::fs::Metadata,
    handle: std::os::windows::io::RawHandle,
) -> Result<(), &'static str> {
    if streams::is_compressed(metadata) {
        return Err("migration_compressed_unsupported");
    }
    if metadata.is_dir()
        && streams::case_sensitive(handle).map_err(|_| "migration_directory_mode_unavailable")?
    {
        return Err("migration_case_sensitive_unsupported");
    }
    Ok(())
}

#[cfg(windows)]
fn check_source_directory(directory: &crate::fsutil::DirPin) -> Result<(), &'static str> {
    use std::os::windows::io::AsRawHandle;
    let metadata = crate::fsutil::pin_metadata(directory).map_err(|_| "source_unreadable")?;
    if !meta_is_directory(&metadata) || meta_is_reparse(&metadata) {
        return Err("source_unreadable");
    }
    if source_encrypted(&metadata) {
        return Err("source_efs_unsupported");
    }
    check_automatic_attributes(&metadata, directory.as_raw_handle())?;
    directory.check_data_streams().map_err(|error| {
        if error.kind() == std::io::ErrorKind::InvalidData {
            "source_directory_streams_unsupported"
        } else {
            "source_unreadable"
        }
    })
}

#[cfg(windows)]
struct CopyEstimate {
    unit: u64,
    logical: u64,
    required: u64,
    count: u64,
}

#[cfg(windows)]
impl CopyEstimate {
    fn scan(
        &mut self,
        source: &crate::fsutil::DirPin,
        target: Option<&crate::fsutil::DirPin>,
        depth: usize,
    ) -> Result<(), &'static str> {
        use crate::fsutil;
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

        check_source_directory(source)?;
        let remaining = (PLAN_FILE_CAP - self.count) as usize;
        let (entries, capped) =
            fsutil::read_pinned_directory_entries(source, remaining, copy_cancelled)
                .map_err(|_| "source_unreadable")?;
        if copy_cancelled() {
            return Err(CANCELLED);
        }
        if capped {
            return Err("source_too_many_files");
        }
        self.count += entries.len() as u64;
        for (name, attributes) in entries {
            if copy_cancelled() {
                return Err(CANCELLED);
            }
            if depth >= fsutil::PINNED_TREE_MAX_DEPTH {
                return Err(SOURCE_TOO_DEEP);
            }
            if attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
                return Err("source_child_reparse");
            }
            let source_child =
                fsutil::open_local_child(source, &name).map_err(|_| "source_unreadable")?;
            let metadata = fsutil::pin_metadata(&source_child).map_err(|_| "source_unreadable")?;
            if source_encrypted(&metadata) {
                return Err("source_efs_unsupported");
            }
            let target_child = match target.map(|pin| fsutil::open_local_child(pin, &name)) {
                Some(Ok(pin)) => Some(pin),
                Some(Err(err)) if err.kind() != std::io::ErrorKind::NotFound => {
                    return Err("target_space_unknown");
                }
                _ => None,
            };
            if let Some(child) = &target_child {
                let metadata = fsutil::pin_metadata(child).map_err(|_| "target_space_unknown")?;
                check_automatic_attributes(&metadata, child.as_raw_handle())?;
            }
            let allocation = if metadata.is_dir() {
                self.scan(&source_child, target_child.as_ref(), depth + 1)?;
                self.unit
            } else {
                check_automatic_attributes(&metadata, source_child.as_raw_handle())?;
                if source_child
                    .file_link_count()
                    .map_err(|_| "source_unreadable")?
                    != 1
                {
                    return Err("source_hardlinks");
                }
                let file = fsutil::clone_pinned_regular_file(&source_child)
                    .map_err(|_| "source_unreadable")?;
                let (size, allocation) =
                    streams::sizes(&file, self.unit).map_err(|_| "source_unreadable")?;
                self.logical = self.logical.saturating_add(size);
                allocation
            };
            if target_child.is_none() {
                self.required = self.required.saturating_add(allocation.max(self.unit));
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
fn copy_space(source: &Path, target: &Path, resume: bool) -> Result<(u64, u64, u64), &'static str> {
    use crate::fsutil;
    use std::os::windows::io::AsRawHandle;
    if copy_cancelled() {
        return Err(CANCELLED);
    }
    let source = fsutil::pin_local_scan_path(source).map_err(|_| "source_unreadable")?;
    let (target_pins, target_exists) = match fsutil::pin_local_scan_path(target) {
        Ok(pins) => (pins, true),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound && !resume => (
            fsutil::pin_local_scan_path(target.parent().ok_or("target_parent_missing")?)
                .map_err(|_| "target_space_unknown")?,
            false,
        ),
        Err(_) => return Err("target_space_unknown"),
    };
    let target_root = target_pins.last().ok_or("target_space_unknown")?;
    let metadata = fsutil::pin_metadata(target_root).map_err(|_| "target_space_unknown")?;
    if source_encrypted(&metadata) {
        return Err("target_efs_unsupported");
    }
    check_automatic_attributes(&metadata, target_root.as_raw_handle())?;
    let unit = fsutil::local_allocation_unit(target).ok_or("target_space_unknown")?;
    let mut estimate = CopyEstimate {
        unit,
        logical: 0,
        required: 0,
        count: 0,
    };
    estimate.scan(
        source.last().ok_or("source_unreadable")?,
        (resume && target_exists).then_some(target_root),
        0,
    )?;
    Ok((
        estimate.logical.div_ceil(1024),
        estimate.required.div_ceil(1024),
        estimate.count,
    ))
}

#[cfg(not(windows))]
fn copy_space(_: &Path, _: &Path, _: bool) -> Result<(u64, u64, u64), &'static str> {
    Err("target_space_unknown")
}

fn check_copy_active() -> Result<(), &'static str> {
    if copy_cancelled() {
        Err(CANCELLED)
    } else {
        Ok(())
    }
}

fn check_copy_space(required_kb: u64, free_kb: Option<i64>) -> Result<(), &'static str> {
    check_copy_active()?;
    let free = free_kb
        .and_then(|value| u64::try_from(value).ok())
        .ok_or("target_space_unknown")?;
    if required_kb > free {
        Err("target_not_enough_space")
    } else {
        Ok(())
    }
}

/// Phase 1: admission, sizes, free space. Leaves both trees untouched.
pub fn plan(source: &str, target: &str) -> MigrationPlan {
    let planned = read_plan(source, target);
    record_plan(&planned);
    planned
}

fn record_plan(plan: &MigrationPlan) {
    ledger(
        &plan.source,
        &plan.target,
        "plan",
        if plan.ok { "ok" } else { "refused" },
    );
}

fn read_plan(source: &str, target: &str) -> MigrationPlan {
    let source = PathBuf::from(source.trim());
    let target = PathBuf::from(target.trim());
    plan_with_free(&source, &target, || free_kb_for_target(&target))
}

/// plan() with the free-space answer injected: the capacity rule is testable
/// without stubbing the Win32 query.
fn plan_with_free(
    source: &Path,
    target: &Path,
    free_space: impl FnOnce() -> Option<i64>,
) -> MigrationPlan {
    let roots = crate::triage::roots_from_env();
    let (previous, mut rejections) = copy_admission(source, target, &roots);
    let resuming = previous.is_some();
    let root_permissions_pending = if rejections.is_empty() {
        match existing_root_permissions_match(source, target) {
            Some(true) => false,
            Some(false) => {
                rejections.push("target_directory_permissions_differ".into());
                false
            }
            None => true,
        }
    } else {
        false
    };
    let ok = rejections.is_empty();
    let free = if ok
        || rejections
            .iter()
            .all(|reason| reason == "target_parent_missing")
    {
        free_space()
    } else {
        None
    };
    let (source_kb, file_count) = if ok {
        match copy_space(source, target, resuming) {
            Ok((size, required, count)) => {
                if let Err(reason) = check_copy_space(required, free) {
                    rejections.push(reason.into());
                }
                (i64::try_from(size).unwrap_or(i64::MAX), count)
            }
            Err(reason) => {
                rejections.push(reason.into());
                (0, 0)
            }
        }
    } else {
        (0, 0)
    };
    let mut display_source = source.to_path_buf();
    #[cfg(windows)]
    if rejections.iter().any(|code| code == "source_short_name") {
        if let Ok(Some(original)) = original_entry(source) {
            display_source = original;
        }
    }
    MigrationPlan {
        source: display_source.to_string_lossy().into_owned(),
        target: target.to_string_lossy().into_owned(),
        ok: rejections.is_empty(),
        rejections,
        source_kb,
        source_kb_capped: false,
        file_count,
        target_free_kb: free.unwrap_or(0),
        free_space_known: free.is_some(),
        root_permissions_pending,
    }
}

#[cfg(windows)]
fn existing_root_permissions_match(source: &Path, target: &Path) -> Option<bool> {
    let _source_path = crate::fsutil::pin_local_scan_path(source).ok()?;
    let _target_path = crate::fsutil::pin_local_scan_path(target).ok()?;
    let source = streams::open(source).ok()?;
    let target = streams::open(target).ok()?;
    security::objects_equal(&source, &target).ok()
}

#[cfg(not(windows))]
fn existing_root_permissions_match(_: &Path, _: &Path) -> Option<bool> {
    None
}

/// Copy bookkeeping: files written, reparse children skipped (recorded, not
/// followed), and whether the pass hit the file cap.
#[derive(Default)]
struct CopyState {
    files: u64,
    reparse: Vec<String>,
    capped: bool,
}

/// Publish only complete files, with the same access protection as the source.
#[cfg(windows)]
fn copy_new_file(
    source: &Path,
    destination: &Path,
    parent: &crate::fsutil::DirPin,
) -> Result<(), String> {
    use std::sync::atomic::Ordering;
    let flag = copy_operation::flag();
    copy_new_file_cancellable(source, destination, parent, &|_| {
        flag.as_ref()
            .is_some_and(|flag| flag.load(Ordering::Acquire))
    })
}

#[cfg(windows)]
fn copy_new_file_cancellable(
    source: &Path,
    destination: &Path,
    parent: &crate::fsutil::DirPin,
    cancelled: &impl Fn(i64) -> bool,
) -> Result<(), String> {
    use crate::restore::publish;
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Storage::FileSystem::{FILE_WRITE_ATTRIBUTES, FILE_WRITE_EA, READ_CONTROL};

    let result = (|| -> std::io::Result<()> {
        let _source_pins = crate::fsutil::pin_local_scan_path(source)?;
        let source = streams::open(source)?;
        let source_metadata = source.metadata()?;
        if source_encrypted(&source_metadata) {
            return Err(std::io::Error::other("source_efs_unsupported"));
        }
        check_automatic_attributes(&source_metadata, source.as_raw_handle())
            .map_err(std::io::Error::other)?;
        let temporary = crate::fsutil::atomic_tmp_path(destination);
        let file = publish::create_temporary_file(
            parent,
            temporary.file_name().unwrap(),
            FILE_WRITE_ATTRIBUTES.0 | FILE_WRITE_EA.0 | READ_CONTROL.0,
        )?;
        // The exclusive handle deletes the staged file on cancellation or
        // process exit. Check inherited security before feeding it any data.
        if !security::objects_equal(&source, &file)? {
            return Err(std::io::Error::other("migrate:file_permissions_differ"));
        }
        let target_metadata = file.metadata()?;
        if source_encrypted(&target_metadata) {
            return Err(std::io::Error::other("target_efs_unsupported"));
        }
        check_automatic_attributes(&target_metadata, file.as_raw_handle())
            .map_err(std::io::Error::other)?;
        publish::check_temporary_publication(&file).map_err(migration_publication_error)?;
        streams::copy(source, &file, cancelled)?;
        if copy_cancelled() {
            return Err(std::io::Error::other(CANCELLED));
        }
        publish::commit_file(&file, destination.file_name().unwrap())?;
        publish::keep_published_entry(&file).map_err(migration_publication_error)
    })();
    result.map_err(|error| error.to_string())
}

#[cfg(windows)]
fn migration_publication_error(error: std::io::Error) -> std::io::Error {
    if error.kind() == std::io::ErrorKind::Unsupported {
        return std::io::Error::other("target_publication_unsupported");
    }
    error
}

#[cfg(not(windows))]
fn copy_new_file(
    _source: &Path,
    _destination: &Path,
    _parent: &crate::fsutil::DirPin,
) -> Result<(), String> {
    Err("directory migration requires Windows".into())
}

/// Recursively copy missing entries. Existing bytes are never replaced.
fn copy_tree(
    from: &Path,
    to: &Path,
    rel: &str,
    depth: usize,
    state: &mut CopyState,
) -> Result<(), String> {
    if copy_cancelled() {
        return Err("migrate:cancelled".into());
    }
    // Admission checks the source and target roots only. A pre-planted junction
    // or symlink below the target would make every later write land outside the
    // target tree, so the copy refuses the whole operation instead of following it.
    if is_reparse(to) {
        return Err(format!(
            "migrate:target reparse point refused: {}",
            to.display()
        ));
    }
    let _source = crate::fsutil::pin_target_readonly(from).map_err(|err| err.to_string())?;
    let _target_dirs = crate::fsutil::create_dirs_pinned(to).map_err(|err| err.to_string())?;
    let target_pin = crate::fsutil::pin_target_readonly(to).map_err(|err| err.to_string())?;
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        let source = streams::open(from).map_err(|err| err.to_string())?;
        let target = streams::open(to).map_err(|err| err.to_string())?;
        for folder in [&source, &target] {
            let metadata = folder.metadata().map_err(|err| err.to_string())?;
            check_automatic_attributes(&metadata, folder.as_raw_handle())?;
        }
        if !security::objects_equal(&source, &target).map_err(|err| err.to_string())? {
            return Err(format!(
                "migrate:directory_permissions_differ: {}",
                to.display()
            ));
        }
        streams::copy_directory_attributes(&source, &target, to).map_err(|err| err.to_string())?;
    }
    let read = std::fs::read_dir(from).map_err(|e| e.to_string())?;
    for entry in read {
        // An enumeration error is a hole in the copy, not a skippable entry.
        let entry = entry.map_err(|e| format!("{rel}: {e}"))?;
        if copy_cancelled() {
            return Err("migrate:cancelled".into());
        }
        if state.files >= COPY_FILE_CAP as u64 {
            state.capped = true;
            return Ok(());
        }
        let child_depth = depth + 1;
        if child_depth > crate::fsutil::PINNED_TREE_MAX_DEPTH {
            return Err(SOURCE_TOO_DEEP.into());
        }
        let child_from = entry.path();
        let child_rel = if rel.is_empty() {
            entry.file_name().to_string_lossy().into_owned()
        } else {
            format!("{rel}\\{}", entry.file_name().to_string_lossy())
        };
        if is_reparse(&child_from) {
            state.reparse.push(child_rel);
            continue;
        }
        let child_to = to.join(entry.file_name());
        let is_dir = entry.file_type().map_err(|err| err.to_string())?.is_dir();
        if is_dir {
            copy_tree(&child_from, &child_to, &child_rel, child_depth, state)?;
        } else {
            state.files += 1;
            match std::fs::symlink_metadata(&child_to) {
                Ok(meta)
                    if meta.is_file()
                        && !meta_is_reparse(&meta)
                        && !crate::fsutil::has_multiple_links(&child_to)
                        && files_equal(&child_from, &child_to)? => {}
                Ok(_) => return Err(format!("migrate:copy_conflict: {child_rel}")),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    copy_new_file(&child_from, &child_to, &target_pin).map_err(|err| {
                        if matches!(
                            err.as_str(),
                            CANCELLED
                                | "target_publication_unsupported"
                                | "source_efs_unsupported"
                                | "target_efs_unsupported"
                                | "migration_compressed_unsupported"
                        ) {
                            err
                        } else {
                            format!("{child_rel}: {err}")
                        }
                    })?;
                }
                Err(err) => return Err(format!("{child_rel}: {err}")),
            }
        }
    }
    Ok(())
}

/// Compare exact relative paths, including empty directories. When resuming,
/// allow additions in the source but reject any divergence of existing bytes.
fn compare_trees(a: &Path, b: &Path, allow_extra_in_b: bool) -> Result<Vec<String>, String> {
    fn walk(
        root: &Path,
        rel: &Path,
        depth: usize,
        out: &mut BTreeMap<PathBuf, Option<u64>>,
    ) -> Result<(), String> {
        let _pin = crate::fsutil::pin_target_readonly(root).map_err(|err| err.to_string())?;
        let read = std::fs::read_dir(root).map_err(|e| e.to_string())?;
        for entry in read {
            // The copy can be cancelled while its final diff reads both trees.
            if copy_cancelled() {
                return Err("migrate:cancelled".into());
            }
            let entry = entry.map_err(|e| format!("{}: {e}", rel.display()))?;
            let child_depth = depth + 1;
            if child_depth > crate::fsutil::PINNED_TREE_MAX_DEPTH {
                return Err(SOURCE_TOO_DEEP.into());
            }
            let child = entry.path();
            let child_rel = rel.join(entry.file_name());
            let metadata = std::fs::symlink_metadata(&child).map_err(|err| err.to_string())?;
            if meta_is_reparse(&metadata) || !(metadata.is_file() || metadata.is_dir()) {
                return Err(format!("migrate:copy_conflict: {}", child_rel.display()));
            }
            if out.len() >= COPY_FILE_CAP {
                return Err("migrate:copy inventory limit exceeded".into());
            }
            out.insert(
                child_rel.clone(),
                metadata.is_file().then_some(metadata.len()),
            );
            if metadata.is_dir() {
                walk(&child, &child_rel, child_depth, out)?;
            }
        }
        Ok(())
    }
    let mut ma = BTreeMap::new();
    let mut mb = BTreeMap::new();
    walk(a, Path::new(""), 0, &mut ma)?;
    walk(b, Path::new(""), 0, &mut mb)?;
    let mut diffs = Vec::new();
    let entries_equal = |left: &Path, right: &Path| {
        // Existing directories may still need their basic attributes synchronized.
        #[cfg(windows)]
        if allow_extra_in_b {
            return streams::open(left)
                .and_then(|a| streams::contents_equal(a, streams::open(right)?))
                .map_err(|err| err.to_string());
        }
        files_equal(left, right)
    };
    if !entries_equal(a, b)? {
        diffs.push("root directory streams or permissions".into());
    }
    for (k, va) in &ma {
        check_copy_active()?;
        match mb.get(k) {
            Some(vb) if vb == va => {
                if !entries_equal(&a.join(k), &b.join(k))? {
                    diffs.push(k.display().to_string());
                }
            }
            _ => diffs.push(k.display().to_string()),
        }
    }
    if !allow_extra_in_b {
        for key in mb.keys() {
            check_copy_active()?;
            if !ma.contains_key(key) {
                diffs.push(key.display().to_string());
            }
        }
    }
    Ok(diffs)
}

fn tree_diff(a: &Path, b: &Path) -> Result<Vec<String>, String> {
    compare_trees(a, b, false)
}

/// Phase 2: copy into the target, then prove per-file equality. Never
/// destructive; re-runnable; cancellable; admitted server-side like every
/// other phase — an IPC caller cannot aim the copier at arbitrary paths.
fn copy_phase(source: &str, target: &str) -> Result<MigrationCopyReport, String> {
    copy_phase_before_pin(source, target, || {}, free_kb_for_target)
}

fn copy_phase_before_pin(
    source: &str,
    target: &str,
    before_pin: impl FnOnce(),
    free_space: impl FnOnce(&Path) -> Option<i64>,
) -> Result<MigrationCopyReport, String> {
    let source = PathBuf::from(source.trim());
    let target = PathBuf::from(target.trim());
    // Serialized with the destructive phases: a cutover must not interleave
    // with a copy still filling the target.
    let _guard = crate::executor::wait_for_cleanup_lock(copy_cancelled)?.ok_or(CANCELLED)?;
    let roots = crate::triage::roots_from_env();
    let target_parent = target.parent().ok_or("target_parent_missing")?;
    let target_name = target.file_name().ok_or("target_parent_missing")?;
    let (receipt, rejections) = copy_admission(&source, &target, &roots);
    if copy_cancelled() {
        return Err(CANCELLED.into());
    }
    if !rejections.is_empty() {
        return Err(format!("admission refused: {}", rejections.join(",")));
    }
    let target_parent_pins =
        crate::fsutil::pin_local_scan_path(target_parent).map_err(|err| err.to_string())?;
    let parent = target_parent_pins.last().ok_or("target_parent_missing")?;
    before_pin();
    let _source_pins =
        crate::fsutil::pin_local_scan_path(&source).map_err(|err| err.to_string())?;
    #[cfg(windows)]
    {
        let root = _source_pins.last().ok_or("source_missing")?;
        if root
            .original_spelling(&source)
            .map_err(|e| e.to_string())?
            .is_some()
        {
            return Err("admission refused: source_short_name".into());
        }
        disjoint_copy_roots(&_source_pins, &target_parent_pins, None)?;
    }
    let resuming = receipt.is_some();
    let mut free_space = Some(free_space);
    let (target_pin, initial_estimate) = match crate::fsutil::open_local_child(parent, target_name)
    {
        Ok(pin) => {
            #[cfg(windows)]
            disjoint_copy_roots(&_source_pins, &target_parent_pins, Some(&pin))?;
            (pin, None)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            if resuming {
                return Err("migrate:copy_required".into());
            }
            let estimate = copy_space(&source, &target, false)?;
            check_copy_space(estimate.1, free_space.take().unwrap()(target_parent))?;
            if copy_cancelled() {
                return Err(CANCELLED.into());
            }
            if receipt::Receipt::for_copy(&source, &target)?.is_some() {
                return Err("target_migration_conflict".into());
            }
            check_copy_active()?;
            let pin = crate::fsutil::create_local_child_directory(parent, target_name)
                .map_err(|err| err.to_string())?;
            (pin, Some(estimate))
        }
        Err(err) => return Err(err.to_string()),
    };
    #[cfg(windows)]
    let mut created = initial_estimate
        .map(|_| target_pin.file_identity())
        .transpose()
        .map_err(|err| err.to_string())?;
    let result = (|| {
        let held = receipt::Receipt::new(&source, &target).map_err(|err| err.to_string())?;
        if let Some(previous) = receipt {
            if !previous.same_owner(&held) {
                return Err("migrate:copy_required".into());
            }
        } else if std::fs::read_dir(&target)
            .map_err(|err| err.to_string())?
            .next()
            .is_some()
        {
            return Err("admission refused: target_not_empty".into());
        }
        let (source_kb, required, _) = match initial_estimate {
            Some(estimate) => estimate,
            None => copy_space(&source, &target, resuming)?,
        };
        verify_existing_target(&source, &target)?;
        if let Some(free_space) = free_space {
            check_copy_space(required, free_space(&target))?;
        }
        // Resolve ownership under both directory pins, after the last
        // capacity query and before writing either a receipt or payload.
        // A new child created by this request has no legacy owner.
        check_copy_active()?;
        let ownership = if initial_estimate.is_some() {
            None
        } else {
            held.copy_owner(&target)?
        };
        let mut receipt = match (resuming, ownership) {
            (true, Some(verified)) => verified,
            (true, None) => return Err("migrate:copy_required".into()),
            (false, Some(_)) => return Err("target_migration_conflict".into()),
            (false, None) => held,
        };
        check_copy_active()?;
        if !resuming {
            if std::fs::read_dir(&target)
                .map_err(|err| err.to_string())?
                .next()
                .is_some()
            {
                return Err("admission refused: target_not_empty".into());
            }
            receipt.save(&target).map_err(|err| err.to_string())?;
            #[cfg(windows)]
            {
                created = None;
            }
        }
        let mut state = CopyState::default();
        copy_tree(&source, &target, "", 0, &mut state)?;
        if state.capped {
            return Err(format!(
                "copy stopped at the file cap ({}); rerun to continue",
                COPY_FILE_CAP
            ));
        }
        let diffs = tree_diff(&source, &target)?;
        if !diffs.is_empty() {
            return Err(format!(
                "copy diff failed; {} file(s) differ; cutover is refused: {}",
                diffs.len(),
                diffs.iter().take(5).cloned().collect::<Vec<_>>().join("; ")
            ));
        }
        if copy_cancelled() {
            return Err(CANCELLED.into());
        }
        receipt.complete = true;
        receipt.save(&target).map_err(|err| err.to_string())?;
        ledger(
            &source.to_string_lossy(),
            &target.to_string_lossy(),
            "copy",
            &format!("files={}", state.files),
        );
        Ok(MigrationCopyReport {
            files: state.files,
            source_kb: i64::try_from(source_kb).unwrap_or(i64::MAX),
            files_capped: state.capped,
            reparse_skipped: state.reparse,
        })
    })();
    drop(target_pin);
    #[cfg(windows)]
    if let Some(identity) = created {
        let _ = crate::fsutil::remove_created_empty_child(parent, target_name, identity);
    }
    result
}

fn verify_existing_target(source: &Path, target: &Path) -> Result<(), String> {
    let diffs = compare_trees(target, source, true)?;
    if diffs.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "migrate:copy_conflict: {}",
            diffs.into_iter().take(10).collect::<Vec<_>>().join(", ")
        ))
    }
}

#[cfg(windows)]
const JUNCTION_ARGS: [&str; 6] = ["/d", "/e:on", "/v:off", "/c", "mklink", "/J"];

#[cfg(windows)]
fn make_junction(link: &Path, target: &Path) -> Result<(), String> {
    // Keep the built-in command independent of the user's shell configuration.
    // mklink treats a trailing forward slash as part of a switch. The
    // admitted paths both name directories below a drive root.
    let link = link.to_str().ok_or("invalid junction path")?;
    let target = target.to_str().ok_or("invalid junction target")?;
    let status = std::process::Command::new(crate::regops::sys_tool("cmd.exe"))
        .args(JUNCTION_ARGS)
        .arg(link.trim_end_matches(['\\', '/']))
        .arg(target.trim_end_matches(['\\', '/']))
        .output()
        .map_err(|e| e.to_string())?;
    if status.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&status.stderr).trim().to_string())
    }
}

/// Write-through probe: a byte written through the junction must be readable
/// at the junction target, then be cleaned up again.
#[cfg(windows)]
fn write_through_probe(junction: &Path, target: &Path) -> Result<(), String> {
    write_through_probe_with(junction, target, |_| {})
}

#[cfg(windows)]
fn write_through_probe_with(
    junction: &Path,
    target: &Path,
    after_write: impl FnOnce(&Path),
) -> Result<(), String> {
    use std::io::{Read, Write};
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{
        DELETE, FILE_FLAG_DELETE_ON_CLOSE, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    let payload = b"remova junction probe";
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let sharing = FILE_SHARE_DELETE.0 | FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0;
    let mut created = None;
    for attempt in 0..8u32 {
        let candidate = format!(
            "remova_probe_{nanos}_{}_{}.tmp",
            std::process::id(),
            attempt
        );
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .access_mode(FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0 | DELETE.0)
            .share_mode(sharing)
            .create_new(true)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0)
            .open(junction.join(&candidate))
        {
            Ok(file) => {
                created = Some((candidate, file));
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(format!("probe create: {error}")),
        }
    }
    let (name, mut file) = created.ok_or("probe could not find a free file name")?;
    file.write_all(payload)
        .map_err(|error| format!("probe write: {error}"))?;
    file.flush()
        .map_err(|error| format!("probe flush: {error}"))?;
    after_write(&junction.join(&name));
    let mut got = Vec::new();
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(sharing)
        .open(target.join(&name))
        .and_then(|mut source| source.read_to_end(&mut got))
        .map_err(|error| format!("probe read at target: {error}"))?;
    if got != payload {
        return Err("probe content mismatch".into());
    }
    Ok(())
}

/// Phase 3: inside the destructive transaction lock — top-up copy, rename the
/// source to `.bak`, create the junction, probe write-through; any failure
/// renames `.bak` back.
#[cfg(windows)]
pub fn cutover(source: &str, target: &str) -> MigrationCutoverReport {
    cutover_with(source, target, || {})
}

#[cfg(windows)]
fn cutover_with(source: &str, target: &str, after_rename: impl FnOnce()) -> MigrationCutoverReport {
    cutover_with_junction(source, target, after_rename, make_junction, || {})
}

#[cfg(windows)]
fn cutover_with_junction(
    source: &str,
    target: &str,
    after_rename: impl FnOnce(),
    create_junction: impl FnOnce(&Path, &Path) -> Result<(), String>,
    before_top_up_pin: impl FnOnce(),
) -> MigrationCutoverReport {
    cutover_with_probe(
        source,
        target,
        after_rename,
        create_junction,
        before_top_up_pin,
        write_through_probe,
    )
}

#[cfg(windows)]
fn cutover_with_probe(
    source: &str,
    target: &str,
    after_rename: impl FnOnce(),
    create_junction: impl FnOnce(&Path, &Path) -> Result<(), String>,
    before_top_up_pin: impl FnOnce(),
    probe_link: impl FnOnce(&Path, &Path) -> Result<(), String>,
) -> MigrationCutoverReport {
    let _guard = match crate::executor::cleanup_lock() {
        Ok(lock) => lock,
        Err(reason) => {
            return MigrationCutoverReport {
                ok: false,
                junction: source.into(),
                backup: String::new(),
                rolled_back: false,
                error: Some(reason.into()),
            }
        }
    };
    crate::executor::begin_cleanup_control();
    if crate::executor::reboot::any_pending() {
        return MigrationCutoverReport {
            ok: false,
            junction: source.into(),
            backup: String::new(),
            rolled_back: false,
            error: Some(crate::executor::reboot::PENDING_MESSAGE.into()),
        };
    }
    let source_path = PathBuf::from(source.trim());
    let target_path = PathBuf::from(target.trim());
    let roots = crate::triage::roots_from_env();
    if !receipt::Receipt::load(&source_path, &target_path).is_some_and(|receipt| receipt.complete) {
        return MigrationCutoverReport {
            ok: false,
            junction: source.into(),
            backup: String::new(),
            rolled_back: false,
            error: Some("migrate:copy_required".into()),
        };
    }
    let libraries = crate::safety::libraries::Guard::new();
    let rejections = check_admission(&source_path, &target_path, &roots, true);
    if !rejections.is_empty() {
        return MigrationCutoverReport {
            ok: false,
            junction: source.into(),
            backup: String::new(),
            rolled_back: false,
            error: Some(format!("admission refused: {}", rejections.join(","))),
        };
    }
    before_top_up_pin();
    let verified = (|| -> std::io::Result<_> {
        let mut source_pins = crate::fsutil::pin_local_scan_path(&source_path)?;
        let source_id = source_pins
            .last()
            .ok_or_else(|| std::io::Error::other("missing source root"))?
            .file_identity()?;
        let target = junction::Target::open(&target_path)?;
        if !receipt::Receipt::load(&source_path, target.path())
            .is_some_and(|receipt| receipt.complete)
        {
            return Err(std::io::Error::other("migrate:copy_required"));
        }
        // Top up new files only after both recorded directory objects are held.
        let (_, required, _) =
            copy_space(&source_path, target.path(), true).map_err(std::io::Error::other)?;
        verify_existing_target(&source_path, target.path()).map_err(std::io::Error::other)?;
        check_copy_space(required, free_kb_for_target(target.path()))
            .map_err(std::io::Error::other)?;
        receipt::Receipt::check_scope(&source_path, target.path())
            .map_err(std::io::Error::other)?;
        copy_tree(
            &source_path,
            target.path(),
            "",
            0,
            &mut CopyState::default(),
        )
        .map_err(std::io::Error::other)?;
        // Exchange just the source root pin for a rename-capable snapshot.
        // Keep its parents and the target pinned throughout the exchange.
        drop(source_pins.pop());
        let snapshot = crate::fsutil::PinnedLocalDeleteTree::with_rename_security(
            &source_path,
            COPY_FILE_CAP + 1,
        )?;
        if snapshot.root_pin().file_identity()? != source_id {
            return Err(std::io::Error::other("migrate:copy_required"));
        }
        let pins = target.verify_copy(&snapshot, true)?;
        Ok((target, pins, snapshot))
    })();
    let (held_target, _target_contents, mut snapshot) = match verified {
        Ok(verified) => verified,
        Err(e) => {
            return MigrationCutoverReport {
                ok: false,
                junction: source.into(),
                backup: String::new(),
                rolled_back: false,
                error: Some(cutover_verification_error(e)),
            }
        }
    };
    let backup = backup_path(&source_path);
    let mut report = MigrationCutoverReport {
        ok: false,
        junction: source_path.to_string_lossy().into_owned(),
        backup: backup.to_string_lossy().into_owned(),
        rolled_back: false,
        error: None,
    };
    let identities = match snapshot.relative_identities() {
        Ok(identities) => identities,
        Err(err) => {
            report.error = Some(cutover_verification_error(err));
            return report;
        }
    };
    let transition = snapshot.root_pin().file_identity().and_then(|source_id| {
        receipt::Receipt::check_scope(&source_path, held_target.path())
            .map_err(std::io::Error::other)?;
        receipt::Receipt::prepare_transition(
            &source_path,
            held_target.path(),
            source_id,
            held_target.receipt_id()?,
            receipt::Transition::Cutover,
        )
    });
    let transition = match transition {
        Ok(transition) => transition,
        Err(e) => {
            report.error = Some(format!("migrate:transition_receipt_failed: {e}"));
            return report;
        }
    };
    snapshot.release_children_for_rename();
    let source_root = snapshot.root_pin();
    if let Err((_, reason)) =
        rollback::check_library_scope(&libraries, &source_path, &backup, &target_path)
    {
        report.error = Some(reason);
        return report;
    }
    if let Err(e) = finishing::rename_to_sibling(source_root, &source_path, &backup) {
        report.error = Some(format!(
            "rename failed (a handle may be open, including your terminal's working directory): {e}"
        ));
        ledger(source, target, "cutover", "rename_failed");
        return report;
    }
    after_rename();
    let publish = rollback::verify_renamed_archive(&snapshot, &backup, &held_target, &identities)
        .map_err(|e| format!("migrate:copy_conflict: {e}"))
        .and_then(|held_archive| {
            create_junction(&source_path, &target_path)
                .map_err(|e| format!("junction creation failed: {e}"))?;
            Ok(held_archive)
        });
    let held_archive = match publish {
        Ok(held_archive) => held_archive,
        Err(e) => {
            report.error = Some(e);
            match finishing::rename_to_sibling(source_root, &backup, &source_path) {
                Ok(()) => {
                    report.rolled_back = true;
                    let _ = transition.complete_transition(held_target.path());
                }
                Err(e2) => {
                    report.error = Some(format!(
                        "{}; ROLLBACK FAILED: {e2}",
                        report.error.unwrap_or_default()
                    ))
                }
            }
            ledger(
                source,
                target,
                "cutover",
                if report.rolled_back {
                    "rolled_back"
                } else {
                    "rollback_failed"
                },
            );
            return report;
        }
    };
    let junction = junction::Junction::open(&source_path, true);
    let probe = junction
        .as_ref()
        .map_err(ToString::to_string)
        .and_then(|junction| {
            let _linked = junction
                .verify_target(&held_target)
                .map_err(|err| err.to_string())?;
            rollback::check_library_scope(&libraries, &source_path, &backup, &target_path)
                .map_err(|(_, message)| message)?;
            probe_link(&source_path, &target_path)?;
            rollback::check_library_scope(&libraries, &source_path, &backup, &target_path)
                .map_err(|(_, message)| message)?;
            junction
                .verify_target(&held_target)
                .map_err(|err| err.to_string())?;
            Ok(())
        });
    if let Err(e) = probe {
        drop(held_archive);
        report.error = Some(format!("write-through probe failed: {e}"));
        let removal = junction
            .map_err(|err| ("junction_refused", err.to_string()))
            .and_then(|link| {
                rollback::unlink_junction(link, &libraries, &source_path, &backup, &held_target)
            });
        if let Err((reason, message)) = removal {
            report.error = Some(if reason == "verification_refused" {
                message
            } else {
                "admission refused: migration_junction_unverified".to_owned()
            });
            ledger(source, target, "cutover", "rollback_failed");
            return report;
        }
        let restored = finishing::rename_to_sibling(source_root, &backup, &source_path);
        match restored {
            Ok(()) => {
                report.rolled_back = true;
                let _ = transition.complete_transition(held_target.path());
            }
            Err(e2) => {
                report.error = Some(format!(
                    "{}; ROLLBACK FAILED: {e2}",
                    report.error.unwrap_or_default()
                ))
            }
        }
        let outcome = if report.rolled_back {
            "probe_failed_rolled_back"
        } else {
            "rollback_failed"
        };
        ledger(source, target, "cutover", outcome);
        return report;
    }
    match transition.complete_transition(held_target.path()) {
        Ok(()) => {
            report.ok = true;
            ledger(source, target, "cutover", "ok");
        }
        Err(e) => {
            report.error = Some(format!("migrate:transition_receipt_failed: {e}"));
            ledger(source, target, "cutover", "receipt_failed");
        }
    }
    report
}

#[cfg(windows)]
fn cutover_verification_error(error: std::io::Error) -> String {
    let reason = error.to_string();
    if matches!(
        reason.as_str(),
        "target_publication_unsupported"
            | "source_directory_streams_unsupported"
            | "source_child_reparse"
            | "source_efs_unsupported"
            | "target_efs_unsupported"
            | "target_not_enough_space"
            | "target_space_unknown"
            | "migration_compressed_unsupported"
            | "migration_case_sensitive_unsupported"
            | "migration_directory_mode_unavailable"
    ) || reason.starts_with("migrate:")
    {
        return reason;
    }
    format!("pre-rename verification failed: {reason}")
}

#[cfg(not(windows))]
pub fn cutover(source: &str, _: &str) -> MigrationCutoverReport {
    MigrationCutoverReport {
        ok: false,
        junction: source.into(),
        backup: String::new(),
        rolled_back: false,
        error: Some("directory migration requires Windows".into()),
    }
}

/// Phase 4: verify every backed-up entry against a held target counterpart.
/// then drop the `.bak`. Requires the user's explicit confirmation flag — the
/// deletion of the last copy.
pub fn finish(
    source: &str,
    target: &str,
    confirmed: bool,
) -> Result<MigrationFinishReport, String> {
    if !confirmed {
        return Err("finish deletes the backup and needs explicit confirmation".into());
    }
    // Destructive (drops the .bak): same exclusive lock as cutover so finish,
    // rollback and cleanup cannot interleave on the same session.
    let _guard = crate::executor::cleanup_lock()?;
    crate::executor::begin_cleanup_control();
    // Fails closed like every other destructive entry: with a pending reboot
    // (1641) the machine must not delete anything.
    if crate::executor::reboot::any_pending() {
        return Err(crate::executor::reboot::PENDING_MESSAGE.to_string());
    }
    let source_path = PathBuf::from(source.trim());
    let target_path = PathBuf::from(target.trim());
    let backup = backup_path(&source_path);
    let pending = pending_path(&source_path);
    let locations = migration_location_rejections(&[
        ("source", &source_path),
        ("target", &target_path),
        ("backup", &backup),
    ]);
    if !locations.is_empty() {
        return Err(format!("admission refused: {}", locations.join(",")));
    }
    // The junction must be in place AND point at the stated target before the
    // backup may be dropped — the shape check rollback applies, because finish
    // is strictly more destructive.
    if junction_target(&source_path, &target_path).is_err() {
        return Err(
            "migration is not in the cutover state (junction missing or pointing elsewhere)".into(),
        );
    }
    let staged = match state_of(&source_path, &target_path) {
        MigrationState::CutOver => false,
        MigrationState::CleanupPending => true,
        other => {
            return Err(format!(
                "migration is not in the cutover state (current: {other:?})"
            ));
        }
    };
    // Re-check every path the destructive part will touch, inside the lock.
    let refused = check_destructive(
        &source_path,
        &target_path,
        if staged { &pending } else { &backup },
    );
    if !refused.is_empty() {
        return Err(format!("refusing to finish: {}", refused.join(",")));
    }
    finish_backup(&source_path, &backup, &pending, &target_path, staged).inspect_err(|err| {
        let outcome = if err.starts_with("migrate:cleanup_pending:") {
            "cleanup_pending"
        } else {
            "verification_refused"
        };
        ledger(source, target, "finish", outcome);
    })?;
    let report = MigrationFinishReport {
        notice_paths: notice_paths(&source_path, &target_path),
        removed_bak: true,
        missing_in_target: Vec::new(),
    };
    ledger(source, target, "finish", "ok");
    Ok(report)
}

#[cfg(windows)]
use finishing::finish as finish_backup;

#[cfg(not(windows))]
fn finish_backup(_: &Path, _: &Path, _: &Path, _: &Path, _: bool) -> Result<(), String> {
    Err("directory migration requires Windows".into())
}

#[cfg(windows)]
use rollback::switch as rollback_backup;

#[cfg(not(windows))]
fn rollback_backup(
    _: &Path,
    _: &Path,
    _: &Path,
    _: impl FnOnce(),
    _: impl FnOnce(),
) -> Result<(), (&'static str, String)> {
    Err(("unsupported", "directory migration requires Windows".into()))
}

/// Undo a completed cutover: remove the junction (only a reparse point
/// pointing at the target qualifies) and rename the backup back.
pub fn rollback(source: &str, target: &str) -> MigrationRollbackReport {
    rollback_with(source, target, || {})
}

fn rollback_with(
    source: &str,
    target: &str,
    after_verification: impl FnOnce(),
) -> MigrationRollbackReport {
    rollback_transaction(source, target, false, after_verification, || {})
}

pub fn recover(source: &str, target: &str) -> MigrationRollbackReport {
    rollback_transaction(source, target, true, || {}, || {})
}

fn rollback_transaction(
    source: &str,
    target: &str,
    recovery: bool,
    after_verification: impl FnOnce(),
    after_unlink: impl FnOnce(),
) -> MigrationRollbackReport {
    // Exclusive like cutover/finish: removing the junction and renaming the
    // backup back must not interleave with another destructive entry.
    let _guard = match crate::executor::cleanup_lock() {
        Ok(lock) => lock,
        Err(reason) => {
            return MigrationRollbackReport {
                notice_paths: None,
                ok: false,
                recovery: None,
                message: Some(reason.into()),
            }
        }
    };
    crate::executor::begin_cleanup_control();
    // Fails closed like every other destructive entry: with a pending reboot
    // (1641) the machine must not move or delete anything.
    if crate::executor::reboot::any_pending() {
        return MigrationRollbackReport {
            notice_paths: None,
            ok: false,
            recovery: None,
            message: Some(crate::executor::reboot::PENDING_MESSAGE.to_string()),
        };
    }
    let source_path = PathBuf::from(source.trim());
    let target_path = PathBuf::from(target.trim());
    let backup = backup_path(&source_path);
    let locations = migration_location_rejections(&[
        ("source", &source_path),
        ("target", &target_path),
        ("backup", &backup),
    ]);
    if !locations.is_empty() {
        return MigrationRollbackReport {
            notice_paths: None,
            ok: false,
            recovery: None,
            message: Some(format!("admission refused: {}", locations.join(","))),
        };
    }
    if recovery {
        #[cfg(windows)]
        if state_of(&source_path, &target_path) == MigrationState::RecoveryPending
            && check_destructive(&source_path, &target_path, &backup).is_empty()
        {
            let result = rollback::recover_interrupted(&source_path, &backup, &target_path);
            return rollback_result(source, target, "recover", result);
        }
        return MigrationRollbackReport {
            notice_paths: None,
            ok: false,
            recovery: None,
            message: Some("migrate:recovery_refused".into()),
        };
    }
    if !is_reparse(&source_path) {
        return MigrationRollbackReport {
            notice_paths: None,
            ok: false,
            recovery: None,
            message: Some("source is not a junction; nothing to roll back".into()),
        };
    }
    if junction_target(&source_path, &target_path).is_err() {
        return MigrationRollbackReport {
            notice_paths: None,
            ok: false,
            recovery: None,
            message: Some("junction does not point at the stated target; refusing".into()),
        };
    }
    if !backup.exists() {
        if state_of(&source_path, &target_path) == MigrationState::CleanupPending {
            return MigrationRollbackReport {
                notice_paths: None,
                ok: false,
                recovery: None,
                message: Some("finish committed the old copy for removal; the live target remains available and finish cleanup can be retried".into()),
            };
        }
        return MigrationRollbackReport {
            notice_paths: None,
            ok: false,
            recovery: None,
            message: Some("backup directory is missing; cannot restore".into()),
        };
    }
    // Re-check every path the destructive part will touch, inside the lock:
    // protected trees, ancestor reparse points, a plain backup directory.
    let refused = check_destructive(&source_path, &target_path, &backup);
    if !refused.is_empty() {
        return MigrationRollbackReport {
            notice_paths: None,
            ok: false,
            recovery: None,
            message: Some(format!("refusing to roll back: {}", refused.join(","))),
        };
    }
    let result = rollback_backup(
        &source_path,
        &backup,
        &target_path,
        after_verification,
        after_unlink,
    );
    rollback_result(source, target, "rollback", result)
}

fn rollback_result(
    source: &str,
    target: &str,
    action: &str,
    result: Result<(), (&'static str, String)>,
) -> MigrationRollbackReport {
    match result {
        Ok(()) => {
            ledger(source, target, action, "ok");
            MigrationRollbackReport {
                notice_paths: notice_paths(Path::new(source.trim()), Path::new(target.trim())),
                ok: true,
                recovery: None,
                message: None,
            }
        }
        Err((outcome, message)) => {
            ledger(source, target, action, outcome);
            MigrationRollbackReport {
                notice_paths: if matches!(outcome, "junction_restored" | "junction_restore_failed")
                {
                    notice_paths(Path::new(source.trim()), Path::new(target.trim()))
                } else {
                    None
                },
                ok: false,
                recovery: matches!(outcome, "junction_restored" | "junction_restore_failed").then(
                    || MigrationRecovery {
                        restored: outcome == "junction_restored",
                        backup: backup_path(Path::new(source.trim()))
                            .to_string_lossy()
                            .into_owned(),
                        target: target.trim().to_owned(),
                    },
                ),
                message: Some(message),
            }
        }
    }
}

// When a directory is the source, check its name and metadata on the
// same handle, including the junction itself after cutover.
fn inspect_entry(
    path: &Path,
    source: bool,
) -> std::io::Result<(Option<std::fs::Metadata>, Option<PathBuf>)> {
    #[cfg(windows)]
    let entry = crate::fsutil::open_local_scan_leaf(path, 0x80, 1).and_then(|(_parents, pin)| {
        let metadata = crate::fsutil::pin_metadata(&pin)?;
        let original = if source {
            pin.original_spelling(path)?
        } else {
            None
        };
        Ok((Some(metadata), original))
    });
    #[cfg(not(windows))]
    let entry = {
        let _ = source;
        std::fs::symlink_metadata(path).map(|md| (Some(md), None))
    };
    match entry {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok((None, None)),
        other => other,
    }
}

fn metadata_or_absent(path: &Path) -> std::io::Result<Option<std::fs::Metadata>> {
    inspect_entry(path, false).map(|(metadata, _)| metadata)
}

/// A suggested source spelling is for review, never an actionable phase.
/// Existing states keep their original string representation.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum MigrationStatus {
    State(MigrationState),
    RetainedCopy { source_restored: bool },
    ReviewSource { original_source: String },
    Refused { reason: &'static str },
}

pub fn status(source: &Path, target: &Path) -> MigrationStatus {
    let mut copy = None;
    let status = status_from(source, target, receipt::Lookup::Live, &mut copy);
    // Only the UI consumes reminder metadata. The state and hint must refer
    // to the same receipt, including during historical-directory lookups.
    #[cfg(windows)]
    if let Some(saved) = copy {
        match receipt::copy_display(&saved, target) {
            Some(false) => {}
            hint => {
                return MigrationStatus::RetainedCopy {
                    source_restored: hint == Some(true),
                }
            }
        }
    }
    status
}

pub fn state_of(source: &Path, target: &Path) -> MigrationState {
    state_from(source, target, receipt::Lookup::Live)
}

fn state_from(source: &Path, target: &Path, receipts: receipt::Lookup<'_>) -> MigrationState {
    match status_from(source, target, receipts, &mut None) {
        MigrationStatus::State(state) => state,
        MigrationStatus::RetainedCopy { .. } => MigrationState::Copied,
        MigrationStatus::ReviewSource { .. } | MigrationStatus::Refused { .. } => {
            MigrationState::Inconsistent
        }
    }
}

fn status_from(
    source: &Path,
    target: &Path,
    receipts: receipt::Lookup<'_>,
    copy: &mut Option<receipt::Receipt>,
) -> MigrationStatus {
    let src = match inspect_entry(source, true) {
        Ok((_, Some(original))) => {
            return MigrationStatus::ReviewSource {
                original_source: original.to_string_lossy().into_owned(),
            }
        }
        Ok((metadata, None)) => metadata,
        Err(_) => return MigrationStatus::State(MigrationState::Inconsistent),
    };
    if let Err(reason) = receipt::Receipt::check_record_location(source, target) {
        return MigrationStatus::Refused { reason };
    }
    MigrationStatus::State(derive_state(source, target, receipts, src, copy))
}

fn derive_state(
    source: &Path,
    target: &Path,
    receipts: receipt::Lookup<'_>,
    src: Option<std::fs::Metadata>,
    copy: &mut Option<receipt::Receipt>,
) -> MigrationState {
    let backup = backup_path(source);
    let pending = pending_path(source);
    let (Ok(tgt), Ok(bak), Ok(queued)) = (
        metadata_or_absent(target),
        metadata_or_absent(&backup),
        metadata_or_absent(&pending),
    ) else {
        return MigrationState::Inconsistent;
    };
    if src
        .as_ref()
        .is_some_and(|metadata| !meta_is_directory(metadata))
        || [&tgt, &bak, &queued]
            .into_iter()
            .flatten()
            .any(|metadata| !metadata.is_dir() || meta_is_reparse(metadata))
    {
        return MigrationState::Inconsistent;
    }
    let src_reparse = src.as_ref().is_some_and(meta_is_reparse);
    let src_plain = src.is_some() && !src_reparse;
    let linked_target = if tgt.is_some() && src_reparse {
        junction_target(source, target).ok()
    } else {
        None
    };
    let target_matches = linked_target.is_some();
    if src_reparse
        && (!target_matches
            || (matches!(receipts, receipt::Lookup::Live)
                && receipt::Receipt::check_scope(source, target).is_err()))
    {
        return MigrationState::Inconsistent;
    }
    if queued.is_some() {
        let matches_receipt = linked_target.is_some_and(|(linked, target_id)| {
            crate::fsutil::local_directory_id(&pending).is_ok_and(|backup_id| {
                receipts.matches_cleanup(source, [&linked, target], backup_id, target_id)
            })
        });
        if bak.is_none() && matches_receipt {
            return MigrationState::CleanupPending;
        }
        return MigrationState::Inconsistent;
    }
    #[cfg(windows)]
    if src.is_none() && bak.is_some() && tgt.is_some() {
        let matches = crate::fsutil::local_directory_id(&backup)
            .and_then(|backup_id| {
                let target_id = crate::fsutil::local_directory_id(target)?;
                Ok(receipts
                    .interrupted(source, target, backup_id, target_id)
                    .is_some())
            })
            .unwrap_or(false);
        if matches {
            // Listing describes the selected record only. Re-enumerating
            // the account here would scan every receipt once for each row.
            // Only live status and execution can authorize a recovery.
            let rejected = match receipts {
                receipt::Lookup::Listed(_) => check_recovery_paths(source, target, &backup),
                receipt::Lookup::Live => check_destructive(source, target, &backup),
            };
            if rejected.is_empty() {
                return MigrationState::RecoveryPending;
            }
        }
    }
    if let (None, Some((linked, target_id))) = (&bak, &linked_target) {
        let misplaced = source.with_file_name(".bak");
        match metadata_or_absent(&misplaced) {
            Ok(Some(metadata)) if meta_is_directory(&metadata) && !meta_is_reparse(&metadata) => {
                let confirmed_unrelated =
                    crate::fsutil::local_directory_id(&misplaced).is_ok_and(|id| {
                        receipts.finished_with_other_backup(
                            source,
                            [linked, target],
                            *target_id,
                            id,
                        )
                    });
                if !confirmed_unrelated {
                    // A legacy rollback copy may survive after its receipt becomes unavailable.
                    return MigrationState::Inconsistent;
                }
            }
            Err(_) => return MigrationState::Inconsistent,
            _ => {}
        }
    }
    match (src_plain, target_matches, bak.is_some(), tgt.is_some()) {
        (false, false, false, false) => MigrationState::Absent,
        // Plain source, no target yet (or rolled back with the target gone).
        (true, _, false, false) => MigrationState::Idle,
        (true, _, false, true) => match receipts.load(source, target) {
            Some(receipt) if receipt.complete => {
                *copy = Some(receipt);
                MigrationState::Copied
            }
            Some(_) => MigrationState::CopyPending,
            None => MigrationState::Idle,
        },
        (false, true, true, true) => MigrationState::CutOver,
        (false, true, false, true) => MigrationState::Finished,
        _ => MigrationState::Inconsistent,
    }
}

#[cfg(test)]
thread_local! {
    static TEST_LEDGER: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Best-effort ledger, with an in-memory recorder during tests.
fn ledger(source: &str, target: &str, phase: &str, outcome: &str) {
    #[cfg(test)]
    {
        let _ = (source, target);
        TEST_LEDGER.with_borrow_mut(|rows| rows.push((phase.into(), outcome.into())));
    }
    #[cfg(not(test))]
    {
        let root = program_data_root();
        let dir = root.join("migrations");
        if std::fs::create_dir_all(&dir).is_err() {
            eprintln!("migration ledger: could not create {}", dir.display());
            return;
        }
        // serde_json builds the line: hand-rolled escaping only covered
        // backslashes, so a quote or newline in an IPC string broke the row.
        let line = {
            let record = serde_json::json!({
                "ts": std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0),
                "source": source,
                "target": target,
                "phase": phase,
                "outcome": outcome,
            });
            format!("{record}\n")
        };
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("ledger.jsonl"))
        {
            let _ = std::io::Write::write_all(&mut f, line.as_bytes());
        } else {
            eprintln!("migration ledger: append failed for phase {phase}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn trailing_separators_keep_the_backup_beside_the_source() {
        let fixture = crate::test_support::TempDir::new("migration_trailing_separator");
        for (name, separator, roll_back) in [("first", '\\', true), ("second", '/', false)] {
            let source = fixture.subdir(name);
            let target = fixture.join(format!("{name}-target"));
            let entered = format!("{}{separator}", source.display());
            let destination = target.to_str().unwrap();
            let copy_destination = format!("{destination}{separator}");
            let archive = fixture.join(format!("{name}.bak"));
            std::fs::write(source.join("data"), b"fixture").unwrap();

            assert!(plan(&entered, destination).ok);
            copy_phase(&entered, &copy_destination).unwrap();
            assert_eq!(
                state_of(Path::new(&entered), &target),
                MigrationState::Copied
            );
            let report = cutover(&entered, destination);
            assert!(report.ok, "{report:?}");
            assert_eq!(Path::new(&report.backup), archive);
            assert_eq!(std::fs::read(archive.join("data")).unwrap(), b"fixture");
            assert!(!fixture.join(".bak").exists());
            assert_eq!(state_of(&source, &target), MigrationState::CutOver);

            if roll_back {
                assert!(rollback(&entered, destination).ok);
                assert!(!is_reparse(&source));
            } else {
                assert!(finish(&entered, destination, true).unwrap().removed_bak);
                assert_eq!(state_of(&source, &target), MigrationState::Finished);
            }
            assert!(!archive.exists());
            assert_eq!(std::fs::read(source.join("data")).unwrap(), b"fixture");
            assert_eq!(std::fs::read(target.join("data")).unwrap(), b"fixture");
        }
    }

    #[cfg(windows)]
    #[test]
    fn copy_with_a_legacy_forward_slash_receipt_can_continue() {
        let fixture = crate::test_support::TempDir::new("migration_legacy_slash");
        let source = fixture.subdir("source");
        let target = fixture.join("target");
        let from = source.to_str().unwrap();
        let to = target.to_str().unwrap();
        std::fs::write(source.join("data"), b"fixture").unwrap();
        copy_phase(from, to).unwrap();

        let key = lower(&target);
        let receipts = fixture.join("receipts");
        let filename = |key: &str| format!("{}.json", crate::path_seal::map_digest(key.as_bytes()));
        let current = std::fs::read_dir(&receipts)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let mut receipt: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&current).unwrap()).unwrap();
        std::fs::remove_file(current).unwrap();
        let legacy_key = format!("{}//", key.replace('\\', "/"));
        receipt["target"] = serde_json::Value::String(legacy_key.clone());
        let legacy = receipts.join(filename(&legacy_key));
        std::fs::write(&legacy, serde_json::to_vec(&receipt).unwrap()).unwrap();
        let valid = receipt.clone();
        receipt["target"] = serde_json::Value::String(key);
        receipt["target_id"] = serde_json::json!([0, 0]);
        std::fs::write(
            receipts.join(filename(to)),
            serde_json::to_vec(&receipt).unwrap(),
        )
        .unwrap();

        assert_eq!(state_of(&source, &target), MigrationState::Copied);
        receipt["target"] = serde_json::Value::String(legacy_key);
        std::fs::write(&legacy, serde_json::to_vec(&receipt).unwrap()).unwrap();
        assert_eq!(state_of(&source, &target), MigrationState::Idle);
        assert!(copy_phase(from, to).is_err());
        assert!(!cutover(from, to).ok);
        assert_eq!(std::fs::read(target.join("data")).unwrap(), b"fixture");

        std::fs::write(&legacy, serde_json::to_vec(&valid).unwrap()).unwrap();
        let alias = to.to_lowercase().replace('\\', "/");
        copy_phase(from, &alias).unwrap();
        let mut stale = valid;
        stale["complete"] = serde_json::Value::Bool(false);
        std::fs::write(&legacy, serde_json::to_vec(&stale).unwrap()).unwrap();
        assert_eq!(state_of(&source, &target), MigrationState::Copied);
        assert!(cutover(from, to).ok);
        assert!(rollback(from, to).ok);
        assert_eq!(std::fs::read(source.join("data")).unwrap(), b"fixture");
    }

    #[cfg(windows)]
    #[test]
    fn a_misplaced_backup_with_a_matching_copy_receipt_is_preserved() {
        let fixture = crate::test_support::TempDir::new("migration_misplaced_archive");
        let source = fixture.subdir("source");
        let target = fixture.join("target");
        let misplaced = fixture.join(".bak");
        let from = source.to_str().unwrap();
        let to = target.to_str().unwrap();
        std::fs::write(source.join("data"), b"fixture").unwrap();
        copy_phase(from, to).unwrap();
        std::fs::rename(&source, &misplaced).unwrap();
        mkjunction(&source, &target);

        assert_eq!(state_of(&source, &target), MigrationState::Inconsistent);
        assert!(!rollback(from, to).ok);
        assert!(finish(from, to, true).is_err());
        assert_eq!(std::fs::read(misplaced.join("data")).unwrap(), b"fixture");
        assert_eq!(std::fs::read(source.join("data")).unwrap(), b"fixture");

        std::fs::rename(fixture.join("receipts"), fixture.join("offline-receipts")).unwrap();
        assert_eq!(state_of(&source, &target), MigrationState::Inconsistent);
        assert!(!rollback(from, to).ok);
        assert!(finish(from, to, true).is_err());
        assert_eq!(std::fs::read(misplaced.join("data")).unwrap(), b"fixture");
    }

    #[test]
    fn migration_state_wire_matches_frontend_fixture() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../src/__tests__/fixtures/migration-state-wire.json"
        ))
        .unwrap();
        let states = [
            MigrationState::Absent,
            MigrationState::Idle,
            MigrationState::CopyPending,
            MigrationState::Copied,
            MigrationState::CutOver,
            MigrationState::Finished,
            MigrationState::Inconsistent,
            MigrationState::CleanupPending,
            MigrationState::RecoveryPending,
        ];
        assert_eq!(serde_json::to_value(states).unwrap(), fixture["states"]);
        assert_eq!(
            serde_json::to_value(MigrationStatus::ReviewSource {
                original_source: r"C:\Original  folder".into()
            })
            .unwrap(),
            fixture["short_source"]
        );
        for phase in states {
            assert_eq!(
                serde_json::to_value(MigrationStatus::State(phase)).unwrap(),
                serde_json::to_value(phase).unwrap()
            );
        }
        for state in states {
            let wire = serde_json::to_string(&state).unwrap();
            assert_eq!(
                serde_json::from_str::<MigrationState>(&wire).unwrap(),
                state
            );
        }
        assert_eq!(
            serde_json::from_value::<MigrationState>(fixture["legacy_cutover"].clone()).unwrap(),
            MigrationState::CutOver
        );
    }

    fn mkjunction(link: &Path, target: &Path) {
        let status = std::process::Command::new(crate::regops::sys_tool("cmd.exe"))
            .args(["/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .status()
            .unwrap();
        assert!(status.success(), "junction fixture failed");
    }

    #[cfg(windows)]
    #[test]
    fn copy_refuses_a_linked_target_subtree_without_touching_the_target() {
        let tmp = crate::test_support::TempDir::new("migr-linked-target");
        let source = tmp.path().join("source");
        std::fs::create_dir_all(source.join("sub")).unwrap();
        std::fs::write(source.join("sub").join("sentinel.bin"), b"source bytes").unwrap();
        let target = tmp.path().join("target");
        std::fs::create_dir_all(&target).unwrap();
        // A junction planted at the exact path the copy would write into.
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("sentinel.bin"), b"outside must stay").unwrap();
        mkjunction(&target.join("sub"), &outside);

        let mut receipt = receipt::Receipt::new(&source, &target).unwrap();
        receipt.complete = true;
        receipt.save(&target).unwrap();
        let src = source.to_str().unwrap();
        let dst = target.to_str().unwrap();
        assert_eq!(plan(src, dst).rejections, ["target_space_unknown"]);
        assert!(copy_phase(src, dst).is_err());
        assert!(!cutover(src, dst).ok);

        // A cancel is armed when no run registered a generation; register this
        // fixture's run so the copy proceeds to the target check.
        let mut state = CopyState::default();
        let err = copy_tree(&source, &target, "", 0, &mut state).unwrap_err();
        assert!(
            err.contains("target reparse point refused"),
            "must refuse the linked target subtree: {err}"
        );
        // The external tree is byte-identical: nothing was written through the link.
        assert_eq!(
            std::fs::read(outside.join("sentinel.bin")).unwrap(),
            b"outside must stay"
        );
        assert!(!outside.join("sentinel2.bin").exists());
        assert_eq!(
            std::fs::read(source.join("sub").join("sentinel.bin")).unwrap(),
            b"source bytes",
            "the source is never modified"
        );
    }

    #[cfg(windows)]
    #[test]
    fn migration_state_wire_derived_cutover_uses_canonical_value() {
        // Only a new isolated fixture is changed; no migration/ledger or host
        // registry/API is invoked. Exercise the actual status -> serde boundary.
        let tmp = crate::test_support::TempDir::new("migr-wire");
        let source = tmp.path().join("source");
        let target = tmp.path().join("target");
        std::fs::create_dir(&target).unwrap();
        std::fs::create_dir(tmp.path().join("source.bak")).unwrap();
        mkjunction(&source, &target);
        let state = state_of(&source, &target);
        // Remove only the junction, not its target, even before assertions.
        std::fs::remove_dir(&source).unwrap();
        assert_eq!(state, MigrationState::CutOver);
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../src/__tests__/fixtures/migration-state-wire.json"
        ))
        .unwrap();
        assert_eq!(serde_json::to_value(state).unwrap(), fixture["states"][4]);
    }

    #[cfg(windows)]
    #[test]
    fn migration_state_requires_a_live_junction_to_the_requested_directory() {
        let tmp = crate::test_support::TempDir::new("migration_status_targets");
        let source = tmp.join("source");
        let target = tmp.subdir("target");
        let other = tmp.subdir("different-target");
        let missing = tmp.join("missing");
        let ordinary_file = tmp.join("file");
        std::fs::write(&ordinary_file, b"fixture").unwrap();
        mkjunction(&source, &target);

        assert_eq!(state_of(&source, &target), MigrationState::Finished);
        for incorrect in [&other, &missing, &ordinary_file] {
            assert_eq!(state_of(&source, incorrect), MigrationState::Inconsistent);
        }
        std::fs::create_dir(backup_path(&source)).unwrap();
        assert_eq!(state_of(&source, &target), MigrationState::CutOver);
        assert_eq!(state_of(&source, &other), MigrationState::Inconsistent);

        std::fs::remove_dir(&target).unwrap();
        assert_eq!(state_of(&source, &target), MigrationState::Inconsistent);
    }

    #[cfg(windows)]
    fn enable_case_fixture(path: &Path) {
        let result = std::process::Command::new(crate::regops::sys_tool("fsutil.exe"))
            .args(["file", "SetCaseSensitiveInfo"])
            .arg(path)
            .arg("enable")
            .output()
            .expect("case-sensitive fixture requires fsutil");
        assert!(
            result.status.success(),
            "case-sensitive fixture setup failed: {result:?}"
        );
        // Some Windows installations report success even on access denied.
        // Establish the prerequisite without parsing localized console text.
        let first = path.join("CaseProbe");
        let second = path.join("caseprobe");
        std::fs::create_dir(&first).expect("unable to create case probe");
        std::fs::create_dir(&second).unwrap_or_else(|error| {
            panic!("case-sensitive fixture unavailable: {error}; {result:?}")
        });
        assert_ne!(
            crate::fsutil::local_directory_id(&first).unwrap(),
            crate::fsutil::local_directory_id(&second).unwrap(),
            "case probe resolved to one directory"
        );
        std::fs::remove_dir(second).unwrap();
        std::fs::remove_dir(first).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn case_sensitive_target_siblings_cannot_authorize_finish_or_rollback() {
        let tmp = crate::test_support::TempDir::new("migration_case_sensitive_target");
        let parent = tmp.subdir("case-sensitive");
        enable_case_fixture(&parent);
        let target = parent.join("Target");
        let sibling = parent.join("target");
        std::fs::create_dir(&target).unwrap();
        std::fs::create_dir(&sibling).unwrap();
        assert_ne!(
            crate::fsutil::local_directory_id(&target).unwrap(),
            crate::fsutil::local_directory_id(&sibling).unwrap()
        );

        let source = tmp.join("source");
        let backup = tmp.subdir("source.bak");
        std::fs::write(backup.join("data"), b"archived data").unwrap();
        std::fs::write(sibling.join("data"), b"archived data").unwrap();
        std::fs::write(target.join("data"), b"late live data").unwrap();
        mkjunction(&source, &target);

        assert_eq!(state_of(&source, &target), MigrationState::CutOver);
        assert_eq!(state_of(&source, &sibling), MigrationState::Inconsistent);
        let src = source.to_str().unwrap();
        let wrong = sibling.to_str().unwrap();
        assert!(!rollback(src, wrong).ok);
        assert!(finish(src, wrong, true).is_err());
        assert_eq!(
            std::fs::read(source.join("data")).unwrap(),
            b"late live data"
        );
        assert_eq!(
            std::fs::read(backup.join("data")).unwrap(),
            b"archived data"
        );
        assert_eq!(
            std::fs::read(sibling.join("data")).unwrap(),
            b"archived data"
        );
        assert!(!pending_path(&source).exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_replaced_junction_target_ancestor_refuses_state_and_destructive_phases() {
        let tmp = crate::test_support::TempDir::new("migration_target_ancestor");
        let source = tmp.join("source");
        let target = tmp.subdir("parent").join("target");
        let decoy = tmp.subdir("decoy").join("target");
        std::fs::create_dir(&target).unwrap();
        std::fs::create_dir(&decoy).unwrap();
        let original = tmp.join("original");
        let backup = tmp.subdir("source.bak");
        std::fs::write(target.join("data"), b"original data").unwrap();
        std::fs::write(decoy.join("data"), b"decoy data").unwrap();
        std::fs::write(backup.join("data"), b"decoy data").unwrap();
        mkjunction(&source, &target);
        assert_eq!(state_of(&source, &target), MigrationState::CutOver);

        std::fs::rename(target.parent().unwrap(), &original).unwrap();
        mkjunction(target.parent().unwrap(), decoy.parent().unwrap());
        assert_eq!(std::fs::read(source.join("data")).unwrap(), b"decoy data");
        for requested in [&target, &decoy] {
            assert_eq!(state_of(&source, requested), MigrationState::Inconsistent);
            assert!(!rollback(source.to_str().unwrap(), requested.to_str().unwrap()).ok);
            assert!(finish(source.to_str().unwrap(), requested.to_str().unwrap(), true).is_err());
        }
        assert!(is_reparse(&source));
        assert_eq!(std::fs::read(backup.join("data")).unwrap(), b"decoy data");
        assert_eq!(
            std::fs::read(original.join("target/data")).unwrap(),
            b"original data"
        );
        assert!(!pending_path(&source).exists());
    }

    #[cfg(windows)]
    #[test]
    fn pending_cleanup_reports_distinct_locations_and_preserves_the_reason() {
        let pending = Path::new(r"C:\Apps,  backup.bak.cleanup");
        let target = Path::new(r"D:\Active,  data. The live target remains at (new)");
        let reason = "locked: file. The live target remains at other";
        let message = finishing::cleanup_pending_error(
            Path::new(r"C:\Apps,  backup"),
            pending,
            target,
            std::io::Error::other(reason),
        );
        let data: serde_json::Value =
            serde_json::from_str(message.strip_prefix("migrate:cleanup_pending: ").unwrap())
                .unwrap();
        assert_eq!(data["pending"], pending.to_str().unwrap());
        assert_eq!(data["target"], target.to_str().unwrap());
        assert_eq!(data["reason"], reason);
    }

    #[cfg(windows)]
    #[test]
    fn target_alias_resumes_only_the_original_directory_across_copy_and_rollback() {
        let tmp = crate::test_support::TempDir::new("move-target-name");
        let source = seed_source(tmp.path());
        let target = tmp.join("Original Destination");
        let src = source.to_str().unwrap();
        let dst = target.to_str().unwrap();
        copy_phase(src, dst).unwrap();
        let alias = crate::fsutil::short_path_form(&target).unwrap_or_else(|| dst.to_owned());
        let short = Path::new(&alias);
        let identity = crate::fsutil::local_directory_id(&target).unwrap();
        assert_eq!(crate::fsutil::local_directory_id(short).unwrap(), identity);
        eprintln!(
            "alternate name={} copied={:?}",
            alias.contains('~'),
            state_of(&source, short)
        );
        assert_eq!(state_of(&source, short), MigrationState::Copied);
        let unfinished = receipt::Receipt::new(&source, &target).unwrap();
        unfinished.save(&target).unwrap();
        assert_eq!(state_of(&source, short), MigrationState::CopyPending);
        assert!(plan(src, &alias).rejections.is_empty());
        copy_phase(src, &alias).unwrap();
        assert_eq!(state_of(&source, &target), MigrationState::Copied);
        assert_eq!(std::fs::read(target.join("a.txt")).unwrap(), b"hello");
        assert!(cutover(src, dst).ok);
        assert!(rollback(src, &alias).ok);
        assert_eq!(state_of(&source, &target), MigrationState::Copied);
        assert_eq!(state_of(&source, short), MigrationState::Copied);
        assert_eq!(crate::fsutil::local_directory_id(short).unwrap(), identity);
        assert_eq!(std::fs::read(source.join("a.txt")).unwrap(), b"hello");
        let moved = tmp.join("Elsewhere");
        std::fs::rename(&target, &moved).unwrap();
        assert_eq!(crate::fsutil::local_directory_id(&moved).unwrap(), identity);
        assert_eq!(state_of(&source, &moved), MigrationState::Idle);
        assert!(!cutover(src, moved.to_str().unwrap()).ok);
        let next = tmp.subdir("Original Destination");
        std::fs::write(next.join("a.txt"), b"occupant").unwrap();
        assert!(!cutover(src, dst).ok);
        assert!(!cutover(src, &alias).ok);
        assert_eq!(std::fs::read(next.join("a.txt")).unwrap(), b"occupant");
        assert_eq!(std::fs::read(moved.join("a.txt")).unwrap(), b"hello");
        assert_eq!(std::fs::read(source.join("a.txt")).unwrap(), b"hello");
        assert!(!backup_path(&source).exists());
    }

    #[cfg(windows)]
    #[test]
    fn short_target_spelling_keeps_the_verified_migration_identity() {
        let tmp = crate::test_support::TempDir::new("migration-notice");
        let source = seed_source(tmp.path());
        let target = tmp.join("Original Destination");
        let src = source.to_str().unwrap();
        let dst = target.to_str().unwrap();
        copy_phase(src, dst).unwrap();
        assert!(cutover(src, dst).ok);
        let alias = crate::fsutil::short_path_form(&target).unwrap_or_else(|| dst.to_string());
        let short = alias.contains('~');
        assert_eq!(
            crate::fsutil::local_directory_id(&target).unwrap(),
            crate::fsutil::local_directory_id(Path::new(&alias)).unwrap()
        );
        let state = state_of(&source, Path::new(&alias));
        eprintln!("short target available={short}, state={state:?}");
        let result = rollback(src, &alias);
        eprintln!(
            "alternate rollback ok={} detail={:?}",
            result.ok, result.message
        );
        assert!(result.ok);
        let wire = serde_json::to_value(&result).unwrap();
        let spelling = wire["notice_paths"][1].as_str().unwrap_or(&alias);
        let expected = crate::fsutil::long_path_form(&target).unwrap_or_else(|| dst.to_owned());
        assert_eq!(
            migration_path_key(Path::new(spelling)),
            migration_path_key(Path::new(&expected))
        );
        assert_eq!(std::fs::read(source.join("a.txt")).unwrap(), b"hello");
    }

    #[cfg(windows)]
    #[test]
    fn ordinary_path_aliases_for_the_same_target_support_finish_and_rollback() {
        let tmp = crate::test_support::TempDir::new("migration_target_alias");
        let target = tmp.subdir("ordinary-target");
        let alias = PathBuf::from(format!("{}\\\\ORDINARY-TARGET", tmp.path().display()));
        assert_ne!(lower(&alias), lower(&target));
        assert_eq!(
            crate::fsutil::local_directory_id(&target).unwrap(),
            crate::fsutil::local_directory_id(&alias).unwrap()
        );
        std::fs::write(target.join("data"), b"matching data").unwrap();
        let source = tmp.join("source");
        let backup = tmp.subdir("source.bak");
        std::fs::write(backup.join("data"), b"matching data").unwrap();
        mkjunction(&source, &target);
        assert_eq!(state_of(&source, &alias), MigrationState::CutOver);
        assert!(rollback(source.to_str().unwrap(), alias.to_str().unwrap()).ok);
        assert!(!is_reparse(&source));
        assert_eq!(
            std::fs::read(source.join("data")).unwrap(),
            b"matching data"
        );
        std::fs::rename(&source, &backup).unwrap();
        mkjunction(&source, &target);
        assert!(
            finish(source.to_str().unwrap(), alias.to_str().unwrap(), true)
                .unwrap()
                .removed_bak
        );
        assert_eq!(state_of(&source, &alias), MigrationState::Finished);
        assert_eq!(
            std::fs::read(source.join("data")).unwrap(),
            b"matching data"
        );
    }

    #[cfg(windows)]
    #[test]
    fn migration_checks_library_scope_before_copying_or_reserving_space() {
        let tmp = crate::test_support::TempDir::new("migration-library");
        let source = seed_source(tmp.path());
        let destination = tmp.join("destination");
        let trial = || plan_with_free(&source, &destination, || Some(i64::MAX));
        crate::safety::with_test_libraries(vec![tmp.subdir("separate")], || {
            let plan = trial();
            assert!(plan.ok, "{:?}", plan.rejections);
        });
        for (root, expected) in [
            (source.clone(), "source_protected_tree"),
            (source.join("sub"), "source_protected_tree"),
            (destination.clone(), "target_protected_tree"),
            (backup_path(&source), "source_protected_tree"),
            (pending_path(&source), "source_protected_tree"),
        ] {
            crate::safety::with_test_libraries(vec![root], || {
                let plan = trial();
                assert!(
                    plan.rejections.iter().any(|r| r == expected),
                    "{expected} {:?}",
                    plan.rejections
                );
                assert!(!plan.ok && !plan.free_space_known);
                assert_eq!(std::fs::read(source.join("sub/b.txt")).unwrap(), b"world!!");
                assert!(!destination.exists());
            });
        }
    }

    fn seed_source(root: &Path) -> PathBuf {
        let src = root.join("src-app");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("a.txt"), b"hello").unwrap();
        std::fs::write(src.join("sub").join("b.txt"), b"world!!").unwrap();
        src
    }

    fn triage_roots_away(root: &Path) -> crate::triage::TriageRoots {
        // Keep every triage anchor away from the fixture paths.
        crate::triage::TriageRoots {
            windows: root.join("nowin"),
            program_files: root.join("nopf"),
            program_files_x86: None,
            program_data: root.join("nopd"),
            local_app_data: root.join("nolocal"),
            roaming_app_data: root.join("noroam"),
            user_profile: root.join("noprofile"),
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_source_alias_never_reports_finished_while_cleanup_remains() {
        let tmp = crate::test_support::TempDir::new("alias-state");
        let source = tmp.subdir("Application long original directory");
        let target = tmp.join("target");
        let (src, dst) = (source.to_str().unwrap(), target.to_str().unwrap());
        let file = "remain.txt";
        std::fs::write(source.join(file), b"keep").unwrap();
        copy_phase(src, dst).unwrap();
        assert!(cutover(src, dst).ok);
        let alias = crate::fsutil::short_path_form(&source)
            .map(PathBuf::from)
            .unwrap_or_else(|| source.clone());
        let different = alias.file_name() != source.file_name();
        assert_eq!(state_of(&source, &target), MigrationState::CutOver);
        let initial = state_of(&alias, &target);
        let permissions = std::fs::metadata(target.join(file)).unwrap().permissions();
        let mut locked = permissions.clone();
        locked.set_readonly(true);
        for dir in [backup_path(&source), target.clone()] {
            std::fs::set_permissions(dir.join(file), locked.clone()).unwrap();
        }
        let error = finish(src, dst, true).unwrap_err();
        assert!(error.starts_with("migrate:cleanup_pending:"), "{error}");
        assert_eq!(state_of(&source, &target), MigrationState::CleanupPending);
        let observed = state_of(&alias, &target);
        if different {
            let MigrationStatus::ReviewSource { original_source } = status(&alias, &target) else {
                panic!("a source alias must require review")
            };
            assert_eq!(Path::new(&original_source).file_name(), source.file_name());
            assert!(matches!(
                status(Path::new(&original_source), &target),
                MigrationStatus::State(MigrationState::CleanupPending)
            ));
        }
        eprintln!("short junction={different} long states=CutOver/CleanupPending alternate states={initial:?}/{observed:?}");
        let pending = pending_path(&source);
        if different {
            let alt = alias.to_str().unwrap();
            assert!(finish(alt, dst, true).is_err());
            assert!(!rollback(alt, dst).ok);
        }
        for dir in [&pending, &source, &target] {
            assert_eq!(std::fs::read(dir.join(file)).unwrap(), b"keep");
        }
        for dir in [&pending, &target] {
            std::fs::set_permissions(dir.join(file), permissions.clone()).unwrap();
        }
        finish(src, dst, true).unwrap();
        assert_eq!(state_of(&source, &target), MigrationState::Finished);
        assert!(!pending.exists());
        assert_eq!(std::fs::read(source.join(file)).unwrap(), b"keep");
        if different {
            assert_eq!(
                (initial, observed),
                (MigrationState::Inconsistent, MigrationState::Inconsistent)
            );
        } else {
            assert_eq!(
                (initial, observed),
                (MigrationState::CutOver, MigrationState::CleanupPending)
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_literal_tilde_is_not_a_short_alias_and_a_junction_alias_cannot_redirect_recovery() {
        let tmp = crate::test_support::TempDir::new("literal-source");
        let literal = tmp.subdir("A~1");
        let normal = tmp.join("copy here");
        let roots = triage_roots_away(tmp.path());
        assert!(check_admission(&literal, &normal, &roots, false).is_empty());
        let source = tmp.subdir("Long original application");
        std::fs::write(source.join("data"), b"before").unwrap();
        let id = crate::fsutil::local_directory_id(&source).unwrap();
        let src = source.to_str().unwrap();
        let dst = normal.to_str().unwrap();
        copy_phase(src, dst).unwrap();
        assert!(cutover(src, dst).ok);
        if let Some(alias) = crate::fsutil::short_path_form(&source) {
            if Path::new(&alias).file_name() != source.file_name() {
                let reasons = check_destructive(Path::new(&alias), &normal, &backup_path(&source));
                eprintln!("junction alias rejection={reasons:?}");
                assert!(reasons.iter().any(|s| s == "source_short_name"));
                assert!(!rollback(&alias, dst).ok);
                assert!(finish(&alias, dst, true).is_err());
                assert_eq!(std::fs::read(source.join("data")).unwrap(), b"before");
                assert_eq!(
                    crate::fsutil::local_directory_id(&backup_path(&source)).unwrap(),
                    id
                );
            }
        }
        assert!(rollback(src, dst).ok);
        assert_eq!(crate::fsutil::local_directory_id(&source).unwrap(), id);
        assert_eq!(std::fs::read(source.join("data")).unwrap(), b"before");
    }

    #[test]
    fn missing_recovery_siblings_compare_parent_identity_and_the_requested_leaf() {
        let future = |literal: &str, parent| Location {
            literal: literal.into(),
            resolved: literal.into(),
            ancestors: vec![parent],
            id: None,
        };
        let saved = future(r"c:\root\app.bak", (10, 20));
        assert!(saved.same(&future(r"d:\app.bak", (10, 20))));
        assert!(!saved.same(&future(r"d:\app.bak.2", (10, 20))));
        assert!(!saved.same(&future(r"d:\app.bak", (10, 30))));
    }

    #[cfg(windows)]
    #[test]
    fn migration_never_loses_the_original_source_name_to_a_short_alias() {
        let tmp = crate::test_support::TempDir::new("move-original-source");
        let source = tmp.subdir("Original Application Folder");
        let target = tmp.join("Other location");
        let payload = source.join("app.txt");
        std::fs::write(&payload, b"original content").unwrap();
        let original = crate::fsutil::local_directory_id(&source).unwrap();
        let short = crate::fsutil::short_path_form(&source)
            .map(PathBuf::from)
            .unwrap_or_else(|| source.clone());
        let source_is_alias = short.file_name() != source.file_name();
        let src = short.to_str().unwrap();
        let dst = target.to_str().unwrap();
        assert_eq!(crate::fsutil::local_directory_id(&short).unwrap(), original);
        let computed = plan(src, dst);
        eprintln!(
            "source final alias={source_is_alias}, plan={:?}",
            computed.rejections
        );
        if computed.ok {
            copy_phase(src, dst).unwrap();
            let cut = cutover(src, dst);
            let reached = std::fs::read(&payload).is_ok_and(|bytes| bytes == b"original content");
            let rollback = if cut.ok { rollback(src, dst).ok } else { false };
            eprintln!(
                "switch={} long_name_reachable={} rollback={} original_entry={} alternate_entry={}",
                cut.ok,
                reached,
                rollback,
                source.exists(),
                short.exists()
            );
            if !source.exists() && short.exists() {
                assert_eq!(crate::fsutil::local_directory_id(&short).unwrap(), original);
                assert_eq!(
                    std::fs::read(short.join("app.txt")).unwrap(),
                    b"original content"
                );
                eprintln!("only the alternate name remains with the original ID and bytes");
            }
            assert!(cut.ok && rollback && reached);
        } else {
            assert!(source_is_alias);
            assert_eq!(Path::new(&computed.source).file_name(), source.file_name());
            assert_eq!(
                crate::fsutil::local_directory_id(Path::new(&computed.source)).unwrap(),
                original
            );
            assert!(computed.rejections.iter().any(|r| r == "source_short_name"));
            assert!(copy_phase(src, dst).is_err());
            assert!(!cutover(src, dst).ok);
            assert!(!target.exists());
            assert!(!backup_path(&source).exists());
            assert!(!backup_path(&short).exists());
            assert!(!tmp.join("receipts").exists());
        }
        assert_eq!(std::fs::read(&payload).unwrap(), b"original content");
        assert_eq!(
            crate::fsutil::local_directory_id(&source).unwrap(),
            original
        );
        if source_is_alias {
            let long = source.to_str().unwrap();
            copy_phase(long, dst).unwrap();
            assert!(cutover(long, dst).ok);
            assert_eq!(std::fs::read(&payload).unwrap(), b"original content");
            assert!(rollback(long, dst).ok);
            assert_eq!(
                crate::fsutil::local_directory_id(&source).unwrap(),
                original
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_short_directory_name_cannot_hide_a_nested_or_protected_move() {
        let tmp = crate::test_support::TempDir::new("nested-alias");
        let source = tmp.subdir("Original application folder");
        std::fs::create_dir(source.join("sub")).unwrap();
        let payload = source.join("keep.txt");
        std::fs::write(&payload, b"keep").unwrap();
        let short = crate::fsutil::short_path_form(&source)
            .map(PathBuf::from)
            .unwrap_or_else(|| source.clone());
        let src = source.to_str().unwrap();
        let alias = short.to_str().unwrap();
        let target = short.join("child");
        let source_id = crate::fsutil::local_directory_id(&source).unwrap();
        assert_eq!(
            source_id,
            crate::fsutil::local_directory_id(target.parent().unwrap()).unwrap()
        );
        let plan = plan(src, target.to_str().unwrap());
        eprintln!(
            "short={} parent_same=true plan={:?}",
            alias.contains('~'),
            plan.rejections
        );
        // If the gate regresses, fail here. Never start an unguarded recursive copy.
        assert!(plan.rejections.iter().any(|s| s == "nested_paths"));
        let mut roots = triage_roots_away(tmp.path());
        for (a, b, reason) in [
            (&source, &short, "same_path"),
            (&source, &target, "nested_paths"),
            (&short, &source.join("child"), "nested_paths"),
            (&source.join("sub"), &short, "nested_paths"),
        ] {
            if let Some(parent) = a.parent() {
                assert!(parent.is_dir());
            }
            let reject = check_admission(a, b, &roots, false);
            assert!(reject.iter().any(|s| s == reason), "{reject:?}");
        }
        let sibling = tmp.join("Original application folder 2");
        // Test the independent destination using the original source leaf.
        // A short *parent* is fine, a short leaf would change the junction name.
        let parent_alias = short.with_file_name(source.file_name().unwrap());
        assert!(check_admission(&source, &sibling, &roots, false).is_empty());
        assert!(check_admission(&parent_alias, &sibling, &roots, false).is_empty());
        if short.file_name() != source.file_name() {
            assert_eq!(
                check_admission(&short, &sibling, &roots, false),
                ["source_short_name"]
            );
        }
        roots.windows = source.clone();
        assert!(check_admission(&short, &sibling, &roots, false)
            .contains(&"source_protected_tree".to_owned()));
        let independent = tmp.subdir("independent");
        assert!(check_admission(&independent, &target, &roots, false)
            .contains(&"target_protected_tree".to_owned()));
        let other_backup = backup_path(&independent);
        std::fs::create_dir(&other_backup).unwrap();
        assert!(
            check_destructive(&source, &target, &other_backup).contains(&"nested_paths".to_owned())
        );
        let called = std::cell::Cell::new(false);
        let result = copy_phase_before_pin(
            src,
            target.to_str().unwrap(),
            || called.set(true),
            free_kb_for_target,
        );
        assert!(result.is_err());
        assert!(!called.get());
        assert!(!target.exists() && !source.join("child").exists());
        assert!(!backup_path(&source).exists());
        assert_eq!(std::fs::read(&payload).unwrap(), b"keep");
        assert_eq!(
            crate::fsutil::local_directory_id(&source).unwrap(),
            source_id
        );
    }

    #[cfg(windows)]
    #[test]
    fn migration_reserves_both_recovery_paths_before_copy() {
        let tmp = crate::test_support::TempDir::new("reserved-moves");
        let source = seed_source(tmp.path());
        let src = source.to_str().unwrap();
        let backup = backup_path(&source);
        let pending = pending_path(&source);
        let id = crate::fsutil::local_directory_id(&source).unwrap();
        let rejected = [&backup, &pending].map(|path| plan(src, path.to_str().unwrap()).rejections);
        eprintln!("reserved backup and cleanup plans={rejected:?}");
        for reasons in rejected {
            assert!(reasons.iter().any(|s| s == "backup_path_taken"));
        }
        for path in [&backup, &pending] {
            let dst = path.to_str().unwrap();
            assert!(copy_phase(src, dst).is_err());
            assert!(!cutover(src, dst).ok);
            assert!(!path.exists());
            assert!(!tmp.join("receipts").exists());
            assert_eq!(crate::fsutil::local_directory_id(&source).unwrap(), id);
            assert_eq!(std::fs::read(source.join("a.txt")).unwrap(), b"hello");
        }
        let sibling = tmp.join("src-app.bak.new");
        let dst = sibling.to_str().unwrap();
        assert!(plan(src, dst).rejections.is_empty());
        copy_phase(src, dst).unwrap();
        assert_eq!(state_of(&source, &sibling), MigrationState::Copied);
        assert_eq!(std::fs::read(sibling.join("a.txt")).unwrap(), b"hello");
        assert!(cutover(src, dst).ok);
        assert!(rollback(src, dst).ok);
        assert_eq!(crate::fsutil::local_directory_id(&source).unwrap(), id);
        assert_eq!(std::fs::read(source.join("a.txt")).unwrap(), b"hello");
    }

    #[test]
    fn admission_refuses_nested_targets_and_taken_backups() {
        let tmp = crate::test_support::TempDir::new("migr-admit");
        let src = seed_source(tmp.path());
        let roots = triage_roots_away(tmp.path());
        let rej = check_admission(&src, tmp.path(), &roots, false);
        assert!(rej.contains(&"nested_paths".to_string()), "{rej:?}");
        std::fs::create_dir_all(tmp.path().join("src-app.bak")).unwrap();
        let rej = check_admission(&src, &tmp.path().join("tgt"), &roots, false);
        assert!(rej.contains(&"backup_path_taken".to_string()), "{rej:?}");
    }

    #[cfg(windows)]
    #[test]
    fn admission_refuses_a_reparse_source() {
        let tmp = crate::test_support::TempDir::new("migr-reparse");
        let real = tmp.path().join("real");
        std::fs::create_dir_all(&real).unwrap();
        mkjunction(&tmp.path().join("linked"), &real);
        let roots = triage_roots_away(tmp.path());
        let rej = check_admission(
            &tmp.path().join("linked"),
            &tmp.path().join("tgt"),
            &roots,
            false,
        );
        assert!(rej.contains(&"source_is_reparse".to_string()), "{rej:?}");
    }

    #[cfg(windows)]
    #[test]
    fn admission_refuses_hardlinked_trees() {
        let tmp = crate::test_support::TempDir::new("migr-hardlink");
        let src = seed_source(tmp.path());
        let status = std::process::Command::new(crate::regops::sys_tool("cmd.exe"))
            .args(["/c", "mklink", "/H"])
            .arg(src.join("alias.txt"))
            .arg(src.join("a.txt"))
            .status()
            .unwrap();
        assert!(status.success(), "hardlink fixture failed");
        let result = plan(src.to_str().unwrap(), tmp.join("tgt").to_str().unwrap());
        assert_eq!(result.rejections, ["source_hardlinks"]);
    }

    #[cfg(windows)]
    #[test]
    fn rollback_keeps_the_junction_when_the_backup_is_locked() {
        let tmp = crate::test_support::TempDir::new("migr-rb-rename");
        let src = seed_source(tmp.path());
        let tgt = tmp.path().join("tgt");
        let roots = triage_roots_away(tmp.path());
        assert!(check_admission(&src, &tgt, &roots, false).is_empty());
        copy_phase(&src.to_string_lossy(), &tgt.to_string_lossy()).unwrap();
        cutover(&src.to_string_lossy(), &tgt.to_string_lossy());

        // Hold the backup open with no delete sharing. The rollback must
        // preserve the source until the backup is safe to restore.
        let backup = tmp.path().join("src-app.bak");
        // A handle on a file inside the directory blocks renaming that directory
        // (verified on Windows); a handle on the directory itself does not.
        use std::os::windows::fs::OpenOptionsExt;
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0x0000_0001)
            .open(backup.join("a.txt"))
            .unwrap();
        let rb = rollback(&src.to_string_lossy(), &tgt.to_string_lossy());
        assert!(!rb.ok, "the rename cannot succeed while the handle is held");
        // The migrated data stays reachable and the rollback remains retryable.
        assert!(src.is_dir(), "the source path must still resolve");
        assert!(src.join("a.txt").is_file(), "migrated data stays reachable");
        let retry = rollback(&src.to_string_lossy(), &tgt.to_string_lossy());
        assert!(!retry.ok, "still held: the retry reports failure honestly");
        drop(held);
        let recovered = rollback(&src.to_string_lossy(), &tgt.to_string_lossy());
        assert!(
            recovered.ok,
            "after release the same entry recovers: {recovered:?}"
        );
        assert!(src.join("a.txt").is_file(), "the original tree is back");
    }

    #[cfg(windows)]
    #[test]
    fn rollback_pins_the_verified_archive_and_junction_until_the_switch() {
        let tmp = crate::test_support::TempDir::new("migration_rollback_identity");
        let source = seed_source(tmp.path());
        let target = tmp.join("tgt");
        let src = source.to_str().unwrap();
        let dst = target.to_str().unwrap();
        copy_phase(src, dst).unwrap();
        assert!(cutover(src, dst).ok);
        let backup = backup_path(&source);
        let original = std::fs::read(backup.join("a.txt")).unwrap();
        let result = rollback_with(src, dst, || {
            assert!(std::fs::rename(&backup, tmp.join("displaced")).is_err());
            assert!(std::fs::rename(&source, tmp.join("displaced-junction")).is_err());
            assert!(std::fs::remove_dir(&source).is_err());
        });
        assert!(result.ok, "{result:?}");
        assert!(!is_reparse(&source));
        assert!(!backup.exists());
        assert_eq!(std::fs::read(source.join("a.txt")).unwrap(), original);
        assert_eq!(std::fs::read(target.join("a.txt")).unwrap(), original);
    }

    #[cfg(windows)]
    #[test]
    fn rollback_restores_the_junction_when_the_archive_changes_at_the_switch() {
        let tmp = crate::test_support::TempDir::new("migration_rollback_change");
        let source = seed_source(tmp.path());
        let target = tmp.join("tgt");
        let src = source.to_str().unwrap();
        let dst = target.to_str().unwrap();
        copy_phase(src, dst).unwrap();
        assert!(cutover(src, dst).ok);
        let backup = backup_path(&source);
        let original = std::fs::read(target.join("a.txt")).unwrap();
        let result = rollback_with(src, dst, || {
            std::fs::write(backup.join("a.txt"), b"changed during rollback").unwrap();
        });
        assert!(!result.ok, "{result:?}");
        let recovery = result.recovery.as_ref().unwrap();
        assert!(recovery.restored);
        assert_eq!(Path::new(&recovery.backup), backup);
        assert_eq!(Path::new(&recovery.target), target);
        let error = result.message.unwrap();
        assert!(
            error.contains("migrate:rollback_conflict:")
                && error.contains("the junction was restored"),
            "{error}"
        );
        assert_eq!(lower(&std::fs::read_link(&source).unwrap()), lower(&target));
        assert_eq!(
            std::fs::read(backup.join("a.txt")).unwrap(),
            b"changed during rollback"
        );
        assert_eq!(std::fs::read(source.join("a.txt")).unwrap(), original);
        assert_eq!(std::fs::read(target.join("a.txt")).unwrap(), original);

        std::fs::write(backup.join("a.txt"), &original).unwrap();
        let late_empty = backup.join("late-empty");
        let result = rollback_with(src, dst, || {
            std::fs::create_dir(&late_empty).unwrap();
        });
        assert!(!result.ok, "{result:?}");
        assert!(result
            .message
            .unwrap()
            .contains("migrate:rollback_conflict:"));
        assert!(late_empty.is_dir());
        assert!(!target.join("late-empty").exists());
        assert_eq!(lower(&std::fs::read_link(&source).unwrap()), lower(&target));

        std::fs::remove_dir(&late_empty).unwrap();
        let name = backup.join("a.txt");
        let result = rollback_with(src, dst, || {
            std::fs::remove_file(&name).unwrap();
            std::fs::write(&name, &original).unwrap();
        });
        assert!(!result.ok, "{result:?}");
        assert!(result
            .message
            .unwrap()
            .contains("backup entry identities changed"));
        assert_eq!(std::fs::read(name).unwrap(), original);
        assert_eq!(lower(&std::fs::read_link(&source).unwrap()), lower(&target));
    }

    #[cfg(windows)]
    #[test]
    fn rollback_rechecks_a_new_library_link_after_verification() {
        let mut changed = vec![];
        for mode in ["target", "archive", "elsewhere"] {
            let tmp = crate::test_support::TempDir::new("library-late-link");
            let source = seed_source(tmp.path());
            let backup = backup_path(&source);
            let target = tmp.join("tgt");
            let src = source.to_str().unwrap();
            let dst = target.to_str().unwrap();
            copy_phase(src, dst).unwrap();
            assert!(cutover(src, dst).ok);
            let external = tmp.subdir("External");
            let link = external.join("location");
            std::fs::create_dir(&link).unwrap();
            let elsewhere = tmp.subdir("Other");
            let selected = match mode {
                "target" => &target,
                "archive" => &backup,
                _ => &elsewhere,
            };
            let count = std::cell::Cell::new(0);
            let result = crate::safety::with_test_libraries(vec![link.clone()], || {
                rollback_transaction(
                    src,
                    dst,
                    false,
                    || {
                        std::fs::rename(&link, external.join("prior")).unwrap();
                        make_junction(&link, selected).unwrap();
                    },
                    || count.set(count.get() + 1),
                )
            });
            assert!(crate::fsutil::is_reparse_point(&link));
            eprintln!("late link {mode} unlinks={} ok={}", count.get(), result.ok);
            assert_eq!(std::fs::read(target.join("a.txt")).unwrap(), b"hello");
            if mode == "elsewhere" {
                assert_eq!(count.get(), 1);
                assert!(result.ok && !backup.exists());
                assert_eq!(std::fs::read(source.join("a.txt")).unwrap(), b"hello");
            } else if count.get() != 0 || result.ok {
                changed.push(mode);
            } else {
                assert_eq!(lower(&std::fs::read_link(&source).unwrap()), lower(&target));
                assert_eq!(std::fs::read(backup.join("a.txt")).unwrap(), b"hello");
            }
        }
        assert!(
            changed.is_empty(),
            "changed after verification: {changed:?}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn library_names_refresh_when_a_linked_leaf_appears() {
        let tmp = crate::test_support::TempDir::new("library-late-child");
        let link = tmp.join("configured");
        let parent = tmp.subdir("elsewhere");
        make_junction(&link, &parent).unwrap();
        crate::safety::with_test_libraries(vec![link.join("Photos")], || {
            let selected = |p: &Path| crate::safety::is_user_data_path(p.to_str().unwrap());
            let target = parent.join("Photos");
            let _ = selected(&target);
            std::fs::create_dir(&target).unwrap();
            assert!(selected(&target));
            assert!(selected(&parent));
            assert_eq!(
                crate::safety::user_path_flags(target.join("Studio").to_str().unwrap()),
                (false, true)
            );
            assert!(!selected(&tmp.join("Other")));
        });
    }

    #[cfg(windows)]
    #[test]
    fn library_link_changes_refresh_both_names_and_held_decisions() {
        let tmp = crate::test_support::TempDir::new("library-link-retarget");
        let first = tmp.subdir("first");
        let second = tmp.subdir("second");
        let link = tmp.join("configured");
        make_junction(&link, &first).unwrap();
        crate::safety::with_test_libraries(vec![link.clone()], || {
            let guard = crate::safety::libraries::Guard::new();
            let selected = |path: &Path| crate::safety::is_user_data_path(path.to_str().unwrap());
            assert!(selected(&first) && !selected(&second));
            guard.check_path(&second).unwrap();
            std::fs::rename(&link, tmp.join("previous-link")).unwrap();
            make_junction(&link, &second).unwrap();
            assert!(guard.check_path(&second).is_err());
            assert!(selected(&second) && !selected(&first));
            let current = crate::safety::libraries::Guard::new();
            current.check_path(&first).unwrap();
            assert!(current.check_path(&second).is_err());
        });
    }

    #[cfg(windows)]
    #[test]
    fn rollback_keeps_a_preexisting_library_junction_and_its_target() {
        let mut unlinked = vec![];
        for mode in ["root", "child", "unrelated"] {
            let tmp = crate::test_support::TempDir::new("library-existing-link");
            let source = seed_source(tmp.path());
            let backup = backup_path(&source);
            let target = tmp.join("tgt");
            let src = source.to_str().unwrap();
            let dst = target.to_str().unwrap();
            copy_phase(src, dst).unwrap();
            assert!(cutover(src, dst).ok);
            let library = match mode {
                "root" => source.clone(),
                "child" => source.join("sub"),
                _ => tmp.subdir("other"),
            };
            // Read the setting on a fresh thread, with no prefix observations
            // from the source directory before the junction was created.
            let (result, changes) = std::thread::scope(|threads| {
                threads
                    .spawn(move || {
                        crate::safety::with_test_libraries(vec![library], || {
                            let count = std::cell::Cell::new(0);
                            let report = rollback_transaction(
                                src,
                                dst,
                                false,
                                || {},
                                || count.set(count.get() + 1),
                            );
                            (report, count.get())
                        })
                    })
                    .join()
                    .unwrap()
            });
            eprintln!("initial {mode} unlinks={changes} ok={}", result.ok);
            assert_eq!(std::fs::read(target.join("a.txt")).unwrap(), b"hello");
            if mode == "unrelated" {
                assert_eq!(changes, 1);
                assert!(result.ok && !backup.exists());
            } else if changes != 0 || result.ok {
                unlinked.push(mode);
            } else {
                assert_eq!(lower(&std::fs::read_link(&source).unwrap()), lower(&target));
                assert_eq!(std::fs::read(backup.join("a.txt")).unwrap(), b"hello");
            }
        }
        assert!(
            unlinked.is_empty(),
            "existing protected junctions changed: {unlinked:?}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn compensation_only_unlinks_a_verified_unchanged_junction() {
        let mut changed = vec![];
        for mode in [
            "foreign",
            "backup",
            "source",
            "restored_setting",
            "ordinary",
        ] {
            let tmp = crate::test_support::TempDir::new("migration-compensation-scope");
            let source = seed_source(tmp.path());
            let backup = backup_path(&source);
            let target = tmp.join("tgt");
            let foreign = tmp.subdir("separate");
            std::fs::write(foreign.join("unrelated.txt"), b"keep").unwrap();
            let src = source.to_str().unwrap();
            let dst = target.to_str().unwrap();
            copy_phase(src, dst).unwrap();
            let report = crate::safety::with_test_libraries(vec![], || {
                cutover_with_probe(
                    src,
                    dst,
                    || {},
                    |link, dir| make_junction(link, if mode == "foreign" { &foreign } else { dir }),
                    || {},
                    |_, _| {
                        if mode == "backup" {
                            crate::safety::replace_test_libraries(vec![backup.clone()]);
                        }
                        if matches!(mode, "source" | "restored_setting") {
                            crate::safety::replace_test_libraries(vec![source.clone()]);
                            if mode == "restored_setting" {
                                crate::safety::replace_test_libraries(vec![]);
                            }
                        }
                        Err("probe failed".into())
                    },
                )
            });
            assert!(!report.ok);
            let expected = if mode == "foreign" { &foreign } else { &target };
            let linked =
                std::fs::read_link(&source).is_ok_and(|path| lower(&path) == lower(expected));
            eprintln!(
                "compensation {mode} linked={linked} restored={} backup={}",
                report.rolled_back,
                backup.exists()
            );
            assert_eq!(
                std::fs::read(foreign.join("unrelated.txt")).unwrap(),
                b"keep"
            );
            assert_eq!(std::fs::read(target.join("a.txt")).unwrap(), b"hello");
            if mode == "ordinary" {
                assert!(report.rolled_back && !linked && !backup.exists());
                assert_eq!(std::fs::read(source.join("a.txt")).unwrap(), b"hello");
            } else if !linked || report.rolled_back || !backup.exists() {
                changed.push(mode);
            } else {
                assert_eq!(std::fs::read(backup.join("a.txt")).unwrap(), b"hello");
            }
        }
        assert!(
            changed.is_empty(),
            "unverified links were removed: {changed:?}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn rollback_rechecks_library_locations_before_removing_the_junction() {
        let mut affected = Vec::new();
        for mode in [
            "source", "nested", "target", "backup", "reverted", "regular",
        ] {
            let tmp = crate::test_support::TempDir::new("rollback-libraries");
            let source = seed_source(tmp.path());
            let backup = backup_path(&source);
            let target = tmp.join("tgt");
            let src = source.to_str().unwrap();
            let dst = target.to_str().unwrap();
            crate::safety::with_test_libraries(vec![], || {
                copy_phase(src, dst).unwrap();
                assert!(cutover(src, dst).ok);
                let count = std::cell::Cell::new(0);
                let result = rollback_transaction(
                    src,
                    dst,
                    false,
                    || {
                        if mode != "regular" {
                            let location = match mode {
                                "nested" => source.join("sub"),
                                "target" => target.clone(),
                                "backup" => backup.clone(),
                                _ => source.clone(),
                            };
                            crate::safety::replace_test_libraries(vec![location]);
                            if mode == "reverted" {
                                crate::safety::replace_test_libraries(vec![]);
                            }
                        }
                    },
                    || count.set(count.get() + 1),
                );
                eprintln!("rollback {mode} unlinks={} ok={}", count.get(), result.ok);
                assert_eq!(std::fs::read(target.join("a.txt")).unwrap(), b"hello");
                if mode == "regular" {
                    assert!(result.ok);
                    assert_eq!(count.get(), 1);
                    assert!(!backup.exists());
                } else if count.get() != 0 || result.ok {
                    affected.push(mode);
                } else {
                    assert_eq!(lower(&std::fs::read_link(&source).unwrap()), lower(&target));
                    assert_eq!(std::fs::read(backup.join("a.txt")).unwrap(), b"hello");
                    crate::safety::replace_test_libraries(vec![]);
                    assert!(rollback(src, dst).ok);
                }
                assert_eq!(std::fs::read(source.join("a.txt")).unwrap(), b"hello");
            });
        }
        assert!(
            affected.is_empty(),
            "unexpected rollback unlinks: {affected:?}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn rollback_recovers_from_a_lock_acquired_after_verification() {
        use std::os::windows::fs::OpenOptionsExt;

        let tmp = crate::test_support::TempDir::new("migration_rollback_late_lock");
        let source = seed_source(tmp.path());
        let target = tmp.join("tgt");
        let src = source.to_str().unwrap();
        let dst = target.to_str().unwrap();
        copy_phase(src, dst).unwrap();
        assert!(cutover(src, dst).ok);
        let backup = backup_path(&source);
        let original = std::fs::read(target.join("a.txt")).unwrap();
        let mut held = None;
        let result = rollback_with(src, dst, || {
            held = Some(
                std::fs::OpenOptions::new()
                    .read(true)
                    .share_mode(1)
                    .open(backup.join("a.txt"))
                    .unwrap(),
            );
        });
        assert!(!result.ok, "{result:?}");
        assert!(result
            .message
            .unwrap()
            .contains("the junction was restored"));
        assert_eq!(lower(&std::fs::read_link(&source).unwrap()), lower(&target));
        assert_eq!(std::fs::read(backup.join("a.txt")).unwrap(), original);
        assert_eq!(std::fs::read(target.join("a.txt")).unwrap(), original);
        drop(held);
        assert!(rollback(src, dst).ok);
        assert!(!is_reparse(&source));
    }

    #[cfg(windows)]
    #[test]
    fn changed_file_attributes_block_cutover_until_the_copies_agree() {
        use windows::Win32::Storage::FileSystem::{
            SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL,
            FILE_ATTRIBUTE_READONLY,
        };
        let set = |path: &Path, attrs| unsafe {
            SetFileAttributesW(
                windows::core::PCWSTR(crate::fsutil::to_wide(&path.to_string_lossy()).as_ptr()),
                attrs,
            )
            .unwrap()
        };
        for attrs in [FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_READONLY] {
            let tmp = crate::test_support::TempDir::new("migration-file-attributes");
            let source = seed_source(tmp.path());
            let target = tmp.subdir("target");
            let (from, to) = (source.to_str().unwrap(), target.to_str().unwrap());
            copy_phase(from, to).unwrap();
            let file = source.join("a.txt");
            let copy = target.join("a.txt");
            set(&file, attrs);
            assert!(!cutover(from, to).ok);
            assert!(!is_reparse(&source));
            assert_eq!(std::fs::read(&file).unwrap(), std::fs::read(&copy).unwrap());
            set(&copy, attrs);
            set(&file, FILE_ATTRIBUTE_NORMAL);
            assert!(!cutover(from, to).ok);
            set(&copy, FILE_ATTRIBUTE_NORMAL);
            assert!(cutover(from, to).ok);
            assert!(rollback(from, to).ok);
        }
    }

    #[cfg(windows)]
    #[test]
    fn hidden_directories_keep_their_attributes_through_copy_cutover_and_rollback() {
        use std::os::windows::fs::MetadataExt;
        use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN};
        let hidden =
            |path: &Path| path.metadata().unwrap().file_attributes() & FILE_ATTRIBUTE_HIDDEN.0 != 0;
        let hide = |path: &Path| unsafe {
            SetFileAttributesW(
                windows::core::PCWSTR(crate::fsutil::to_wide(&path.to_string_lossy()).as_ptr()),
                FILE_ATTRIBUTE_HIDDEN,
            )
            .unwrap()
        };
        let tmp = crate::test_support::TempDir::new("migration-directory-attributes");
        let source = seed_source(tmp.path());
        let target = tmp.subdir("target");
        let child = source.join("private");
        std::fs::create_dir(&child).unwrap();
        hide(&source);
        hide(&child);
        let (from, to) = (source.to_str().unwrap(), target.to_str().unwrap());
        copy_phase(from, to).unwrap();
        assert!(hidden(&target) && hidden(&target.join("private")));
        let late = source.join("late");
        std::fs::create_dir(&late).unwrap();
        hide(&late);
        assert!(cutover(from, to).ok);
        assert!(hidden(&target.join("late")) && hidden(&source.join("private")));
        assert!(rollback(from, to).ok);
        assert!(hidden(&source) && hidden(&source.join("late")));
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires NTFS with EFS and a disposable account that can encrypt files"]
    fn encrypted_migration_sources_and_destinations_keep_plaintext_unpublished() {
        use windows::Win32::Storage::FileSystem::EncryptFileW;
        let encrypt = |path: &Path| unsafe {
            EncryptFileW(windows::core::PCWSTR(
                crate::fsutil::to_wide(&path.to_string_lossy()).as_ptr(),
            ))
            .unwrap();
            assert!(source_encrypted(&std::fs::metadata(path).unwrap()));
        };
        for case in ["source-root", "source-file", "target", "target-parent"] {
            let tmp = crate::test_support::TempDir::new("migration-efs");
            let source = seed_source(tmp.path());
            let parent = tmp.subdir("destination");
            let target = parent.join("target");
            match case {
                "source-root" => encrypt(&source),
                "source-file" => encrypt(&source.join("a.txt")),
                "target" => {
                    std::fs::create_dir(&target).unwrap();
                    encrypt(&target);
                }
                _ => encrypt(&parent),
            }
            let expected = if case.starts_with("source") {
                "source_efs_unsupported"
            } else {
                "target_efs_unsupported"
            };
            assert_eq!(copy_space(&source, &target, false).unwrap_err(), expected);
            assert!(copy_phase(source.to_str().unwrap(), target.to_str().unwrap()).is_err());
            assert!(source.join("a.txt").is_file());
            assert!(std::fs::read_dir(&target)
                .map_or(!target.exists(), |mut entries| entries.next().is_none()));
        }
    }

    #[cfg(windows)]
    #[test]
    fn migration_refuses_compression_before_copy_and_cutover() {
        fn compress(path: &Path) {
            let result = std::process::Command::new(crate::regops::sys_tool("compact.exe"))
                .args(["/C", "/F", "/Q"])
                .arg(path)
                .output()
                .unwrap();
            assert!(result.status.success(), "{result:?}");
            assert!(streams::is_compressed(&path.metadata().unwrap()));
        }
        let (reason, bytes) = ("migration_compressed_unsupported", b"hello".as_slice());
        for location in ["root", "directory", "file", "target parent", "target"] {
            let tmp = crate::test_support::TempDir::new("migrate-compression");
            let source = seed_source(tmp.path());
            let parent = tmp.subdir("destination");
            let target = parent.join("target");
            match location {
                "root" => compress(&source),
                "directory" => compress(&source.join("sub")),
                "file" => compress(&source.join("a.txt")),
                "target" => {
                    std::fs::create_dir(&target).unwrap();
                    compress(&target);
                }
                _ => compress(&parent),
            }
            let (from, to) = (source.to_str().unwrap(), target.to_str().unwrap());
            assert_eq!(copy_space(&source, &target, false).unwrap_err(), reason);
            assert_eq!(copy_phase(from, to).err().unwrap(), reason);
            assert_eq!(std::fs::read(source.join("a.txt")).unwrap(), bytes);
            assert!(!target.join("a.txt").exists());
        }
        let tmp = crate::test_support::TempDir::new("migrate-compression-late");
        let source = seed_source(tmp.path());
        let target = tmp.join("target");
        let (from, to) = (source.to_str().unwrap(), target.to_str().unwrap());
        copy_phase(from, to).unwrap();
        let late = source.join("new");
        std::fs::create_dir(&late).unwrap();
        compress(&late);
        std::fs::write(late.join("incoming"), bytes).unwrap();
        assert!(streams::is_compressed(
            &late.join("incoming").metadata().unwrap()
        ));
        assert_eq!(cutover(from, to).error.as_deref(), Some(reason));
        assert!(!is_reparse(&source));
        assert!(!backup_path(&source).exists());
        assert!(!target.join("new").exists());
        assert_eq!(std::fs::read(late.join("incoming")).unwrap(), bytes);
    }

    #[cfg(windows)]
    #[test]
    fn migration_refuses_case_sensitive_roots_and_late_children() {
        let reason = "migration_case_sensitive_unsupported";
        let tmp = crate::test_support::TempDir::new("migrate-sensitive-root");
        let source = tmp.subdir("source");
        enable_case_fixture(&source);
        let destination = tmp.join("target");
        std::fs::write(source.join("item"), b"source").unwrap();
        assert_eq!(
            copy_space(&source, &destination, false).unwrap_err(),
            reason
        );
        assert_eq!(
            copy_phase(source.to_str().unwrap(), destination.to_str().unwrap())
                .err()
                .unwrap(),
            reason
        );
        assert!(!source.join("ITEM").exists());
        assert!(!destination.exists());

        for upper in [
            None,
            Some(b"source".as_slice()),
            Some(b"distinct".as_slice()),
        ] {
            let tmp = crate::test_support::TempDir::new("migrate-sensitive-late");
            let source = seed_source(tmp.path());
            let target = tmp.join("target");
            let (from, to) = (source.to_str().unwrap(), target.to_str().unwrap());
            copy_phase(from, to).unwrap();
            let late = source.join("new");
            std::fs::create_dir(&late).unwrap();
            enable_case_fixture(&late);
            std::fs::write(late.join("item"), b"source").unwrap();
            if let Some(contents) = upper {
                std::fs::write(late.join("ITEM"), contents).unwrap();
            }
            assert_eq!(cutover(from, to).error.as_deref(), Some(reason));
            assert!(!is_reparse(&source));
            assert!(!backup_path(&source).exists());
            assert!(!target.join("new").exists());
            assert_eq!(std::fs::read(late.join("item")).unwrap(), b"source");
            assert_eq!(std::fs::read(late.join("ITEM")).ok().as_deref(), upper);
        }
    }

    #[cfg(windows)]
    #[test]
    fn full_lifecycle_copy_cutover_finish_and_rollback() {
        let tmp = crate::test_support::TempDir::new("migr-life");
        let src = seed_source(tmp.path());
        let tgt = tmp.path().join("tgt");
        let roots = triage_roots_away(tmp.path());
        assert!(
            check_admission(&src, &tgt, &roots, false).is_empty(),
            "clean fixture must be admitted"
        );
        assert_eq!(state_of(&src, &tgt), MigrationState::Idle);

        let copy = copy_phase(&src.to_string_lossy(), &tgt.to_string_lossy()).unwrap();
        assert_eq!(copy.files, 2);
        assert!(copy.reparse_skipped.is_empty());
        assert_eq!(state_of(&src, &tgt), MigrationState::Copied);

        let cut = cutover(&src.to_string_lossy(), &tgt.to_string_lossy());
        assert!(cut.ok, "cutover: {:?}", cut);
        assert!(!cut.rolled_back);
        assert!(
            src.is_dir() && is_reparse(&src),
            "source must be a junction now"
        );
        assert!(
            src.join("a.txt").exists(),
            "the junction must serve the old path"
        );
        assert!(tmp.path().join("src-app.bak").join("a.txt").exists());
        assert_eq!(state_of(&src, &tgt), MigrationState::CutOver);

        assert!(finish(&src.to_string_lossy(), &tgt.to_string_lossy(), false).is_err());
        let fin = finish(&src.to_string_lossy(), &tgt.to_string_lossy(), true).unwrap();
        assert!(fin.removed_bak);
        assert!(fin.missing_in_target.is_empty());
        assert_eq!(state_of(&src, &tgt), MigrationState::Finished);

        let rb = rollback(&src.to_string_lossy(), &tgt.to_string_lossy());
        assert!(!rb.ok, "no backup left, rollback must refuse");

        // A Finished migration's source is a junction and can never be a
        // migration source again — rollback-after-cutover needs a fresh tree.
        let src2 = seed_source(&tmp.path().join("second"));
        let tgt2 = tmp.path().join("tgt2");
        copy_phase(&src2.to_string_lossy(), &tgt2.to_string_lossy()).unwrap();
        let cut2 = cutover(&src2.to_string_lossy(), &tgt2.to_string_lossy());
        assert!(cut2.ok, "second cutover: {:?}", cut2);
        let rb2 = rollback(&src2.to_string_lossy(), &tgt2.to_string_lossy());
        assert!(rb2.ok, "rollback: {:?}", rb2);
        assert!(!is_reparse(&src2), "the junction is gone");
        assert!(src2.join("a.txt").exists(), "the original tree is back");
    }

    const CRASH_FIXTURE_ENV: &str = "REMOVA_TEST_MIGRATION_CRASH_FIXTURE";
    const CRASH_STAGE_ENV: &str = "REMOVA_TEST_MIGRATION_CRASH_STAGE";
    const CRASH_EXIT_CODE: i32 = 73;

    #[cfg(windows)]
    #[test]
    fn interrupted_migration_child() {
        let Some(root) = std::env::var_os(CRASH_FIXTURE_ENV).map(PathBuf::from) else {
            return;
        };
        let source = root.join("source");
        let target = root.join("target");
        assert_eq!(std::fs::read(root.join("crash-fixture")).unwrap(), b"test");
        let src = source.to_str().unwrap();
        let dst = target.to_str().unwrap();
        let crash = || std::process::exit(CRASH_EXIT_CODE);
        match std::env::var(CRASH_STAGE_ENV).as_deref() {
            Ok("probe") => {
                let _ = write_through_probe_with(&source, &target, |_| crash());
                panic!("probe did not reach the crash checkpoint");
            }
            Ok("cutover") => panic!("{:?}", cutover_with(src, dst, crash)),
            Ok("rollback-short") => {
                let alias =
                    crate::fsutil::short_path_form(&target).unwrap_or_else(|| dst.to_owned());
                panic!(
                    "{:?}",
                    rollback_transaction(src, &alias, false, || {}, crash)
                )
            }
            Ok("rollback") => {
                panic!("{:?}", rollback_transaction(src, dst, false, || {}, crash))
            }
            _ => panic!("unknown crash stage"),
        }
    }

    #[cfg(windows)]
    fn exercise_interrupted_migration(stage: &str) {
        let tmp = crate::test_support::TempDir::new("migr-interrupted");
        let source = tmp.path().join("source");
        let target = tmp.path().join("target");
        let backup = backup_path(&source);
        std::fs::create_dir(&source).unwrap();
        std::fs::write(source.join("data"), b"original").unwrap();
        std::fs::write(tmp.path().join("crash-fixture"), b"test").unwrap();
        let src = source.to_str().unwrap();
        let dst = target.to_str().unwrap();
        copy_phase(src, dst).unwrap();
        if stage == "rollback" || stage == "rollback-short" {
            let report = cutover(src, dst);
            assert!(report.ok, "{report:?}");
            assert!(
                !recover(src, dst).ok,
                "recovery action must not remove a live junction"
            );
        }

        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "migrate::tests::interrupted_migration_child",
                "--nocapture",
            ])
            .env(CRASH_FIXTURE_ENV, tmp.path())
            .env(CRASH_STAGE_ENV, stage)
            .output()
            .unwrap();
        assert_eq!(
            result.status.code(),
            Some(CRASH_EXIT_CODE),
            "{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr),
        );
        if stage == "rollback-short" {
            let alias = crate::fsutil::short_path_form(&target).unwrap_or_else(|| dst.to_owned());
            eprintln!(
                "interrupted alternate={} long={:?} short={:?}",
                alias.contains('~'),
                state_of(&source, &target),
                state_of(&source, Path::new(&alias))
            );
            assert_eq!(
                state_of(&source, Path::new(&alias)),
                MigrationState::RecoveryPending
            );
        }
        assert_eq!(state_of(&source, &target), MigrationState::RecoveryPending);
        assert!(!rollback(src, dst).ok);
        assert_eq!(std::fs::read(backup.join("data")).unwrap(), b"original");
        assert_eq!(std::fs::read(target.join("data")).unwrap(), b"original");

        std::fs::create_dir(&source).unwrap();
        std::fs::write(source.join("data"), b"occupant").unwrap();
        assert_eq!(state_of(&source, &target), MigrationState::Inconsistent);
        assert!(!recover(src, dst).ok);
        assert_eq!(std::fs::read(source.join("data")).unwrap(), b"occupant");
        std::fs::remove_dir_all(&source).unwrap();

        let held_target = tmp.path().join("held-target");
        std::fs::rename(&target, &held_target).unwrap();
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("data"), b"original").unwrap();
        assert_eq!(state_of(&source, &target), MigrationState::Inconsistent);
        assert!(!recover(src, dst).ok);
        std::fs::remove_dir_all(&target).unwrap();
        std::fs::rename(&held_target, &target).unwrap();

        std::fs::write(target.join("data"), b"new data").unwrap();
        assert!(!recover(src, dst).ok);
        assert!(!source.exists());
        assert_eq!(std::fs::read(backup.join("data")).unwrap(), b"original");
        std::fs::write(target.join("data"), b"original").unwrap();

        let report = recover(src, dst);
        assert!(report.ok, "{report:?}");
        assert_eq!(state_of(&source, &target), MigrationState::Copied);
        assert!(!backup.exists());
        assert_eq!(std::fs::read(source.join("data")).unwrap(), b"original");
        assert_eq!(std::fs::read(target.join("data")).unwrap(), b"original");
        assert!(!recover(src, dst).ok);
        std::fs::rename(&source, &backup).unwrap();
        assert_eq!(state_of(&source, &target), MigrationState::Inconsistent);
        assert!(
            !recover(src, dst).ok,
            "completed receipts cannot authorize recovery"
        );
    }

    #[cfg(windows)]
    #[test]
    fn interrupted_cutover_recovers_the_original_name_without_overwriting() {
        exercise_interrupted_migration("cutover");
    }

    #[cfg(windows)]
    #[test]
    fn interrupted_rollback_recovers_the_original_name_without_overwriting() {
        exercise_interrupted_migration("rollback");
    }

    #[cfg(windows)]
    #[test]
    fn interrupted_target_alias_rollback_recovers_by_the_original_path() {
        exercise_interrupted_migration("rollback-short");
    }

    #[cfg(windows)]
    fn grant_guest_read(path: &Path) {
        let result = std::process::Command::new(crate::regops::sys_tool("icacls.exe"))
            .arg(path)
            .args(["/grant", "*S-1-5-32-546:(OI)(CI)(RX)"])
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
    }

    #[cfg(windows)]
    #[test]
    fn file_comparison_requires_security_metadata_to_match() {
        let tmp = crate::test_support::TempDir::new("migration_file_security");
        let source = tmp.path().join("source.txt");
        let target = tmp.path().join("target.txt");
        std::fs::write(&source, b"same payload").unwrap();
        std::fs::write(&target, b"same payload").unwrap();
        assert!(files_equal(&source, &target).unwrap());
        let result = std::process::Command::new(crate::regops::sys_tool("icacls.exe"))
            .arg(&target)
            .args(["/grant", "*S-1-5-32-546:(RX)"])
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        assert!(!files_equal(&source, &target).unwrap());

        let low_integrity = tmp.path().join("low.txt");
        std::fs::write(&low_integrity, b"same payload").unwrap();
        let result = std::process::Command::new(crate::regops::sys_tool("icacls.exe"))
            .arg(&low_integrity)
            .args(["/setintegritylevel", "Low"])
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        assert!(!files_equal(&source, &low_integrity).unwrap());
    }

    #[cfg(windows)]
    #[test]
    fn copy_refuses_a_different_inherited_directory_acl_before_writing_payload() {
        let tmp = crate::test_support::TempDir::new("migration_parent_acl");
        let source = seed_source(tmp.path());
        let target_parent = tmp.subdir("different_inheritance");
        grant_guest_read(&target_parent);
        let target = target_parent.join("tgt");
        let matching = tmp.subdir("matching");
        let matching_plan = plan(&source.to_string_lossy(), &matching.to_string_lossy());
        assert!(matching_plan.ok);
        assert!(!matching_plan.root_permissions_pending);
        let missing_plan = plan(&source.to_string_lossy(), &target.to_string_lossy());
        assert!(missing_plan.ok);
        assert!(missing_plan.root_permissions_pending);
        assert!(!target.exists(), "planning must not create the destination");

        let error = copy_phase(&source.to_string_lossy(), &target.to_string_lossy()).unwrap_err();
        assert!(error.contains("permissions"), "{error}");
        assert!(!target.exists());
        std::fs::create_dir(&target).unwrap();
        let mismatched_plan = plan(&source.to_string_lossy(), &target.to_string_lossy());
        assert!(!mismatched_plan.ok);
        assert_eq!(
            mismatched_plan.rejections,
            ["target_directory_permissions_differ"]
        );
        assert!(!mismatched_plan.root_permissions_pending);
        assert!(source.join("a.txt").is_file());
        assert!(!backup_path(&source).exists());
    }

    #[cfg(windows)]
    #[test]
    fn migration_stages_within_the_protected_destination_directory() {
        let tmp = crate::test_support::TempDir::new("migration_protected_staging");
        let _records = receipt::TestReceipts::under(tmp.path());
        let src = tmp.subdir("source");
        let parent = tmp.subdir("parent");
        let tgt = tmp.subdir("parent/target");
        for path in [&src, &tgt] {
            let result = std::process::Command::new(crate::regops::sys_tool("icacls.exe"))
                .arg(path)
                .arg("/inheritance:d")
                .output()
                .unwrap();
            assert!(result.status.success(), "{result:?}");
        }
        grant_guest_read(&parent);
        std::fs::write(src.join("fixture"), b"fixture").unwrap();
        copy_phase(src.to_str().unwrap(), tgt.to_str().unwrap()).unwrap();
        assert!(files_equal(&src.join("fixture"), &tgt.join("fixture")).unwrap());
        // Neither staging payloads nor metadata belong next to the protected target.
        let contents: Vec<_> = std::fs::read_dir(&parent)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(contents, [tgt]);
        assert_eq!(std::fs::read_dir(tmp.join("receipts")).unwrap().count(), 1);
        assert_eq!(
            std::fs::read_dir(tmp.join("migration-reminders"))
                .unwrap()
                .count(),
            1
        );
    }

    #[cfg(windows)]
    #[test]
    fn migration_applies_the_snapshot_depth_limit_before_cutover() {
        let tmp = crate::test_support::TempDir::new("migration_depth_limit");
        let source = tmp.subdir("source");
        let target = tmp.join("target");
        let src = source.to_str().unwrap();
        let dst = target.to_str().unwrap();
        let mut deepest = PathBuf::new();
        for _ in 1..crate::fsutil::PINNED_TREE_MAX_DEPTH {
            deepest.push("n");
            std::fs::create_dir(source.join(&deepest)).unwrap();
        }
        let accepted = deepest.join("data");
        std::fs::write(source.join(&accepted), b"verified data").unwrap();
        assert!(plan(src, dst).ok);
        copy_phase(src, dst).unwrap();

        // An added directory brings its child past the maximum object depth.
        let too_deep = deepest.join("n");
        std::fs::create_dir(source.join(&too_deep)).unwrap();
        let late = source.join(&too_deep).join("late");
        std::fs::write(&late, b"new data").unwrap();
        let unused = tmp.join("unused");
        let unused = unused.to_str().unwrap();
        assert!(plan(src, unused)
            .rejections
            .iter()
            .any(|r| r == SOURCE_TOO_DEEP));
        assert!(copy_phase(src, unused)
            .unwrap_err()
            .contains(SOURCE_TOO_DEEP));
        assert!(!Path::new(unused).exists());
        let cut = cutover(src, dst);
        assert!(!cut.ok, "{cut:?}");
        assert!(cut.error.unwrap().contains(SOURCE_TOO_DEEP));
        assert!(!is_reparse(&source));
        assert!(!backup_path(&source).exists());
        assert_eq!(std::fs::read(&late).unwrap(), b"new data");
        assert_eq!(
            std::fs::read(target.join(&accepted)).unwrap(),
            b"verified data"
        );

        std::fs::remove_file(&late).unwrap();
        std::fs::remove_dir(source.join(&too_deep)).unwrap();
        let cut = cutover(src, dst);
        assert!(cut.ok, "{cut:?}");
        assert!(finish(src, dst, true).unwrap().removed_bak);
        assert_eq!(
            std::fs::read(source.join(&accepted)).unwrap(),
            b"verified data"
        );
    }

    #[cfg(windows)]
    #[test]
    fn directory_acl_drift_blocks_finish_and_rollback_without_changing_either_tree() {
        let tmp = crate::test_support::TempDir::new("migration_target_acl");
        let source = seed_source(tmp.path());
        let target = tmp.join("tgt");
        let src = source.to_string_lossy();
        let dst = target.to_string_lossy();
        copy_phase(&src, &dst).unwrap();
        assert!(cutover(&src, &dst).ok);
        grant_guest_read(&target);
        assert!(finish(&src, &dst, true).is_err());
        assert!(!rollback(&src, &dst).ok);
        assert_eq!(state_of(&source, &target), MigrationState::CutOver);
        assert!(backup_path(&source).join("a.txt").is_file());
        assert!(source.join("a.txt").is_file());
        assert!(!pending_path(&source).exists());
    }

    #[cfg(windows)]
    #[test]
    fn finish_refuses_a_locked_entry_before_committing_the_rollback_copy() {
        use std::os::windows::fs::OpenOptionsExt;

        let tmp = crate::test_support::TempDir::new("migration_finish_lock");
        let source = seed_source(tmp.path());
        let target = tmp.join("tgt");
        let src = source.to_string_lossy();
        let dst = target.to_string_lossy();
        copy_phase(&src, &dst).unwrap();
        assert!(cutover(&src, &dst).ok);
        let backup = backup_path(&source);
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1) // FILE_SHARE_READ
            .open(backup.join("a.txt"))
            .unwrap();
        let error = finish(&src, &dst, true).unwrap_err();
        assert!(!error.starts_with("migrate:cleanup_pending:"), "{error}");
        assert!(backup.join("a.txt").is_file());
        assert!(!pending_path(&source).exists());
        assert_eq!(state_of(&source, &target), MigrationState::CutOver);
        drop(held);
        assert!(rollback(&src, &dst).ok);
        assert!(!is_reparse(&source));
    }

    #[cfg(windows)]
    #[test]
    fn finish_retries_partial_cleanup_and_refuses_a_substituted_pending_copy() {
        let tmp = crate::test_support::TempDir::new("migration_finish_retry");
        let source = seed_source(tmp.path());
        let target = tmp.join("tgt");
        let alias = format!("{}\\\\TGT", tmp.path().display());
        let src = source.to_string_lossy();
        let dst = target.to_string_lossy();
        std::fs::write(source.join("zzz-readonly.txt"), b"readonly").unwrap();
        copy_phase(&src, &dst).unwrap();
        assert!(cutover(&src, &dst).ok);
        let old_readonly = backup_path(&source).join("zzz-readonly.txt");
        let original_permissions = old_readonly.metadata().unwrap().permissions();
        let mut readonly_permissions = original_permissions.clone();
        readonly_permissions.set_readonly(true);
        std::fs::set_permissions(&old_readonly, readonly_permissions.clone()).unwrap();
        assert!(finish(&src, &alias, true).is_err());
        assert!(!pending_path(&source).exists());
        std::fs::set_permissions(target.join("zzz-readonly.txt"), readonly_permissions).unwrap();

        let error = finish(&src, &alias, true).unwrap_err();
        assert!(error.starts_with("migrate:cleanup_pending:"), "{error}");
        let detail: serde_json::Value =
            serde_json::from_str(error.strip_prefix("migrate:cleanup_pending: ").unwrap()).unwrap();
        assert_eq!(detail["pending"], pending_path(&source).to_str().unwrap());
        assert_eq!(detail["target"], alias);
        assert!(!detail["reason"].as_str().unwrap().is_empty());
        assert_eq!(state_of(&source, &target), MigrationState::CleanupPending);
        assert_eq!(
            state_of(&source, Path::new(&alias)),
            MigrationState::CleanupPending
        );
        assert_eq!(
            state_of(&source, &tmp.subdir("another-target")),
            MigrationState::Inconsistent
        );
        let pending = pending_path(&source);
        assert!(!backup_path(&source).exists());
        assert!(
            !pending.join("a.txt").exists(),
            "an earlier child was removed"
        );
        assert_eq!(
            std::fs::read(source.join("zzz-readonly.txt")).unwrap(),
            b"readonly"
        );
        assert!(source.join("a.txt").is_file());
        let rollback = rollback(&src, &dst);
        assert!(!rollback.ok);
        assert!(rollback.message.unwrap().contains("cleanup can be retried"));

        let displaced = tmp.join("displaced");
        std::fs::rename(&pending, &displaced).unwrap();
        std::fs::create_dir(&pending).unwrap();
        std::fs::write(
            pending.join("a.txt"),
            std::fs::read(target.join("a.txt")).unwrap(),
        )
        .unwrap();
        assert_eq!(state_of(&source, &target), MigrationState::Inconsistent);
        assert!(finish(&src, &dst, true).is_err());
        assert!(pending.join("a.txt").is_file());
        std::fs::remove_file(pending.join("a.txt")).unwrap();
        std::fs::remove_dir(&pending).unwrap();
        std::fs::rename(displaced, &pending).unwrap();

        std::fs::set_permissions(
            target.join("zzz-readonly.txt"),
            original_permissions.clone(),
        )
        .unwrap();
        std::fs::set_permissions(pending.join("zzz-readonly.txt"), original_permissions).unwrap();
        assert!(finish(&src, &dst, true).unwrap().removed_bak);
        assert!(!pending.exists());
        assert!(source.join("a.txt").is_file());
        assert_eq!(state_of(&source, &target), MigrationState::Finished);
    }

    #[cfg(windows)]
    #[test]
    fn cutover_refuses_after_a_copy_diff_failure() {
        let tmp = crate::test_support::TempDir::new("migr-diff");
        let src = seed_source(tmp.path());
        let tgt = tmp.path().join("tgt");
        copy_phase(&src.to_string_lossy(), &tgt.to_string_lossy()).unwrap();
        std::fs::write(tgt.join("stray.txt"), b"stray").unwrap();
        let d = tree_diff(&src, &tgt).unwrap();
        assert!(!d.is_empty(), "standalone diff must see the stray: {d:?}");
        assert!(copy_phase(&src.to_string_lossy(), &tgt.to_string_lossy()).is_err());
        let cut = cutover(&src.to_string_lossy(), &tgt.to_string_lossy());
        assert!(!cut.ok, "cutover: {cut:?}");
        assert!(!is_reparse(&src), "nothing was renamed");
        assert!(src.join("a.txt").exists());
        std::fs::remove_file(tgt.join("stray.txt")).unwrap();
        assert!(copy_phase(&src.to_string_lossy(), &tgt.to_string_lossy()).is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn the_probe_never_touches_an_existing_probe_named_file() {
        let tmp = crate::test_support::TempDir::new("migr-probe");
        let target = tmp.path().join("tgt");
        std::fs::create_dir_all(&target).unwrap();
        // A stale file with the historic probe name must survive a cutover.
        // It lives in the source so the copy diff stays green and the file
        // travels to the target like any other content.
        let src = seed_source(tmp.path());
        std::fs::write(src.join("remova_probe.tmp"), b"user data").unwrap();
        copy_phase(&src.to_string_lossy(), &target.to_string_lossy()).unwrap();
        let cut = cutover(&src.to_string_lossy(), &target.to_string_lossy());
        assert!(cut.ok, "{cut:?}");
        assert_eq!(
            std::fs::read(target.join("remova_probe.tmp")).unwrap(),
            b"user data",
            "the probe must not overwrite or delete an existing file"
        );
    }

    #[cfg(windows)]
    #[test]
    fn probe_handles_remove_temporary_files_on_read_failure_and_process_exit() {
        let tmp = crate::test_support::TempDir::new("migr-probe-interrupted");
        let source = tmp.subdir("source");
        let target = tmp.join("target");
        std::fs::write(source.join("data"), b"original").unwrap();
        std::fs::write(tmp.join("crash-fixture"), b"test").unwrap();
        let src = source.to_str().unwrap();
        let dst = target.to_str().unwrap();
        copy_phase(src, dst).unwrap();
        assert!(cutover(src, dst).ok);
        let absent = tmp.join("absent");
        assert!(
            write_through_probe_with(&source, &absent, |probe| assert!(probe.exists())).is_err()
        );
        assert_eq!(std::fs::read_dir(&target).unwrap().count(), 1);
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "migrate::tests::interrupted_migration_child",
                "--nocapture",
            ])
            .env(CRASH_FIXTURE_ENV, tmp.path())
            .env(CRASH_STAGE_ENV, "probe")
            .output()
            .unwrap();
        assert_eq!(child.status.code(), Some(CRASH_EXIT_CODE), "{child:?}");
        assert_eq!(std::fs::read_dir(&target).unwrap().count(), 1);
        assert!(rollback(src, dst).ok);
        assert_eq!(std::fs::read(source.join("data")).unwrap(), b"original");
    }

    #[cfg(windows)]
    #[test]
    fn failed_junction_creation_records_the_actual_compensation_outcome() {
        for obstruct_restore in [false, true] {
            let tmp = crate::test_support::TempDir::new("migr-compensation");
            let source = seed_source(tmp.path());
            let target = tmp.join("target");
            let src = source.to_str().unwrap();
            let dst = target.to_str().unwrap();
            copy_phase(src, dst).unwrap();
            let result = cutover_with_junction(
                src,
                dst,
                || {},
                |link, _| {
                    if obstruct_restore {
                        std::fs::create_dir(link).unwrap();
                        std::fs::write(link.join("foreign"), b"keep").unwrap();
                    }
                    Err("injected junction failure".into())
                },
                || {},
            );
            assert!(!result.ok);
            assert_eq!(result.rolled_back, !obstruct_restore);
            let expected = if obstruct_restore {
                "rollback_failed"
            } else {
                "rolled_back"
            };
            TEST_LEDGER.with_borrow(|rows| {
                assert_eq!(rows.last().unwrap(), &("cutover".into(), expected.into()))
            });
            if obstruct_restore {
                assert!(result.error.unwrap().contains("ROLLBACK FAILED"));
                assert!(backup_path(&source).join("a.txt").is_file());
                assert_eq!(std::fs::read(source.join("foreign")).unwrap(), b"keep");
            } else {
                assert!(source.join("a.txt").is_file());
                assert!(!backup_path(&source).exists());
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn finish_verification_refuses_a_silent_mismatch() {
        let tmp = crate::test_support::TempDir::new("migr-finish");
        let src = tmp.path().join("dbapp");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("db.sqlite"), b"0123456789").unwrap();
        std::fs::write(src.join("db.sqlite-wal"), b"wal").unwrap();
        let tgt = tmp.path().join("dbtgt");
        copy_phase(&src.to_string_lossy(), &tgt.to_string_lossy()).unwrap();
        let cut = cutover(&src.to_string_lossy(), &tgt.to_string_lossy());
        assert!(cut.ok, "{cut:?}");
        // A same-size, different-content target written before the junction
        // was created must block finish itself. The earlier version of this
        // test only called rollback, so a finish that accepted the mismatch
        // still passed.
        let tampered = tgt.join("db.sqlite");
        std::fs::write(&tampered, b"9876543210").unwrap();
        // Force the write strictly earlier than the junction so it cannot be
        // excused as a legitimate post-cutover application write.
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(600);
        set_file_modified(&tampered, old);
        let backup = tmp.path().join("dbapp.bak");
        let result = finish(&src.to_string_lossy(), &tgt.to_string_lossy(), true);
        assert!(
            result.is_err(),
            "finish must refuse a pre-cutover content mismatch: {result:?}"
        );
        assert!(backup.is_dir(), "the backup must survive the refusal");
        assert_eq!(
            std::fs::read(tgt.join("db.sqlite")).unwrap(),
            b"9876543210",
            "finish must not rewrite the target on refusal"
        );
        // The timestamp cannot prove that a post-cutover rewrite is safe.
        std::fs::write(&tampered, b"9876543210").unwrap();
        set_file_modified(&tampered, std::time::SystemTime::now());
        let refused = finish(&src.to_string_lossy(), &tgt.to_string_lossy(), true);
        assert!(
            refused.is_err() && backup.is_dir(),
            "a post-cutover write must preserve both copies: {refused:?}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn migration_preserves_new_file_times_but_does_not_sync_existing_times() {
        use std::os::windows::fs::OpenOptionsExt;
        use std::time::{Duration, UNIX_EPOCH};
        use windows::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_WRITE_ATTRIBUTES,
        };

        let tmp = crate::test_support::TempDir::new("migration-timestamps");
        let source = seed_source(tmp.path());
        let target = tmp.join("target");
        let src = source.to_str().unwrap();
        let dst = target.to_str().unwrap();
        let old = UNIX_EPOCH + Duration::from_secs(1_600_000_000);
        let changed = old + Duration::from_secs(3_600);
        let modified = |p: &Path| std::fs::metadata(p).unwrap().modified().unwrap();
        let first = source.join("a.txt");
        let untouched = source.join("sub").join("b.txt");
        set_file_modified(&first, old);
        let untouched_time = modified(&untouched);
        copy_phase(src, dst).unwrap();
        assert_eq!(modified(&target.join("a.txt")), old);

        set_file_modified(&first, changed);
        let late = source.join("late");
        std::fs::create_dir(&late).unwrap();
        std::fs::write(late.join("new.txt"), b"new").unwrap();
        set_file_modified(&late.join("new.txt"), changed);
        std::fs::OpenOptions::new()
            .access_mode(FILE_WRITE_ATTRIBUTES.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
            .open(&late)
            .unwrap()
            .set_modified(old)
            .unwrap();

        let switched = cutover(src, dst);
        assert!(switched.ok, "{switched:?}");
        assert_eq!(modified(&target.join("a.txt")), old);
        assert_eq!(modified(&target.join("sub").join("b.txt")), untouched_time);
        assert_eq!(modified(&target.join("late").join("new.txt")), changed);
        assert_ne!(modified(&target.join("late")), old);
        assert_eq!(std::fs::read(target.join("a.txt")).unwrap(), b"hello");

        let rolled_back = rollback(src, dst);
        assert!(rolled_back.ok, "{rolled_back:?}");
        assert!(!is_reparse(&source));
        assert_eq!(modified(&first), changed);
        assert_eq!(modified(&source.join("late")), old);
        assert_eq!(modified(&target.join("a.txt")), old);
        assert_eq!(
            std::fs::read(source.join("late").join("new.txt")).unwrap(),
            b"new"
        );
    }

    /// Set a file's modification time on Windows (used to separate a
    /// pre-cutover tamper from a legitimate post-cutover write).
    fn set_file_modified(path: &std::path::Path, when: std::time::SystemTime) {
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let file = std::fs::OpenOptions::new()
                .write(true)
                .share_mode(0x7)
                .open(path)
                .unwrap();
            file.set_modified(when).unwrap();
        }
        #[cfg(not(windows))]
        {
            let _ = (path, when);
        }
    }

    /// A same-sized foreign file cannot authorize a copy or a cutover.
    #[test]
    fn copy_and_cutover_preserve_an_unowned_populated_target() {
        let tmp = crate::test_support::TempDir::new("migr-heal");
        let src = tmp.path().join("app");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("db.sqlite"), b"0123456789").unwrap();
        let tgt = tmp.path().join("tgt");
        std::fs::create_dir_all(&tgt).unwrap();
        std::fs::write(tgt.join("db.sqlite"), b"9876543210").unwrap();
        std::fs::write(tgt.join("extra.txt"), b"independent data").unwrap();
        assert_eq!(state_of(&src, &tgt), MigrationState::Idle);
        assert!(copy_phase(&src.to_string_lossy(), &tgt.to_string_lossy()).is_err());
        let cutover = cutover(&src.to_string_lossy(), &tgt.to_string_lossy());
        assert_eq!(cutover.error.as_deref(), Some("migrate:copy_required"));
        assert_eq!(std::fs::read(tgt.join("db.sqlite")).unwrap(), b"9876543210");
        assert_eq!(
            std::fs::read(tgt.join("extra.txt")).unwrap(),
            b"independent data"
        );
    }

    #[cfg(windows)]
    #[test]
    fn plan_checks_local_admission_before_querying_capacity() {
        let tmp = crate::test_support::TempDir::new("migration_local_admission");
        let source = seed_source(tmp.path());
        // A relative input is enough to exercise the pre-IO path refusal.
        let target = Path::new("relative-target");
        let plan = plan_with_free(&source, target, || {
            panic!("must not query capacity for a refused path")
        });
        assert!(!plan.ok && !plan.free_space_known);
        assert!(plan
            .rejections
            .iter()
            .any(|value| value == "target_not_local_fixed"));
        if let Some(parent) = crate::yarn_classic::state_parent() {
            let protected = parent.join("Yarn.Remova-backup");
            let plan = plan_with_free(&source, &protected, || {
                panic!("must not inspect recovery storage")
            });
            assert!(plan
                .rejections
                .iter()
                .any(|value| value == "target_protected_tree"));
        }
    }

    #[cfg(windows)]
    #[test]
    fn fresh_copy_holds_the_destination_parent_during_capacity_check() {
        let temp = crate::test_support::TempDir::new("migration_held_parent");
        let source = seed_source(temp.path());
        let parent = temp.subdir("destination");
        let target = parent.join("new");
        let result = copy_phase_before_pin(
            source.to_str().unwrap(),
            target.to_str().unwrap(),
            || {},
            |path| {
                assert_eq!(path, parent);
                assert!(!target.exists());
                assert!(std::fs::rename(&parent, temp.join("unselected")).is_err());
                Some(100_000)
            },
        );
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(
            std::fs::read(target.join("a.txt")).unwrap(),
            std::fs::read(source.join("a.txt")).unwrap()
        );
        assert!(!temp.join("unselected").exists());
    }

    #[cfg(windows)]
    #[test]
    fn source_links_are_refused_during_planning_and_before_destination_creation() {
        let temp = crate::test_support::TempDir::new("migration_source_link");
        let source = seed_source(temp.path());
        let linked = temp.subdir("ordinary-folder");
        let destination = temp.join("new");
        make_junction(&source.join("link"), &linked).unwrap();
        let from = source.to_str().unwrap();
        let to = destination.to_str().unwrap();
        assert_eq!(plan(from, to).rejections, ["source_child_reparse"]);
        assert!(copy_phase(from, to).is_err());
        assert!(!destination.exists());
    }

    #[cfg(windows)]
    #[test]
    fn junction_command_has_fixed_safe_startup_settings() {
        assert_eq!(&JUNCTION_ARGS[..4], &["/d", "/e:on", "/v:off", "/c"]);
        assert!(supported_filesystem("NTFS"));
        assert!(!supported_filesystem("ReFS"));
    }

    #[cfg(windows)]
    #[test]
    fn cutover_rechecks_archive_content_before_publishing_the_junction() {
        let temp = crate::test_support::TempDir::new("migration_late_archive_write");
        let source = seed_source(temp.path());
        let target = temp.join("target with spaces");
        let from = source.to_str().unwrap();
        let to = target.to_str().unwrap();
        copy_phase(from, to).unwrap();
        let backup = backup_path(&source);
        let report = cutover_with(from, to, || {
            std::fs::write(backup.join("a.txt"), b"late write").unwrap();
        });
        assert!(!report.ok && report.rolled_back, "{report:?}");
        assert!(!backup.exists());
        assert!(!is_reparse(&source));
        assert_eq!(std::fs::read(source.join("a.txt")).unwrap(), b"late write");
    }

    #[cfg(windows)]
    #[test]
    fn resumed_copy_refuses_a_replacement_before_writing_payload() {
        let temp = crate::test_support::TempDir::new("migration_recheck_identity");
        let source = seed_source(temp.path());
        let target = temp.subdir("target");
        receipt::Receipt::new(&source, &target)
            .unwrap()
            .save(&target)
            .unwrap();
        let replaced = std::cell::Cell::new(false);
        let result = copy_phase_before_pin(
            &source.to_string_lossy(),
            &target.to_string_lossy(),
            || {
                if std::fs::rename(&target, temp.path().join("previous")).is_ok() {
                    std::fs::create_dir(&target).unwrap();
                    replaced.set(true);
                }
            },
            |_| {
                assert!(
                    !replaced.get(),
                    "capacity lookup requires both verified directories"
                );
                Some(100_000)
            },
        );
        if replaced.get() {
            assert_eq!(result.unwrap_err(), "migrate:copy_required");
            assert!(std::fs::read_dir(&target).unwrap().next().is_none());
        } else {
            result.unwrap();
            assert!(target.join("a.txt").is_file());
        }
        assert!(source.join("a.txt").is_file());
    }

    #[cfg(windows)]
    #[test]
    fn interrupted_copy_resumes_only_for_the_recorded_directories() {
        let tmp = crate::test_support::TempDir::new("migr-resume");
        let src = seed_source(tmp.path());
        let tgt = tmp.path().join("tgt");
        std::fs::create_dir(&tgt).unwrap();
        receipt::Receipt::new(&src, &tgt)
            .unwrap()
            .save(&tgt)
            .unwrap();
        std::fs::copy(src.join("a.txt"), tgt.join("a.txt")).unwrap();
        let abandoned = crate::fsutil::atomic_tmp_path(&tgt);
        std::fs::write(&abandoned, b"unfinished file outside target").unwrap();
        assert_eq!(state_of(&src, &tgt), MigrationState::CopyPending);
        copy_phase(&src.to_string_lossy(), &tgt.to_string_lossy()).unwrap();
        assert_eq!(state_of(&src, &tgt), MigrationState::Copied);
        assert_eq!(
            std::fs::read(&abandoned).unwrap(),
            b"unfinished file outside target"
        );
        std::fs::rename(&tgt, tmp.path().join("previous")).unwrap();
        std::fs::create_dir(&tgt).unwrap();
        std::fs::write(tgt.join("a.txt"), b"replaced directory").unwrap();
        assert_eq!(state_of(&src, &tgt), MigrationState::Idle);
        assert!(copy_phase(&src.to_string_lossy(), &tgt.to_string_lossy()).is_err());
        assert_eq!(
            std::fs::read(tgt.join("a.txt")).unwrap(),
            b"replaced directory"
        );
    }

    #[cfg(windows)]
    #[test]
    fn cutover_refuses_directory_identity_changes_before_top_up() {
        for replace_source in [false, true] {
            let tmp = crate::test_support::TempDir::new("migr-top-up-identity");
            let src = seed_source(tmp.path());
            let tgt = tmp.join("target");
            let source = src.to_str().unwrap();
            let target = tgt.to_str().unwrap();
            copy_phase(source, target).unwrap();
            std::fs::write(src.join("new.txt"), b"fixture").unwrap();
            let replaced = if replace_source { &src } else { &tgt };
            let previous = tmp.join("previous");

            let report = cutover_with_junction(
                source,
                target,
                || unreachable!(),
                make_junction,
                || {
                    std::fs::rename(replaced, &previous).unwrap();
                    std::fs::create_dir(replaced).unwrap();
                },
            );
            assert!(!report.ok);
            assert!(report.error.unwrap().contains("migrate:copy_required"));
            assert!(std::fs::read_dir(replaced).unwrap().next().is_none());
            assert!(!tgt.join("new.txt").exists());
            let original_source = if replace_source { &previous } else { &src };
            assert_eq!(
                std::fs::read(original_source.join("new.txt")).unwrap(),
                b"fixture"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn cutover_tops_up_new_files_but_preserves_conflicting_target_bytes() {
        let tmp = crate::test_support::TempDir::new("migr-top-up");
        let src = seed_source(tmp.path());
        let tgt = tmp.path().join("tgt");
        let source = src.to_string_lossy();
        let target = tgt.to_string_lossy();
        copy_phase(&source, &target).unwrap();
        std::fs::write(src.join("new.txt"), b"new file").unwrap();
        std::fs::write(tgt.join("a.txt"), b"target edit").unwrap();
        assert!(!cutover(&source, &target).ok);
        assert_eq!(std::fs::read(tgt.join("a.txt")).unwrap(), b"target edit");
        assert!(!tgt.join("new.txt").exists());
        std::fs::write(tgt.join("a.txt"), b"hello").unwrap();
        assert!(cutover(&source, &target).ok);
        assert_eq!(std::fs::read(tgt.join("new.txt")).unwrap(), b"new file");
    }

    #[cfg(windows)]
    #[test]
    fn migration_native_copy_cancels_during_transfer_without_publishing() {
        use std::sync::atomic::Ordering;

        let tmp = crate::test_support::TempDir::new("migr-copy-cancel");
        let source = tmp.path().join("source.bin");
        let target = tmp.path().join("target.bin");
        std::fs::write(&source, vec![42; 4 * 1024 * 1024]).unwrap();
        let saw_bytes = std::sync::atomic::AtomicBool::new(false);
        let parent = crate::fsutil::pin_target_readonly(tmp.path()).unwrap();
        let result = copy_new_file_cancellable(&source, &target, &parent, &|bytes| {
            if bytes > 0 {
                saw_bytes.store(true, Ordering::SeqCst);
                true
            } else {
                false
            }
        });
        assert!(saw_bytes.load(Ordering::SeqCst));
        assert_eq!(result.unwrap_err(), "migrate:cancelled");
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1);
        assert!(!target.exists());
    }

    #[cfg(windows)]
    #[test]
    fn migration_copy_preserves_named_streams_and_readonly_metadata() {
        let tmp = crate::test_support::TempDir::new("migr-copy-streams");
        let src = seed_source(tmp.path());
        let tgt = tmp.join("target");
        let original = src.join("a.txt");
        let stream = |root: &Path| format!("{}:fixture", root.join("a.txt").display());
        std::fs::write(stream(&src), b"named content").unwrap();
        let mut permissions = std::fs::metadata(&original).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&original, permissions).unwrap();

        copy_phase(src.to_str().unwrap(), tgt.to_str().unwrap()).unwrap();
        assert_eq!(std::fs::read(stream(&tgt)).unwrap(), b"named content");
        assert!(std::fs::metadata(tgt.join("a.txt"))
            .unwrap()
            .permissions()
            .readonly());
    }

    #[cfg(windows)]
    #[test]
    fn migration_copy_child_releases_the_temporary_file_on_process_exit() {
        const ENV: &str = "REMOVA_TEST_MIGRATION_COPY_EXIT";
        if let Some(path) = std::env::var_os(ENV) {
            let root = PathBuf::from(path);
            let parent = crate::fsutil::pin_target_readonly(&root).unwrap();
            copy_new_file_cancellable(
                &root.join("source"),
                &root.join("target"),
                &parent,
                &|bytes| {
                    if bytes > 0 {
                        std::process::exit(61);
                    }
                    false
                },
            )
            .unwrap();
            unreachable!("the child exits during the copy");
        }
        let tmp = crate::test_support::TempDir::new("migr-copy-exit");
        let source = tmp.join("source");
        let target = tmp.join("target");
        std::fs::write(&source, vec![42; 512 * 1024]).unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "migrate::tests::migration_copy_child_releases_the_temporary_file_on_process_exit",
            ])
            .env(ENV, tmp.path())
            .output()
            .unwrap();
        assert_eq!(child.status.code(), Some(61), "{child:?}");
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1);
        let parent = crate::fsutil::pin_target_readonly(tmp.path()).unwrap();
        copy_new_file_cancellable(&source, &target, &parent, &|_| false).unwrap();
        assert!(files_equal(&source, &target).unwrap());
    }

    #[cfg(windows)]
    #[test]
    fn finish_and_rollback_preserve_a_different_named_data_stream() {
        let tmp = crate::test_support::TempDir::new("migr-streams");
        let src = seed_source(tmp.path());
        let tgt = tmp.path().join("tgt");
        let source = src.to_string_lossy();
        let target = tgt.to_string_lossy();
        let stream = |root: &Path| format!("{}:fixture", root.join("a.txt").display());
        std::fs::write(stream(&src), b"original stream").unwrap();
        copy_phase(&source, &target).unwrap();
        assert!(cutover(&source, &target).ok);
        assert_eq!(std::fs::read(stream(&tgt)).unwrap(), b"original stream");
        std::fs::write(stream(&tgt), b"changed stream").unwrap();
        assert!(finish(&source, &target, true).is_err());
        assert!(!rollback(&source, &target).ok);
        assert!(is_reparse(&src));
        assert_eq!(
            std::fs::read(stream(&tmp.path().join("src-app.bak"))).unwrap(),
            b"original stream"
        );
    }

    #[cfg(windows)]
    #[test]
    fn rollback_preserves_the_junction_and_both_copies_when_live_data_changed() {
        let tmp = crate::test_support::TempDir::new("migr-rollback-diff");
        let src = seed_source(tmp.path());
        let tgt = tmp.path().join("tgt");
        let source = src.to_string_lossy();
        let target = tgt.to_string_lossy();
        copy_phase(&source, &target).unwrap();
        assert!(cutover(&source, &target).ok);
        std::fs::write(src.join("a.txt"), b"updated").unwrap();
        std::fs::write(src.join("new.txt"), b"new file").unwrap();
        let report = rollback(&source, &target);
        assert!(!report.ok && is_reparse(&src));
        assert_eq!(std::fs::read(src.join("a.txt")).unwrap(), b"updated");
        assert!(src.join("new.txt").is_file());
        assert_eq!(
            std::fs::read(tmp.path().join("src-app.bak").join("a.txt")).unwrap(),
            b"hello"
        );
        std::fs::write(src.join("a.txt"), b"hello").unwrap();
        std::fs::remove_file(src.join("new.txt")).unwrap();
        assert!(rollback(&source, &target).ok);
        assert!(!is_reparse(&src));
    }

    #[test]
    fn files_equal_tells_content_apart() {
        let tmp = crate::test_support::TempDir::new("migr-eq");
        let a = tmp.path().join("a");
        let b = tmp.path().join("b");
        std::fs::write(&a, b"same").unwrap();
        std::fs::write(&b, b"same").unwrap();
        assert!(files_equal(&a, &b).unwrap());
        std::fs::write(&b, b"sane").unwrap();
        assert!(
            !files_equal(&a, &b).unwrap(),
            "same length, different bytes"
        );
        std::fs::write(&b, b"same and more").unwrap();
        assert!(
            !files_equal(&a, &b).unwrap(),
            "a length difference is a difference"
        );
    }

    /// A plan whose free-space query failed refuses instead of silently
    /// skipping the capacity check; a known-but-tight target is refused too.
    #[test]
    fn a_plan_refuses_when_the_free_space_is_unknown_or_tight() {
        let tmp = crate::test_support::TempDir::new("migr-space");
        let src = seed_source(tmp.path());
        // A source of at least 2 KB so a 1 KB free target is genuinely tight.
        std::fs::write(src.join("big.bin"), vec![0u8; 4096]).unwrap();
        let tgt = tmp.path().join("tgt");
        let unknown = plan_with_free(&src, &tgt, || None);
        assert!(
            unknown
                .rejections
                .contains(&"target_space_unknown".to_string()),
            "{:?}",
            unknown.rejections
        );
        assert!(!unknown.ok);
        assert!(!unknown.free_space_known);
        let ok = plan_with_free(&src, &tgt, || Some(1 << 20));
        assert!(ok.ok, "{:?}", ok.rejections);
        assert!(ok.free_space_known);
        let tight = plan_with_free(&src, &tgt, || Some(1));
        assert!(
            tight
                .rejections
                .contains(&"target_not_enough_space".to_string()),
            "{:?}",
            tight.rejections
        );
        // The real plan() answers for a not-yet-created target through its
        // nearest existing ancestor: the normal planning flow (type a path
        // the copy will create) still gets a capacity check, not "unknown".
        #[cfg(windows)]
        {
            let fresh_target = tmp.path().join("deep").join("new-target");
            let planned = plan(&src.to_string_lossy(), &fresh_target.to_string_lossy());
            assert!(
                !planned
                    .rejections
                    .contains(&"target_space_unknown".to_string()),
                "{:?}",
                planned.rejections
            );
            assert!(planned.free_space_known);
        }
    }

    #[cfg(windows)]
    #[test]
    fn copy_space_covers_deep_streams_and_only_missing_files_on_resume() {
        let tmp = crate::test_support::TempDir::new("migr-deep-space");
        let src = seed_source(tmp.path());
        let tgt = tmp.subdir("target");
        let deep = (0..9).fold(src.clone(), |path, _| path.join("deep"));
        std::fs::create_dir_all(&deep).unwrap();
        let file = deep.join("data.bin");
        std::fs::write(&file, b"fixture").unwrap();
        let stream = format!("{}:fixture", file.display());
        std::fs::write(&stream, vec![0; 32 * 1024]).unwrap();
        let tight = plan_with_free(&src, &tgt, || Some(1));
        assert!(tight
            .rejections
            .iter()
            .any(|reason| reason == "target_not_enough_space"));
        assert!(tight.source_kb >= 32 && !tight.source_kb_capped);

        let source = src.to_str().unwrap();
        let target = tgt.to_str().unwrap();
        let refusal = copy_phase_before_pin(source, target, || {}, |_| Some(1)).unwrap_err();
        assert_eq!(refusal, "target_not_enough_space");
        assert!(std::fs::read_dir(&tgt).unwrap().next().is_none());
        copy_phase(source, target).unwrap();
        std::fs::write(src.join("added"), b"fixture").unwrap();
        let cluster_kb = crate::fsutil::local_allocation_unit(&tgt)
            .unwrap()
            .div_ceil(1024) as i64;
        copy_phase_before_pin(source, target, || {}, |_| Some(cluster_kb)).unwrap();
        assert_eq!(std::fs::read(tgt.join("added")).unwrap(), b"fixture");
    }

    #[cfg(windows)]
    #[test]
    fn directory_data_streams_are_reported_before_payload_copy() {
        for nested in [false, true] {
            let tmp = crate::test_support::TempDir::new("migr-directory-stream");
            let source = seed_source(tmp.path());
            let target = tmp.join("target");
            let with_stream = if nested {
                source.join("sub")
            } else {
                source.clone()
            };
            std::fs::write(
                format!("{}:fixture", with_stream.display()),
                b"directory stream",
            )
            .unwrap();
            let from = source.to_str().unwrap();
            let to = target.to_str().unwrap();
            assert_eq!(
                plan(from, to).rejections,
                ["source_directory_streams_unsupported"]
            );
            assert_eq!(
                copy_phase(from, to).unwrap_err(),
                "source_directory_streams_unsupported"
            );
            assert!(!target.exists());
        }
    }

    #[cfg(windows)]
    #[test]
    fn migration_checks_publication_support_before_writing_file_bytes() {
        use crate::restore::publish::{with_file_support_failure, FileSupportFailure};

        let tmp = crate::test_support::TempDir::new("migr-publication-support");
        let source = seed_source(tmp.path());
        let target = tmp.join("target");
        let from = source.to_str().unwrap();
        let to = target.to_str().unwrap();
        with_file_support_failure(FileSupportFailure::LegacyWindows, || {
            assert_eq!(
                plan(from, to).rejections,
                ["target_publication_unsupported"]
            );
            assert!(copy_phase(from, to).is_err());
            assert!(!target.exists());
        });

        let parent = crate::fsutil::pin_target_readonly(tmp.path()).unwrap();
        with_file_support_failure(FileSupportFailure::DispositionUnsupported, || {
            let error = copy_new_file_cancellable(&source.join("a.txt"), &target, &parent, &|_| {
                panic!("unsupported volumes cannot reach the stream writer")
            })
            .unwrap_err();
            assert_eq!(error, "target_publication_unsupported");
            assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1);
        });
    }

    #[cfg(windows)]
    #[test]
    fn a_directory_stream_added_after_copy_blocks_resume_and_cutover() {
        for nested in [false, true] {
            let tmp = crate::test_support::TempDir::new("migr-resume-directory-stream");
            let source = seed_source(tmp.path());
            let target = tmp.join("target");
            let from = source.to_str().unwrap();
            let to = target.to_str().unwrap();
            copy_phase(from, to).unwrap();
            let with_stream = if nested {
                source.join("sub")
            } else {
                source.clone()
            };
            std::fs::write(
                format!("{}:fixture", with_stream.display()),
                b"directory stream",
            )
            .unwrap();
            std::fs::write(source.join("new.txt"), b"new data").unwrap();
            let refusal = "source_directory_streams_unsupported";
            assert_eq!(plan(from, to).rejections, [refusal]);
            assert_eq!(copy_phase(from, to).unwrap_err(), refusal);
            let report = cutover(from, to);
            assert!(!report.ok);
            assert!(report.error.unwrap().contains(refusal));
            assert!(!target.join("new.txt").exists());
            assert!(!super::backup_path(&source).exists());
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_resume_accepts_equivalent_separator_spellings() {
        let tmp = crate::test_support::TempDir::new("migr-resume-separators");
        let source = seed_source(tmp.path());
        let target = tmp.subdir("target");
        receipt::Receipt::new(&source, &target)
            .unwrap()
            .save(&target)
            .unwrap();
        let alias = PathBuf::from(format!("{}\\\\TARGET", tmp.path().display()));
        assert_eq!(state_of(&source, &alias), MigrationState::CopyPending);
        let from = source.to_str().unwrap();
        let to = alias.to_str().unwrap();
        assert!(plan(from, to).ok);
        copy_phase(from, to).unwrap();
        assert_eq!(state_of(&source, &target), MigrationState::Copied);
        assert!(cutover(from, target.to_str().unwrap()).ok);
        assert!(rollback(from, to).ok);
        assert_eq!(std::fs::read_dir(tmp.join("receipts")).unwrap().count(), 1);
    }

    /// The copy runs the same server-side admission: an IPC caller cannot aim
    /// it at arbitrary paths, and nothing is written on a refusal.
    #[test]
    fn copy_phase_refuses_an_unadmitted_target() {
        let tmp = crate::test_support::TempDir::new("migr-copyrefuse");
        let src = seed_source(tmp.path());
        let protected = program_data_root().join("Remova").join("migr-refuse-test");
        let err = copy_phase(&src.to_string_lossy(), &protected.to_string_lossy()).unwrap_err();
        assert!(err.contains("target_protected_tree"), "{err}");
        assert!(!protected.exists(), "nothing was written");
    }

    /// A source reached through a junction would make every phase operate on
    /// the link destination: admission refuses it.
    #[cfg(windows)]
    #[test]
    fn admission_refuses_a_source_behind_a_junction() {
        let tmp = crate::test_support::TempDir::new("migr-ancestor");
        let real = tmp.path().join("real");
        std::fs::create_dir_all(real.join("inner")).unwrap();
        std::fs::write(real.join("inner").join("f.txt"), b"x").unwrap();
        mkjunction(&tmp.path().join("linked"), &real);
        let through = tmp.path().join("linked").join("inner");
        let roots = triage_roots_away(tmp.path());
        let rej = check_admission(&through, &tmp.path().join("tgt"), &roots, false);
        assert!(
            rej.contains(&"source_ancestor_reparse".to_string())
                || rej.contains(&"source_not_local_fixed".to_string()),
            "{rej:?}"
        );
    }

    /// A backup file the app rewrote through the junction after the cutover
    /// legitimately differs from its backup copy; finish still accepts it.
    #[cfg(windows)]
    #[test]
    fn finish_refuses_a_newer_directory_in_place_of_a_file() {
        let tmp = crate::test_support::TempDir::new("migr-rewrite");
        let src = seed_source(tmp.path());
        let tgt = tmp.path().join("tgt");
        copy_phase(&src.to_string_lossy(), &tgt.to_string_lossy()).unwrap();
        let cut = cutover(&src.to_string_lossy(), &tgt.to_string_lossy());
        assert!(cut.ok, "{cut:?}");
        std::fs::remove_file(tgt.join("a.txt")).unwrap();
        std::fs::create_dir(tgt.join("a.txt")).unwrap();
        let fin = finish(&src.to_string_lossy(), &tgt.to_string_lossy(), true);
        assert!(fin.is_err());
        assert_eq!(
            std::fs::read(tmp.path().join("src-app.bak").join("a.txt")).unwrap(),
            b"hello"
        );
        assert!(tgt.join("a.txt").is_dir());
    }

    /// A target file that vanished after the cutover is not landed: finish
    /// refuses, the backup survives, and rollback remains available.
    #[cfg(windows)]
    #[test]
    fn finish_refuses_a_file_missing_from_the_target_and_keeps_the_backup() {
        let tmp = crate::test_support::TempDir::new("migr-missing");
        let src = seed_source(tmp.path());
        let tgt = tmp.path().join("tgt");
        copy_phase(&src.to_string_lossy(), &tgt.to_string_lossy()).unwrap();
        let cut = cutover(&src.to_string_lossy(), &tgt.to_string_lossy());
        assert!(cut.ok, "{cut:?}");
        std::fs::remove_file(tgt.join("sub").join("b.txt")).unwrap();
        let err = finish(&src.to_string_lossy(), &tgt.to_string_lossy(), true)
            .expect_err("a missing target file must refuse the finish");
        assert!(
            err.contains("sub\\b.txt"),
            "the missing file is named: {err}"
        );
        assert!(tmp.path().join("src-app.bak").join("a.txt").exists());
        let rb = rollback(&src.to_string_lossy(), &tgt.to_string_lossy());
        assert!(
            !rb.ok && is_reparse(&src),
            "diverged copies must remain accessible: {rb:?}"
        );
        std::fs::copy(
            tmp.path().join("src-app.bak").join("sub").join("b.txt"),
            tgt.join("sub").join("b.txt"),
        )
        .unwrap();
        assert!(rollback(&src.to_string_lossy(), &tgt.to_string_lossy()).ok);
    }

    /// The junction must point at the stated target before the backup may be
    /// dropped; a redirected junction refuses the finish and keeps the backup.
    #[cfg(windows)]
    #[test]
    fn finish_refuses_when_the_junction_points_elsewhere() {
        let tmp = crate::test_support::TempDir::new("migr-redirect");
        let src = seed_source(tmp.path());
        let tgt = tmp.path().join("tgt");
        copy_phase(&src.to_string_lossy(), &tgt.to_string_lossy()).unwrap();
        let cut = cutover(&src.to_string_lossy(), &tgt.to_string_lossy());
        assert!(cut.ok, "{cut:?}");
        let other = tmp.path().join("elsewhere");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::remove_dir(&src).unwrap();
        mkjunction(&src, &other);
        let err = finish(&src.to_string_lossy(), &tgt.to_string_lossy(), true).unwrap_err();
        assert!(err.contains("pointing elsewhere"), "{err}");
        assert!(
            tmp.path().join("src-app.bak").join("a.txt").exists(),
            "the backup is untouched"
        );
    }

    /// A database companion can hold unique data after the other copy changes.
    #[cfg(windows)]
    #[test]
    fn finish_preserves_a_missing_sqlite_companion() {
        let tmp = crate::test_support::TempDir::new("migr-companion");
        let src = tmp.path().join("dbapp");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("db.sqlite"), b"SQLite format 3\x00real db bytes").unwrap();
        std::fs::write(src.join("db.sqlite-wal"), b"wal bytes").unwrap();
        let tgt = tmp.path().join("dbtgt");
        copy_phase(&src.to_string_lossy(), &tgt.to_string_lossy()).unwrap();
        let cut = cutover(&src.to_string_lossy(), &tgt.to_string_lossy());
        assert!(cut.ok, "{cut:?}");
        std::fs::remove_file(tgt.join("db.sqlite-wal")).unwrap();
        let err = finish(&src.to_string_lossy(), &tgt.to_string_lossy(), true)
            .expect_err("a missing companion must block the finish");
        assert!(
            err.contains("db.sqlite-wal"),
            "the blocking file is named: {err}"
        );
        assert!(tmp.path().join("dbapp.bak").join("db.sqlite-wal").is_file());
    }

    /// A backup directory swapped for a reparse point is not this migration's
    /// copy of anything: finish and rollback both refuse it.
    #[cfg(windows)]
    #[test]
    fn destructive_phases_refuse_a_reparse_backup() {
        let tmp = crate::test_support::TempDir::new("migr-bakswap");
        let src = seed_source(tmp.path());
        let tgt = tmp.path().join("tgt");
        copy_phase(&src.to_string_lossy(), &tgt.to_string_lossy()).unwrap();
        let cut = cutover(&src.to_string_lossy(), &tgt.to_string_lossy());
        assert!(cut.ok, "{cut:?}");
        // Swap the backup for a junction pointing at a decoy.
        let bak = tmp.path().join("src-app.bak");
        let decoy = tmp.path().join("decoy");
        std::fs::rename(&bak, &decoy).unwrap();
        mkjunction(&bak, &decoy);
        let fin = finish(&src.to_string_lossy(), &tgt.to_string_lossy(), true);
        assert!(fin.is_err(), "finish must refuse a reparse backup");
        let rb = rollback(&src.to_string_lossy(), &tgt.to_string_lossy());
        assert!(!rb.ok, "rollback must refuse a reparse backup: {rb:?}");
        assert!(decoy.join("a.txt").exists(), "the decoy was never touched");
    }

    /// With a pending reboot (1641) every destructive entry fails closed —
    /// finish and rollback are no exceptions to that pairing.
    #[test]
    fn a_pending_reboot_blocks_finish_and_rollback() {
        crate::executor::reboot::reset_for_test();
        crate::executor::reboot::mark_pending("source\u{0}key\u{0}App");
        let err = finish(r"C:\no-such-app", r"D:\no-such-target", true).unwrap_err();
        assert_eq!(err, crate::executor::reboot::PENDING_MESSAGE);
        let rolled = rollback(r"C:\no-such-app", r"D:\no-such-target");
        assert!(!rolled.ok);
        assert_eq!(
            rolled.message.as_deref(),
            Some(crate::executor::reboot::PENDING_MESSAGE)
        );
        crate::executor::reboot::reset_for_test();
    }
}
