//! Disk usage radar — read-only top-level directory sizes for "what ate the drive".
//! Never deletes; UI only opens paths / links to uninstall.
//! Supports every local fixed drive; system drive keeps the well-known root view.

use crate::constants::DISK_RADAR_TOP_N;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DirSizeRow {
    pub path: String,
    pub name: String,
    pub size_kb: i64,
    pub parent: String,
    /// The walk was cut short — by the entry budget, the depth cap, the queue
    /// cap or an unreadable level — so size is a floor. A cancelled scan also
    /// marks rows this way internally, but the cancelled call returns an error
    /// before any row reaches the caller: `capped` is only observable on
    /// successful returns.
    #[serde(default)]
    pub capped: bool,
    /// Entries actually inspected for this row; with `capped`, the floor was
    /// taken after this many entries.
    #[serde(default)]
    pub scanned: u64,
    /// True for a listed root's own total ("where did the drive go at this
    /// root"), false for a single child directory. Same shape, different scope:
    /// the UI labels the difference.
    #[serde(default)]
    pub aggregate: bool,
}

/// One local fixed drive available to the radar.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriveInfo {
    /// Uppercase letter without colon, e.g. `C`.
    pub letter: String,
    pub free_gb: f64,
    pub total_gb: f64,
    pub is_system: bool,
}

fn system_drive_letter() -> String {
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let drive = drive.trim_end_matches('\\').to_uppercase();
    drive.chars().next().unwrap_or('C').to_string()
}

pub(crate) fn system_drive_roots() -> Vec<PathBuf> {
    let letter = system_drive_letter();
    let root = PathBuf::from(format!("{letter}:\\"));
    vec![
        root.join("Users"),
        root.join("Program Files"),
        root.join("Program Files (x86)"),
        root.join("ProgramData"),
        root.join("Windows"),
    ]
}

fn drive_root(letter: char) -> PathBuf {
    PathBuf::from(format!("{}:\\", letter.to_ascii_uppercase()))
}

fn disk_space_of(root: &str) -> Option<(f64, f64)> {
    disk_bytes(root).map(|(total, free)| (total as f64 / 1e9, free as f64 / 1e9))
}

pub(crate) fn disk_bytes(root: &str) -> Option<(u64, u64)> {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let root_nul = format!("{root}\0");
        let wide: Vec<u16> = root_nul.encode_utf16().collect();
        let mut free = 0u64;
        let mut total = 0u64;
        let mut total_free = 0u64;
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR(wide.as_ptr()),
                Some(&mut free),
                Some(&mut total),
                Some(&mut total_free),
            )
        };
        if ok.is_err() {
            return None;
        }
        Some((total, free))
    }
    #[cfg(not(windows))]
    {
        let _ = root;
        None
    }
}

pub fn is_local_fixed_drive(letter: char) -> bool {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::GetDriveTypeW;
        // DRIVE_FIXED == 3 (winbase.h). windows-rs 0.58 path for the const varies.
        const DRIVE_FIXED: u32 = 3;
        let root = format!("{}:\\\0", letter.to_ascii_uppercase());
        let wide: Vec<u16> = root.encode_utf16().collect();
        let ty = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
        ty == DRIVE_FIXED
    }
    #[cfg(not(windows))]
    {
        let _ = letter;
        false
    }
}

pub(crate) fn volume_id(letter: char) -> Option<String> {
    if !letter.is_ascii_alphabetic() || !is_local_fixed_drive(letter) {
        return None;
    }
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::GetVolumeNameForVolumeMountPointW;
        let root = crate::fsutil::to_wide(&format!("{}:\\", letter.to_ascii_uppercase()));
        let mut name = [0u16; 64];
        unsafe { GetVolumeNameForVolumeMountPointW(PCWSTR(root.as_ptr()), &mut name) }.ok()?;
        let end = name.iter().position(|&word| word == 0)?;
        (end > 0).then(|| String::from_utf16_lossy(&name[..end]).to_ascii_lowercase())
    }
    #[cfg(not(windows))]
    None
}

/// Local fixed drives (skip CD / network / removable shapes via GetDriveType).
pub fn list_local_drives() -> Vec<DriveInfo> {
    let sys = system_drive_letter();
    let mut out = Vec::new();
    for c in b'A'..=b'Z' {
        let letter = c as char;
        if !is_local_fixed_drive(letter) {
            continue;
        }
        let root = format!("{letter}:\\");
        if !PathBuf::from(&root).is_dir() {
            continue;
        }
        let (total_gb, free_gb) = disk_space_of(&root).unwrap_or((0.0, 0.0));
        out.push(DriveInfo {
            letter: letter.to_string(),
            free_gb,
            total_gb,
            is_system: letter.to_ascii_uppercase().to_string() == sys,
        });
    }
    out
}

/// One resumable bounded walk over a subtree. Because it can stop and resume
/// where it left off, the budget can hand more entries to the largest
/// directories later without re-reading a prefix (a re-walk would burn budget
/// on entries already counted, which is how an earlier version starved the
/// largest directory and left most of the budget unused).
struct Walk {
    /// (levels below this directory that may still be read, its entries)
    stack: Vec<(u32, std::fs::ReadDir)>,
    /// An entry read while the last slice ran out. The next slice charges and
    /// processes it, so nothing is dropped and the walk can still observe the
    /// end of its level when that entry was the last one.
    pending: Option<(u32, std::fs::DirEntry)>,
    bytes: i64,
    inspected: u64,
    finished: bool,
    capped: bool,
}

enum WalkStart {
    Walk(Box<Walk>),
    /// A junction/symlink: a pointer to storage counted where it lives.
    Reparse,
    /// Exists but cannot be enumerated: a floor, not a zero total.
    Unreadable,
}

/// Per-child state in `root_walk`.
enum ChildWalk {
    Walk(Box<Walk>),
    /// A reparse child: not this root's storage, not a row.
    Reparse,
    /// Never opened because the budget ran out or the scan was cancelled
    /// while classifying. Listed as a 0-byte floor instead of paying a stat
    /// and a directory handle that no walk will ever use.
    Unmeasured,
}

// Test-only count of `start_walk` calls that actually opened a directory, so
// tests can observe "no walk was opened" instead of inferring it from row
// shapes that other paths could produce too. Thread-local: tests run in
// parallel threads, and a walk is always opened on the caller's thread.
#[cfg(test)]
thread_local! {
    static WALKS_OPENED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn reset_walks_opened() {
    WALKS_OPENED.with(|c| c.set(0));
}

#[cfg(test)]
fn walks_opened() -> usize {
    WALKS_OPENED.with(std::cell::Cell::get)
}

fn start_walk(root: &std::path::Path, max_depth: u32) -> WalkStart {
    // The parent already classified this entry with its own metadata read; the
    // extra `symlink_metadata` here is a deliberate re-check for the window
    // between that read and opening the directory (a swapped junction would
    // otherwise make the radar charge another drive's bytes to this one).
    if crate::fsutil::is_reparse_point(root) {
        return WalkStart::Reparse;
    }
    match std::fs::read_dir(root) {
        Ok(rd) => {
            #[cfg(test)]
            WALKS_OPENED.with(|c| c.set(c.get() + 1));
            WalkStart::Walk(Box::new(Walk {
                stack: vec![(max_depth, rd)],
                pending: None,
                bytes: 0,
                inspected: 0,
                finished: false,
                capped: false,
            }))
        }
        Err(_) => WalkStart::Unreadable,
    }
}

impl Walk {
    /// Consume up to `budget` entries, resuming where the last call stopped.
    ///
    /// `capped` is a *permanent* cut: a cancelled scan, a depth level that was
    /// not descended, or an entry that could not be read. A spent slice is only
    /// a pause — the water-filling loop hands the walk another slice later, so
    /// marking it here would leave a finished directory labelled as a floor.
    /// When a slice runs out, one last read is made without charging the pool:
    /// an exhausted iterator finishes the walk honestly, and a real entry is
    /// cached for the next slice instead of being dropped (otherwise a
    /// directory whose last entry lands exactly on the boundary could never be
    /// proven complete). `finished` — the stack emptied — is the only proof of
    /// a total; anything else is a floor through `is_floor`.
    fn advance(&mut self, budget: &mut u64, progress: &mut WalkProgress) {
        loop {
            let (depth_left, item) = match self.pending.take() {
                Some((depth, ent)) => {
                    // The free end-of-level probe read this entry without a
                    // slice; the slice that consumes it pays for it, so the
                    // pool and the entry count stay exact.
                    if *budget == 0 {
                        self.pending = Some((depth, ent));
                        return;
                    }
                    *budget -= 1;
                    self.inspected += 1;
                    progress.tick();
                    (depth, Ok::<std::fs::DirEntry, std::io::Error>(ent))
                }
                None => {
                    let Some(top) = self.stack.len().checked_sub(1) else {
                        self.finished = true;
                        return;
                    };
                    if crate::scan_task::cancelled() {
                        self.capped = true;
                        return;
                    }
                    if *budget == 0 {
                        // One free look for the end of the level: an exhausted
                        // iterator finishes the walk honestly, and a real entry
                        // is cached for the next slice instead of being lost.
                        match self.stack[top].1.next() {
                            None => {
                                self.stack.pop();
                                continue;
                            }
                            Some(Err(_)) => {
                                self.capped = true;
                                return;
                            }
                            Some(Ok(ent)) => {
                                let depth = self.stack[top].0;
                                // Charged by the slice that resumes this walk.
                                self.pending = Some((depth, ent));
                                return;
                            }
                        }
                    }
                    let depth = self.stack[top].0;
                    match self.stack[top].1.next() {
                        None => {
                            self.stack.pop();
                            continue;
                        }
                        Some(Err(_)) => {
                            *budget -= 1;
                            self.inspected += 1;
                            progress.tick();
                            self.capped = true;
                            continue;
                        }
                        Some(Ok(ent)) => {
                            *budget -= 1;
                            self.inspected += 1;
                            progress.tick();
                            (depth, Ok(ent))
                        }
                    }
                }
            };
            let item = match item {
                Ok(ent) => ent,
                Err(_) => {
                    self.capped = true;
                    continue;
                }
            };
            let Ok(meta) = item.metadata() else {
                self.capped = true;
                continue;
            };
            if crate::fsutil::is_reparse_metadata(&meta) {
                continue;
            }
            if meta.is_dir() {
                // Files of this level are counted; a directory one level deeper
                // is where the walk stops, matching the old recursion (the
                // level below stays unmeasured).
                if depth_left <= 1 {
                    self.capped = true;
                    continue;
                }
                match std::fs::read_dir(item.path()) {
                    Ok(sub) => self.stack.push((depth_left - 1, sub)),
                    Err(_) => self.capped = true,
                }
            } else if meta.is_file() {
                self.bytes += meta.len() as i64;
            }
        }
    }

    /// True when the measured size is a floor rather than a total.
    fn is_floor(&self) -> bool {
        self.capped || !self.finished
    }
}

/// One-shot walk of a subtree with a fixed budget (test helper: the product
/// path drives the resumable `Walk` directly so the budget can be re-shared).
#[cfg(test)]
fn walk_subtree(root: &std::path::Path, max_depth: u32, budget: &mut u64) -> (i64, bool) {
    let mut progress = WalkProgress::new();
    match start_walk(root, max_depth) {
        WalkStart::Reparse => (0, false),
        WalkStart::Unreadable => (0, true),
        WalkStart::Walk(mut walk) => {
            walk.advance(budget, &mut progress);
            (walk.bytes, walk.is_floor())
        }
    }
}

/// Entries one radar call may inspect in total. A 300k-entry pass of read_dir
/// plus metadata measured 8–18 s on the maintainer machine (debug build, warm
/// cache; antivirus and slow disks make it worse), which is the most a panel
/// that opens by scanning may ask for; everything beyond that ends as a marked
/// floor.
const RADAR_CALL_BUDGET: u64 = 300_000;

/// Directory levels descended below a listed row. Nine levels reach the files
/// inside
/// `Users\<user>\AppData\Local\Google\Chrome\User Data\Default\Cache\Cache_Data`,
/// which is where Chrome and Edge keep their cache bytes; the entries of a
/// level-nine directory are still enumerated (files one level deeper are
/// counted), while descending further is not and ends as a marked floor.
const RADAR_MAX_DEPTH: u32 = 9;

/// Direct child directories queued for one root. A wider level is cut (the
/// kept subset is the alphabetically first names, so it does not depend on
/// read_dir order) and the aggregate becomes a floor; enumeration itself is
/// bounded by the entry budget, and only the cut subset opens directory
/// handles.
const RADAR_QUEUE_CAP: usize = 4096;

/// How often a walk reports progress. The panel polls "found" every 250ms; a
/// walk that never reports leaves it reading zero for the whole scan.
const RADAR_REPORT_EVERY: u64 = 4096;

/// Limits that keep one radar call predictable.
struct RadarLimits {
    /// Directory levels descended below a listed row. Nine levels reach the
    /// files inside a real browser cache; the entries of a level-nine
    /// directory are still enumerated (files one level deeper are counted),
    /// while descending further is not and ends as a marked floor.
    max_depth: u32,
    /// Rows kept per listed root; the final list is ranked again.
    row_cap: usize,
    /// Direct child directories queued for one root.
    queue_cap: usize,
}

/// Top view: each system root keeps twice the final cutoff so the combined
/// ranking still sees every candidate.
const RADAR_VISIT_LIMITS: RadarLimits = RadarLimits {
    max_depth: RADAR_MAX_DEPTH,
    row_cap: DISK_RADAR_TOP_N * 2,
    queue_cap: RADAR_QUEUE_CAP,
};

/// Drill-down: one parent lists at most the final cutoff, like the top view.
const RADAR_DRILL_LIMITS: RadarLimits = RadarLimits {
    max_depth: RADAR_MAX_DEPTH,
    row_cap: DISK_RADAR_TOP_N,
    queue_cap: RADAR_QUEUE_CAP,
};

/// Progress accounting shared by one call: counts inspected entries and ticks
/// the scan task often enough that the panel's "found" line moves during a long
/// walk instead of staying at zero.
struct WalkProgress {
    inspected: u64,
    next_report: u64,
    work: Option<crate::scan_task::WorkProgress>,
}

impl WalkProgress {
    fn new() -> Self {
        Self {
            inspected: 0,
            next_report: RADAR_REPORT_EVERY,
            work: None,
        }
    }

    fn tick(&mut self) {
        self.inspected += 1;
        if self.inspected >= self.next_report {
            self.next_report = self.inspected.saturating_add(RADAR_REPORT_EVERY);
            self.report("sizes");
        }
    }

    fn start_work(&mut self, total: usize, unit: crate::scan_task::WorkUnit) {
        self.work = Some(crate::scan_task::WorkProgress {
            completed: 0,
            total,
            unit,
        });
        self.report("sizes");
    }

    fn finish_work(&mut self, count: usize) {
        if let Some(work) = &mut self.work {
            work.completed += count;
            self.report("sizes");
        }
    }

    fn report(&self, stage: &'static str) {
        if let Some(work) = self.work {
            crate::scan_task::checkpoint_work(stage, self.inspected as usize, work);
        } else {
            crate::scan_task::checkpoint(stage, self.inspected as usize);
        }
    }
}

fn kb(bytes: i64) -> i64 {
    if bytes <= 0 {
        0
    } else {
        (bytes + 1023) / 1024
    }
}

/// Rank by size and keep at most `cap` rows. The path tie-break makes the order
/// deterministic; a floor row ranks by its measured value, and its marker says
/// the real size may be larger.
fn rank_rows(rows: &mut Vec<DirSizeRow>, cap: usize) {
    rows.sort_by(|a, b| b.size_kb.cmp(&a.size_kb).then_with(|| a.path.cmp(&b.path)));
    rows.truncate(cap);
}

/// One bounded walk over `root` that yields an aggregate row for the root
/// itself plus rows for its direct child directories. One traversal serves
/// both: every byte found below a child is attributed to that child's row and
/// summed into the root aggregate; files directly under the root only count
/// toward the aggregate.
///
/// Budget is handed out by water filling: every unfinished child gets an equal
/// share of what is left each round, so a small child finishes early and its
/// unused share flows to the largest ones. The walk therefore stops because the
/// budget is gone, not because the first child happened to be first.
///
/// `omitted` counts rows the caller will not see: rows dropped by the row cap.
/// A child that was never measured is listed as a 0-byte floor row instead, and
/// a level cut by `queue_cap` is reported through `capped` — its exact count is
/// not known.
fn root_walk(
    root: &std::path::Path,
    limits: &RadarLimits,
    budget: &mut u64,
    progress: &mut WalkProgress,
) -> (DirSizeRow, Vec<DirSizeRow>, u64) {
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.to_string_lossy().trim_end_matches('\\').to_string());
    let mut aggregate = DirSizeRow {
        path: root.to_string_lossy().into_owned(),
        name,
        size_kb: 0,
        parent: root
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
        capped: false,
        scanned: 0,
        aggregate: true,
    };
    // A reparse root is a pointer to storage counted where it lives; walking it
    // would attribute another drive's bytes to this one, and the resulting
    // aggregate row could not be drilled into (the allow-list refuses reparse
    // paths). Skip it and keep the row off the list.
    if crate::fsutil::is_reparse_point(root) {
        return (aggregate, Vec::new(), 0);
    }
    let Ok(rd) = std::fs::read_dir(root) else {
        // Unreadable root: report the row as an explicit floor, not silence.
        aggregate.capped = true;
        return (aggregate, Vec::new(), 0);
    };
    let start = progress.inspected;
    // Classify the level directly under the root: files sum into the aggregate,
    // child directories become one resumable walk each.
    let mut child_dirs: Vec<PathBuf> = Vec::new();
    let mut root_bytes: i64 = 0;
    for ent in rd {
        if crate::scan_task::cancelled() || *budget == 0 {
            aggregate.capped = true;
            break;
        }
        let Ok(ent) = ent else {
            // A level we could not enumerate is a floor, not a total.
            aggregate.capped = true;
            continue;
        };
        *budget -= 1;
        progress.tick();
        let Ok(meta) = ent.metadata() else {
            aggregate.capped = true;
            continue;
        };
        // A reparse child is a pointer to storage elsewhere (often another
        // drive); counting it here would double-count. Explorer's own size
        // column skips them too, so a skipped junction is the correct total.
        if crate::fsutil::is_reparse_metadata(&meta) {
            continue;
        }
        if meta.is_dir() {
            child_dirs.push(ent.path());
        } else if meta.is_file() {
            root_bytes += meta.len() as i64;
        }
    }
    // Deterministic order in two senses: the budget is shared in name order,
    // and a level wider than the queue cap keeps the alphabetically smallest
    // names instead of whichever read_dir happened to return first.
    // Cached key: a wide level would otherwise re-lowercase every path on
    // every comparison (fsutil::order_candidates uses the same shape).
    child_dirs.sort_by_cached_key(|p| p.to_string_lossy().to_lowercase());
    if child_dirs.len() > limits.queue_cap {
        child_dirs.truncate(limits.queue_cap);
        aggregate.capped = true;
    }
    // A single-root scan can measure real progress once the top level is
    // listed. A multi-root scan keeps a fixed denominator across roots.
    let track_folders = progress.work.is_none();
    if track_folders {
        progress.start_work(child_dirs.len(), crate::scan_task::WorkUnit::Folders);
    }
    // Open no child walk unless every queued child can still read at least
    // one entry: with a smaller pool all of them would be floors anyway, and
    // opening up to `queue_cap` directories nothing will read is pure cost.
    let defer = crate::scan_task::cancelled() || *budget <= child_dirs.len() as u64;
    let mut walks: Vec<(PathBuf, ChildWalk)> = child_dirs
        .into_iter()
        .map(|child| {
            // Cancellation is re-checked per child: a scan stopped after the
            // first walks were opened must not open the rest.
            if defer || crate::scan_task::cancelled() {
                // No pool (or no scan left): report the child as unmeasured
                // rather than opening a directory that nothing will read.
                return (child, ChildWalk::Unmeasured);
            }
            match start_walk(&child, limits.max_depth) {
                WalkStart::Walk(walk) => (child, ChildWalk::Walk(Box::new(*walk))),
                WalkStart::Reparse => (child, ChildWalk::Reparse),
                WalkStart::Unreadable => (
                    child,
                    ChildWalk::Walk(Box::new(Walk {
                        stack: Vec::new(),
                        pending: None,
                        bytes: 0,
                        inspected: 0,
                        finished: true,
                        capped: true,
                    })),
                ),
            }
        })
        .collect();
    if track_folders {
        let resolved = walks
            .iter()
            .filter(|(_, child)| match child {
                ChildWalk::Reparse => true,
                ChildWalk::Walk(walk) => walk.finished,
                ChildWalk::Unmeasured => false,
            })
            .count();
        progress.finish_work(resolved);
    }
    // Water filling: equal shares for every unfinished child, repeated until the
    // pool is empty or all children are fully measured.
    loop {
        let active: Vec<usize> = walks
            .iter()
            .enumerate()
            .filter(|(_, (_, child))| matches!(child, ChildWalk::Walk(w) if !w.finished))
            .map(|(i, _)| i)
            .collect();
        if active.is_empty() || *budget == 0 {
            break;
        }
        let share = (*budget / active.len() as u64).max(1);
        let mut spent_any = false;
        for &i in &active {
            if *budget == 0 {
                break;
            }
            let ChildWalk::Walk(walk) = &mut walks[i].1 else {
                continue;
            };
            let mut slice = share.min(*budget);
            let before = slice;
            walk.advance(&mut slice, progress);
            if track_folders && walk.finished {
                progress.finish_work(1);
            }
            let spent = before - slice;
            *budget = budget.saturating_sub(spent);
            spent_any |= spent > 0;
        }
        if !spent_any {
            break;
        }
    }
    let mut children: Vec<DirSizeRow> = Vec::new();
    let mut child_bytes_total: i64 = 0;
    for (path, child) in walks {
        let (bytes, inspected, floor) = match child {
            ChildWalk::Reparse => {
                // Reparse child: not part of this root's storage, not a row.
                continue;
            }
            ChildWalk::Unmeasured => {
                // Nothing was measured: a floor with no bytes.
                aggregate.capped = true;
                (0, 0, true)
            }
            ChildWalk::Walk(w) => {
                if w.is_floor() {
                    aggregate.capped = true;
                }
                (w.bytes, w.inspected, w.is_floor())
            }
        };
        child_bytes_total += bytes;
        let row = DirSizeRow {
            path: path.to_string_lossy().into_owned(),
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            size_kb: kb(bytes),
            parent: root.to_string_lossy().into_owned(),
            capped: floor,
            scanned: inspected,
            aggregate: false,
        };
        // An unreadable or unmeasured child is a floor worth showing; a
        // proven-empty one is not a row the user can act on.
        if row.size_kb > 0 || row.capped {
            children.push(row);
        }
    }
    // Rank the measured rows, then give leftover slots to unmeasured floors:
    // a directory we could not read has no bytes to rank by. When the measured
    // rows fill the cap, the floors are dropped and only counted in `omitted`
    // (the aggregate stays capped, so the UI still says the listing is not the
    // whole story).
    let total = children.len() as u64;
    let mut floors: Vec<DirSizeRow> = children
        .iter()
        .filter(|r| r.size_kb == 0)
        .cloned()
        .collect();
    let mut measured: Vec<DirSizeRow> = children.into_iter().filter(|r| r.size_kb > 0).collect();
    rank_rows(&mut measured, limits.row_cap);
    let room = limits.row_cap.saturating_sub(measured.len());
    floors.truncate(room);
    let kept = (measured.len() + floors.len()) as u64;
    measured.extend(floors);
    let omitted = total.saturating_sub(kept);
    aggregate.scanned = progress.inspected - start;
    aggregate.size_kb = kb(root_bytes + child_bytes_total);
    (aggregate, measured, omitted)
}

/// Top directories: system drive well-known roots, or one local drive's `X:\` children.
/// Each well-known root contributes its own aggregate row ("where did the
/// drive go at this root"); the aggregate rows are pinned ahead of the ranked
/// child rows and never compete with them for the cutoff.
pub fn top_dir_sizes_for_drive(letter: Option<char>) -> Vec<DirSizeRow> {
    top_dir_sizes_with_budget(letter, RADAR_CALL_BUDGET)
}

/// The top view with an explicit entry budget; the test suite injects a
/// small one so a real-disk assertion stays fast instead of scanning for
/// minutes through `RADAR_CALL_BUDGET`.
fn top_dir_sizes_with_budget(letter: Option<char>, budget_cap: u64) -> Vec<DirSizeRow> {
    if crate::scan_task::cancelled() {
        return Vec::new();
    }
    let sys = system_drive_letter()
        .chars()
        .next()
        .unwrap_or('C')
        .to_ascii_uppercase();
    let letter = letter.map(|c| c.to_ascii_uppercase()).unwrap_or(sys);
    // One row per listed root, kept apart from the ranked child rows: a root
    // total is the anchor of the view and must not be pushed out of the list by
    // another root's children.
    let mut totals: Vec<DirSizeRow> = Vec::new();
    let mut rows: Vec<DirSizeRow> = Vec::new();
    let mut progress = WalkProgress::new();
    // One budget for the whole call, shared by every root.
    let mut budget = budget_cap;
    if letter == sys {
        let roots: Vec<PathBuf> = system_drive_roots()
            .into_iter()
            .filter(|root| root.exists())
            .collect();
        let mut remaining = roots.len();
        progress.start_work(remaining, crate::scan_task::WorkUnit::Roots);
        for root in roots {
            if crate::scan_task::cancelled() {
                // A cancelled call never reaches the caller (`scan_task::run`
                // turns it into an error), but keep the same shape as the
                // normal path — root totals pinned, children ranked — so a
                // future caller cannot mistake an unranked partial list for
                // a final one.
                rank_rows(&mut rows, DISK_RADAR_TOP_N * 2);
                return assemble_top(totals, rows);
            }
            // Give every remaining root a fair share of what is left; an
            // unused share flows only to the roots after this one, never back
            // to an earlier root. (Within a root the children are water-filled,
            // see `root_walk`.)
            let share = budget / (remaining.max(1) as u64);
            remaining = remaining.saturating_sub(1);
            let mut root_budget = share;
            let (aggregate, child_rows, _) =
                root_walk(&root, &RADAR_VISIT_LIMITS, &mut root_budget, &mut progress);
            budget = budget.saturating_sub(share.saturating_sub(root_budget));
            // A capped zero-size root is an unreadable root: keep the row so
            // the UI can say the total is unknown instead of hiding the root.
            if aggregate.size_kb > 0 || aggregate.capped {
                totals.push(aggregate);
            }
            rows.extend(child_rows);
            progress.finish_work(1);
        }
        rank_rows(&mut rows, DISK_RADAR_TOP_N * 2);
    } else {
        let root = drive_root(letter);
        if root.is_dir() && is_local_fixed_drive(letter) {
            let (aggregate, child_rows, _) =
                root_walk(&root, &RADAR_VISIT_LIMITS, &mut budget, &mut progress);
            if aggregate.size_kb > 0 || aggregate.capped {
                totals.push(aggregate);
            }
            rows.extend(child_rows);
            rank_rows(&mut rows, DISK_RADAR_TOP_N);
        }
    }
    // The pinned totals compete on size among themselves (largest root first)
    // so the top of the list reads as a ranking; they still never compete with
    // the child rows for the cutoff.
    totals.sort_by(|a, b| b.size_kb.cmp(&a.size_kb).then_with(|| a.path.cmp(&b.path)));
    progress.report("finalizing");
    assemble_top(totals, rows)
}

/// Root totals come first — ordered largest-first by the caller — and never
/// compete with child rows for the cutoff; the ranked children follow. Both
/// parts are bounded (one row per listed root, plus the child cap), so the
/// list stays small.
fn assemble_top(mut totals: Vec<DirSizeRow>, mut rows: Vec<DirSizeRow>) -> Vec<DirSizeRow> {
    totals.append(&mut rows);
    totals
}

/// Back-compat default (system drive).
pub fn top_dir_sizes() -> Vec<DirSizeRow> {
    top_dir_sizes_for_drive(None)
}

fn is_drive_root_shape(norm: &str) -> bool {
    // `C:` or `C:\`
    let t = norm.trim_end_matches('\\');
    let b = t.as_bytes();
    b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// A drive root is browsable when it is the system drive or a local fixed
/// disk; CD-ROM / removable / network drives are out of scope. Pure so the
/// decision is testable without depending on the machine's drives.
fn drive_browsable(letter: char, sys: &str, local_fixed: bool) -> bool {
    letter.to_ascii_uppercase().to_string() == sys || local_fixed
}

/// True when `path` is browsable by the radar for its drive (read-only).
fn under_radar_roots(path: &str) -> bool {
    let raw = path.replace('/', "\\");
    // Traversal segments must never pass a prefix check (even if the path is missing
    // and canonicalize cannot resolve it).
    if raw.split('\\').any(|seg| seg == ".." || seg == ".") {
        return false;
    }
    // UNC / device / non-drive shapes are out of scope.
    if raw.starts_with("\\\\") || raw.contains("\\\\?\\") || raw.contains("\\\\.\\") {
        return false;
    }
    // Refuse remote/reparse shapes before canonicalize can follow them.
    if !crate::fsutil::is_local_drive_path(path) {
        return false;
    }
    // Canonicalize first so verbatim / 8.3 / substituted shapes resolve to the real root.
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| std::path::PathBuf::from(path));
    // Non-UTF-8 after canonicalize → refuse (no lossy prefix match).
    let Some(canon_s) = crate::fsutil::path_utf8(&canon) else {
        return false;
    };
    let mut norm = canon_s.trim_end_matches('\\').to_uppercase();
    // Strip Windows verbatim prefix (`\\?\`).
    if let Some(rest) = norm.strip_prefix(r"\\?\") {
        norm = rest.to_string();
    }
    // Must be a drive-rooted path: `X:\...`
    let b = norm.as_bytes();
    if !(b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':') {
        return false;
    }
    let letter = b[0] as char;
    let letter_up = letter.to_ascii_uppercase().to_string();
    let sys = system_drive_letter();
    if is_drive_root_shape(&norm) {
        // Drive root: system drive always; others only when local fixed.
        return drive_browsable(letter, &sys, is_local_fixed_drive(letter));
    }
    if letter_up == sys {
        for leaf in [
            "USERS",
            "PROGRAM FILES",
            "PROGRAM FILES (X86)",
            "PROGRAMDATA",
            "WINDOWS",
        ] {
            let root = format!("{sys}:\\{leaf}");
            if norm == root || norm.starts_with(&format!("{root}\\")) {
                return true;
            }
        }
        return false;
    }
    // Non-system local fixed drive: any folder under `X:\` (still read-only).
    is_local_fixed_drive(letter) && norm.starts_with(&format!("{letter_up}:\\"))
}

/// Drill-down result: the ranked children plus what the list does not show.
///
/// `omitted` counts rows the caller will not see: rows dropped by the row
/// cap, including 0-byte floor rows that no longer fit once measured rows
/// filled it. A floor row that does fit appears in the list as a 0-byte row;
/// a level cut by the queue cap is not counted here (the remaining count is
/// unknown) — it shows up as `capped`.
///
/// `capped` means the listing is not the whole story: the parent scan was cut
/// short, or a child could not be measured in full. Either way the UI must say
/// so instead of presenting the list as complete.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DirChildrenResult {
    pub rows: Vec<DirSizeRow>,
    #[serde(default)]
    pub omitted: u64,
    #[serde(default)]
    pub capped: bool,
}

/// Immediate children of `path`, ranked by size and capped like the top view
/// (for drill-down). The same dynamic-slice walk as the top view: a huge first
/// sibling cannot starve the rest of the listing, and the list is always in
/// descending size order rather than filesystem enumeration order.
pub fn list_dir_children(path: &str) -> Result<DirChildrenResult, String> {
    // Validate the path before any metadata probe: `is_dir()` on a UNC/device
    // path would contact the remote side before the allow-list rejects it.
    if path.trim().is_empty() {
        return Err("not a directory".into());
    }
    if !under_radar_roots(path.trim()) {
        return Err("path outside radar roots".into());
    }
    let p = PathBuf::from(path.trim());
    if !p.is_dir() {
        return Err("not a directory".into());
    }
    let mut budget = RADAR_CALL_BUDGET;
    let mut progress = WalkProgress::new();
    let (aggregate, mut rows, omitted) =
        root_walk(&p, &RADAR_DRILL_LIMITS, &mut budget, &mut progress);
    progress.report("finalizing");
    rank_rows(&mut rows, DISK_RADAR_TOP_N);
    Ok(DirChildrenResult {
        rows,
        omitted,
        capped: aggregate.capped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(tag: &str) -> crate::test_support::TempDir {
        crate::test_support::TempDir::new(&format!("radar-{tag}"))
    }

    fn progress() -> WalkProgress {
        WalkProgress::new()
    }

    /// Write `count` files of `size` bytes into `dir`.
    fn seed(dir: &std::path::Path, count: usize, size: usize) {
        std::fs::create_dir_all(dir).unwrap();
        for i in 0..count {
            std::fs::write(dir.join(format!("f{i:04}.bin")), vec![0u8; size]).unwrap();
        }
    }

    #[test]
    fn failed_directory_read_marks_radar_size_as_a_lower_bound() {
        let root = std::env::temp_dir().join(format!("remova-radar-io-{}", std::process::id()));
        std::fs::write(&root, b"not a directory").unwrap();
        assert_eq!(super::walk_subtree(&root, 3, &mut 20), (0, true));
        std::fs::remove_file(root).unwrap();
    }

    /// A junction is a pointer, not storage: neither a reparse root nor a
    /// reparse child contributes bytes, and a reparse root must not produce an
    /// aggregate row at all (its target belongs to another drive).
    #[test]
    #[cfg(windows)]
    fn radar_skips_junction_roots_and_child_junction_rows() {
        let root = fixture("junction");
        let target = root.path().join("target");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("data"), b"kept").unwrap();
        std::fs::create_dir(target.join("sub")).unwrap();
        std::fs::write(target.join("sub").join("more"), b"x").unwrap();
        let link = root.path().join("link");
        let status = std::process::Command::new(crate::regops::sys_tool("cmd.exe"))
            .args(["/c", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(super::walk_subtree(&link, 3, &mut 100), (0, false));
        // The junction root is skipped outright: the target lives elsewhere, so
        // counting it here would charge another drive's bytes to this one.
        let (junction_aggregate, junction_rows, _) =
            super::root_walk(&link, &RADAR_DRILL_LIMITS, &mut 1_000, &mut progress());
        assert!(junction_rows.is_empty());
        assert_eq!(junction_aggregate.size_kb, 0);
        assert!(!junction_aggregate.capped);
        // A real root lists the real child but never the junction.
        let (_, rows, _) = super::root_walk(
            root.path(),
            &RADAR_DRILL_LIMITS,
            &mut 1_000,
            &mut progress(),
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(super::walk_subtree(&target, 3, &mut 100), (5, false));
    }

    #[test]
    fn nested_small_files_are_rounded_only_once_and_caps_are_reported() {
        let root = fixture("bytes");
        for name in ["a", "b"] {
            seed(&root.path().join(name), 1, 1);
        }
        assert_eq!(super::walk_subtree(root.path(), 3, &mut 100), (2, false));
        assert!(
            super::walk_subtree(root.path(), 3, &mut 1).1,
            "an exhausted budget is a floor"
        );
    }

    /// The depth cap counts levels whose contents are read. Nine levels reach
    /// the files inside a real browser cache
    /// (`...\Default\Cache\Cache_Data\data.bin`); a shallower cap must say so
    /// instead of guessing.
    #[test]
    fn radar_depth_counts_a_browser_cache_file() {
        let root = fixture("depth");
        let row = root.path().join("Aaron");
        let cache = row
            .join("AppData")
            .join("Local")
            .join("Google")
            .join("Chrome")
            .join("User Data")
            .join("Default")
            .join("Cache")
            .join("Cache_Data");
        seed(&cache, 1, 4096);

        let mut budget = 1_000u64;
        assert_eq!(
            super::walk_subtree(&row, RADAR_MAX_DEPTH, &mut budget),
            (4096, false),
            "the cache file must be counted"
        );
        let mut shallow_budget = 1_000u64;
        assert_eq!(super::walk_subtree(&row, 3, &mut shallow_budget).0, 0);
        assert!(super::walk_subtree(&row, 3, &mut shallow_budget).1);
    }

    /// The walk wiring, not just the helper: a deep file below a listed child
    /// is counted through root_walk, and a shallow limit marks that child.
    #[test]
    fn root_walk_wires_the_depth_limit_into_child_walks() {
        let root = fixture("wiring");
        let child = root.path().join("child");
        let mut deep = child.clone();
        for i in 1..=7 {
            deep = deep.join(format!("l{i}"));
        }
        seed(&deep, 1, 8192);

        let mut budget = 1_000u64;
        let (_, rows, _) = super::root_walk(
            root.path(),
            &RADAR_VISIT_LIMITS,
            &mut budget,
            &mut progress(),
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].size_kb, 8, "the deep file is counted");
        assert!(!rows[0].capped);

        let shallow = RadarLimits {
            max_depth: 3,
            row_cap: 8,
            queue_cap: 32,
        };
        let mut shallow_budget = 1_000u64;
        let (_, shallow_rows, _) =
            super::root_walk(root.path(), &shallow, &mut shallow_budget, &mut progress());
        assert_eq!(shallow_rows.len(), 1);
        assert!(
            shallow_rows[0].capped,
            "the shallow walk says it is a floor"
        );
    }

    #[test]
    fn root_walk_reports_the_aggregate_and_children_together() {
        let root = fixture("aggregate");
        let top = root.path().join("Users");
        seed(&top.join("alice"), 1, 4096);
        seed(&top.join("bob"), 1, 4096);
        std::fs::create_dir_all(top.join("empty")).unwrap();
        std::fs::write(top.join("root-file.cfg"), vec![0u8; 100]).unwrap();
        let mut budget = 1_000u64;
        let (aggregate, rows, omitted) =
            super::root_walk(&top, &RADAR_VISIT_LIMITS, &mut budget, &mut progress());
        // 4096 + 4096 + 100 bytes = 8292 -> 9 KB, rounded once for the whole
        // aggregate; the empty child is not listed, files at the root level
        // count toward the aggregate only.
        assert_eq!(aggregate.size_kb, 9);
        assert!(aggregate.aggregate, "the root row is a total");
        assert_eq!(rows.len(), 2, "zero-size children are not listed");
        assert_eq!(omitted, 0);
        // 3 child dirs + 1 root file classified, plus one entry per child walk.
        assert_eq!(aggregate.scanned, 6);
        for row in &rows {
            assert_eq!(row.size_kb, 4);
            assert!(!row.capped);
            assert!(!row.aggregate);
            assert!(row.scanned > 0);
            assert_eq!(row.parent, top.to_string_lossy());
        }
        assert!(
            budget > 0,
            "unused budget is returned when every walk finished"
        );
    }

    /// An unreadable root is a floor with a visible row, not silence.
    #[test]
    fn root_walk_reports_an_unreadable_root_as_a_floor() {
        let root = fixture("unreadable");
        let file = root.path().join("not-a-directory");
        std::fs::write(&file, b"x").unwrap();
        let mut budget = 100u64;
        let (aggregate, rows, omitted) =
            super::root_walk(&file, &RADAR_DRILL_LIMITS, &mut budget, &mut progress());
        assert!(rows.is_empty());
        assert_eq!(omitted, 0);
        assert!(aggregate.capped, "an unreadable root is not a zero total");
        assert!(aggregate.aggregate);
        assert_eq!(aggregate.size_kb, 0);
    }

    /// A child whose walk was cut before it found a file is still a row: the
    /// user must be able to see that this directory exists and is unmeasured.
    #[test]
    fn root_walk_keeps_a_zero_byte_capped_child() {
        let root = fixture("zero-capped");
        let top = root.path().join("Users");
        let child = top.join("big");
        for i in 0..10 {
            std::fs::create_dir_all(child.join(format!("d{i}"))).unwrap();
        }
        let mut budget = 2u64;
        let (_, rows, _) =
            super::root_walk(&top, &RADAR_VISIT_LIMITS, &mut budget, &mut progress());
        assert_eq!(rows.len(), 1, "the unmeasured child is listed");
        assert_eq!(rows[0].size_kb, 0);
        assert!(rows[0].capped);
    }

    /// Capped rows rank by their measured value, the list is deterministic, and
    /// the cap is enforced.
    #[test]
    fn rank_rows_orders_by_size_and_truncates() {
        let row = |name: &str, size_kb: i64| DirSizeRow {
            path: format!(r"C:\{name}"),
            name: name.to_string(),
            size_kb,
            parent: r"C:\".to_string(),
            capped: false,
            scanned: 0,
            aggregate: false,
        };
        let mut rows = vec![row("b", 10), row("a", 10), row("big", 900), row("small", 1)];
        super::rank_rows(&mut rows, 3);
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["big", "a", "b"], "size desc, then path asc");
    }

    /// A pathologically wide level is cut, and the aggregate becomes a floor.
    /// The cut children are not in `omitted` (their number is unknown); the
    /// floor marker is what tells the caller the list is partial.
    #[test]
    fn root_walk_cuts_a_wide_level_and_marks_the_aggregate_capped() {
        let root = fixture("queue-cap");
        let top = root.path().join("Wide");
        for i in 0..6 {
            seed(&top.join(format!("c{i}")), 1, 4096);
        }
        let limits = RadarLimits {
            max_depth: 2,
            row_cap: 4,
            queue_cap: 3,
        };
        let mut budget = 1_000u64;
        let (aggregate, rows, omitted) =
            super::root_walk(&top, &limits, &mut budget, &mut progress());
        assert!(aggregate.capped, "a cut level is a floor");
        assert_eq!(rows.len(), 3, "only the queued children are walked");
        assert!(rows.iter().all(|r| !r.aggregate));
        assert_eq!(omitted, 0, "the cut happened at the queue, not at the rows");
    }

    /// More listed children than the row cap: the returned list is the largest
    /// rows, the omitted count accounts for the rest, and the aggregate still
    /// sums every walked child (not just the returned ones).
    #[test]
    fn root_walk_keeps_the_largest_rows_and_counts_the_rest_as_omitted() {
        let root = fixture("row-cap");
        let top = root.path().join("Users");
        for i in 1..=10u8 {
            seed(&top.join(format!("c{i:02}")), 1, i as usize * 1024);
        }
        let limits = RadarLimits {
            max_depth: 2,
            row_cap: 4,
            queue_cap: 32,
        };
        let mut budget = 10_000u64;
        let (aggregate, rows, omitted) =
            super::root_walk(&top, &limits, &mut budget, &mut progress());
        assert_eq!(rows.len(), 4);
        assert_eq!(
            rows.iter().map(|r| r.size_kb).collect::<Vec<_>>(),
            vec![10, 9, 8, 7]
        );
        assert_eq!(omitted, 6, "six walked children did not fit the cap");
        // The aggregate sums every child (1+..+10 KB), not only the returned
        // four: the root total must not shrink because the list was capped.
        assert_eq!(aggregate.size_kb, 55);
    }

    /// Water filling: a huge child keeps receiving the pool until the budget is
    /// gone instead of being frozen at its first equal share — the user-visible
    /// failure this allocation exists to prevent.
    #[test]
    fn root_walk_water_fills_the_largest_child() {
        let root = fixture("water-fill");
        let top = root.path().join("Users");
        seed(&top.join("aaa-big"), 100, 4096);
        seed(&top.join("zzz-small"), 1, 4096);
        let mut budget = 40u64;
        let (_, rows, _) =
            super::root_walk(&top, &RADAR_VISIT_LIMITS, &mut budget, &mut progress());
        let big = rows.iter().find(|r| r.name == "aaa-big").unwrap();
        let small = rows.iter().find(|r| r.name == "zzz-small").unwrap();
        // 2 classification entries + 38 of the 40-entry pool: the small child
        // finishes on its first share, and every later round goes to the big one.
        assert_eq!(big.scanned, 37);
        assert!(big.capped, "100 files do not fit a 40-entry budget");
        assert_eq!(small.scanned, 1);
        assert!(!small.capped);
        assert_eq!(budget, 0, "the pool is spent, not left idle");
    }

    /// The panel's "checked N" line comes from `WalkProgress` publishing to the
    /// scan task; without a report the counter stays at zero for the whole scan.
    #[test]
    fn walk_progress_publishes_the_checked_count_during_a_scan() {
        let id = crate::scan_task::begin().unwrap();
        let (before, after) = crate::scan_task::run(id, || {
            let mut p = WalkProgress::new();
            for _ in 0..(RADAR_REPORT_EVERY - 1) {
                p.tick();
            }
            let before = crate::scan_task::progress(id).map_or(0, |pr| pr.found);
            // Crossing the threshold is what pushes a report out.
            p.tick();
            let after = crate::scan_task::progress(id).map_or(0, |pr| pr.found);
            (before, after)
        })
        .unwrap();
        assert_eq!(before, 0, "no report before the first threshold");
        assert_eq!(
            after, RADAR_REPORT_EVERY as usize,
            "the checked count is published once the threshold is crossed"
        );
    }

    /// Sibling fairness: a late sibling still gets a first share before the big
    /// one consumes the pool.
    #[test]
    fn root_walk_gives_a_late_sibling_its_first_share() {
        let root = fixture("fair-first-share");
        let top = root.path().join("Users");
        seed(&top.join("aaa-big"), 10, 4096);
        seed(&top.join("zzz-small"), 2, 4096);
        let mut budget = 8u64;
        let (_, rows, _) =
            super::root_walk(&top, &RADAR_VISIT_LIMITS, &mut budget, &mut progress());
        let small = rows.iter().find(|r| r.name == "zzz-small").unwrap();
        assert!(
            small.size_kb > 0,
            "the late sibling must be measured before the pool runs dry"
        );
        assert!(!small.capped, "two files fit one share");
    }

    #[test]
    fn folder_progress_counts_finished_walks_even_when_the_budget_runs_out() {
        let fixture = fixture("progress-folders");
        let top = fixture.path();
        seed(&top.join("aaa-big"), 10, 4096);
        seed(&top.join("zzz-small"), 2, 4096);
        let id = crate::scan_task::begin().unwrap();
        let (report, capped) = crate::scan_task::run(id, || {
            let mut progress = WalkProgress::new();
            let (aggregate, _, _) = root_walk(top, &RADAR_VISIT_LIMITS, &mut 8, &mut progress);
            progress.report("finalizing");
            (crate::scan_task::progress(id).unwrap(), aggregate.capped)
        })
        .unwrap();
        assert!(capped);
        assert_eq!(report.found, 8);
        let work = report.work.unwrap();
        assert!(matches!(work.unit, crate::scan_task::WorkUnit::Folders));
        assert_eq!((work.completed, work.total), (1, 2));
    }

    /// The budget is shared across roots: a second root cannot reset it.
    #[test]
    fn radar_budget_is_shared_across_roots() {
        let root = fixture("shared-budget");
        for name in ["root-a", "root-b"] {
            seed(&root.path().join(name).join("child"), 1, 4096);
        }
        let mut shared = 3u64;
        let (first_aggregate, first, _) = super::root_walk(
            &root.path().join("root-a"),
            &RADAR_VISIT_LIMITS,
            &mut shared,
            &mut progress(),
        );
        assert_eq!(first.len(), 1);
        assert!(first_aggregate.size_kb > 0);
        let (second_aggregate, second, _) = super::root_walk(
            &root.path().join("root-b"),
            &RADAR_VISIT_LIMITS,
            &mut shared,
            &mut progress(),
        );
        assert!(
            second.iter().all(|r| r.size_kb == 0 && r.capped),
            "a second root must not reset the call-wide budget"
        );
        assert!(second_aggregate.capped, "a starved root reports a floor");
    }

    /// `list_dir_children` refuses blank paths and anything outside the radar
    /// allow-list — the only boundary on the drill-down IPC command.
    #[test]
    fn list_dir_children_rejects_blank_and_outside_paths() {
        assert!(list_dir_children("").is_err());
        assert!(list_dir_children("   ").is_err());
        // A path outside the radar roots on THIS machine's system drive: the
        // allow-list, not a missing directory, must be what refuses it.
        let outside = format!(r"{}:\Games\Steam", system_drive_letter());
        assert_eq!(
            list_dir_children(&outside),
            Err("path outside radar roots".into()),
            "the allow-list, not a missing directory, refuses it"
        );
    }

    #[test]
    fn under_radar_roots_whitelist() {
        let sys = system_drive_letter();
        let ok = |leaf: &str| super::under_radar_roots(&format!(r"{sys}:\{leaf}"));
        assert!(ok(r"Users\a\Documents"));
        assert!(ok(r"Program Files\App"));
        assert!(ok("Windows\\Temp"));
        // System-drive non-root trees stay restricted.
        assert!(!ok("Games\\Steam"));
        // UNC / device prefixes never allowed.
        assert!(!super::under_radar_roots(r"\\server\share\file"));
        assert!(!super::under_radar_roots(r"\\?\C:\x"));
        // A non-system local fixed drive is browsable; on a single-drive
        // machine there is nothing to assert, so the sub-check is skipped
        // instead of hard-coding D:.
        let other = (b'A'..=b'Z')
            .map(|c| c as char)
            .find(|c| c.to_ascii_uppercase().to_string() != sys && super::is_local_fixed_drive(*c));
        if let Some(letter) = other {
            assert!(super::under_radar_roots(&format!(r"{letter}:\Games\Steam")));
        }
    }

    /// The browsable-drive rule is a pure decision: the system drive always,
    /// other drives only when local fixed — a CD-ROM or removable drive is
    /// refused without probing the machine's actual drives.
    #[test]
    fn drive_browsable_accepts_system_and_fixed_only() {
        let sys = system_drive_letter();
        assert!(super::drive_browsable(
            sys.chars().next().unwrap(),
            &sys,
            false
        ));
        assert!(super::drive_browsable('d', &sys, true));
        assert!(
            !super::drive_browsable('E', &sys, false),
            "CD-ROM / removable is out of scope"
        );
        assert!(!super::drive_browsable('e', &sys, false));
    }

    /// `..` must never pass the radar roots check (string prefix or canonicalize).
    #[test]
    fn drilldown_rejects_traversal_outside_roots() {
        let sys = system_drive_letter();
        let trav = |tail: &str| format!(r"{sys}:\Users\a\Documents\{tail}");
        assert!(!super::under_radar_roots(&trav(
            r"..\..\..\Windows\System32"
        )));
        assert!(!super::under_radar_roots(&trav(r"..\..\Temp\evil")));
        assert!(!super::under_radar_roots(&trav(r"..\secret")));
        // Clean paths under roots still pass.
        assert!(super::under_radar_roots(&trav("keep")));
        // Drill-down refuses traversal shapes.
        assert!(list_dir_children(&trav(r"..\..\..\Windows\System32")).is_err());
    }

    /// A slice that runs out is a pause, not a cut: once the water-filling loop
    /// hands the walk another slice and it finishes, the row must stop being a
    /// floor. This was the regression that labelled finished directories as
    /// "not fully measured".
    #[test]
    fn a_walk_finishing_in_a_later_round_is_not_a_floor() {
        let root = fixture("cut-then-finish");
        let top = root.path().join("Users");
        seed(&top.join("aaa-big"), 5, 4096);
        seed(&top.join("zzz-small"), 1, 4096);
        let mut budget = 12u64;
        let (aggregate, rows, _) =
            super::root_walk(&top, &RADAR_VISIT_LIMITS, &mut budget, &mut progress());
        let big = rows.iter().find(|r| r.name == "aaa-big").unwrap();
        assert_eq!(big.size_kb, 20, "five files across the two slices");
        assert!(!big.capped, "finished means a total, not a floor");
        assert!(!aggregate.capped, "the root total is complete too");
    }

    /// One classification entry plus three files: a pool of exactly four is
    /// the exact boundary. The free end-of-level probe must let the walk
    /// finish without a spare entry, and neither the child row nor the root
    /// total may be left marked as a floor.
    #[test]
    fn an_exact_slice_boundary_is_not_a_floor() {
        let root = fixture("exact-slice");
        let top = root.path().join("Users");
        seed(&top.join("only"), 3, 4096);
        let mut budget = 4u64;
        let (aggregate, rows, _) =
            super::root_walk(&top, &RADAR_VISIT_LIMITS, &mut budget, &mut progress());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].size_kb, 12);
        assert!(!rows[0].capped, "all three files were read");
        assert!(!aggregate.capped, "the root total is complete too");
        assert_eq!(budget, 0, "the boundary was reached exactly");
    }

    /// When the pool is already gone at classification time, the children are
    /// reported as unmeasured floors without opening a single directory.
    #[test]
    fn children_are_not_opened_when_the_pool_is_already_spent() {
        let root = fixture("deferred");
        let top = root.path().join("Users");
        seed(&top.join("child"), 1, 4096);
        // Exactly enough for the one classification entry, none for the child.
        let mut budget = 1u64;
        super::reset_walks_opened();
        let (aggregate, rows, _) =
            super::root_walk(&top, &RADAR_VISIT_LIMITS, &mut budget, &mut progress());
        assert!(aggregate.capped, "an unmeasured root total is a floor");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].size_kb, 0);
        assert!(rows[0].capped, "the unmeasured child is a visible floor");
        assert_eq!(rows[0].scanned, 0);
        assert_eq!(super::walks_opened(), 0, "no directory handle was opened");
    }

    /// The entry the end-of-level probe cached is charged by the slice that
    /// consumes it: the pool and the entry count stay exact across a pause, so
    /// a resume cannot hand out a free entry or under-report `scanned`.
    #[test]
    fn a_paused_walk_charges_the_entry_it_cached() {
        let root = fixture("pending-charge");
        seed(root.path(), 4, 4096);
        let WalkStart::Walk(mut walk) = super::start_walk(root.path(), 2) else {
            panic!("fixture must be readable");
        };
        // Two entries, then the slice runs out: the probe caches the third.
        let mut p = super::WalkProgress::new();
        let mut first = 2u64;
        walk.advance(&mut first, &mut p);
        assert_eq!(first, 0, "the slice was spent");
        assert!(walk.pending.is_some(), "the probe cached the next entry");
        assert!(!walk.finished);
        // The resuming slice pays for the cached entry before reading on.
        let mut second = 4u64;
        walk.advance(&mut second, &mut p);
        assert!(walk.finished, "four files fit two plus four entries");
        assert_eq!(
            walk.inspected, 4,
            "every file is counted exactly once, cached entry included"
        );
        assert_eq!(
            second, 2,
            "the cached entry and the one after it were charged"
        );
        assert_eq!(walk.bytes, 4 * 4096);
    }

    /// A pool that cannot feed every queued child one entry opens no child at
    /// all: every child would end as a floor, so paying a stat and a handle
    /// per child buys nothing.
    #[test]
    fn a_pool_that_cannot_feed_every_child_opens_none() {
        let root = fixture("thin-pool");
        let top = root.path().join("Users");
        for name in ["a", "b", "c"] {
            seed(&top.join(name), 1, 4096);
        }
        // Three classification entries leave one entry: less than the three
        // queued children.
        let mut budget = 4u64;
        super::reset_walks_opened();
        let (aggregate, rows, _) =
            super::root_walk(&top, &RADAR_VISIT_LIMITS, &mut budget, &mut progress());
        assert!(aggregate.capped);
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|r| r.size_kb == 0 && r.capped));
        assert_eq!(super::walks_opened(), 0, "no child walk was opened");
    }

    /// A level wider than the queue cap keeps the alphabetically first names,
    /// so the kept subset does not depend on read_dir order.
    #[test]
    fn a_cut_level_keeps_the_same_names_on_every_machine() {
        let root = fixture("queue-order");
        let top = root.path().join("Wide");
        for name in ["f", "a", "d", "b", "c", "e"] {
            seed(&top.join(name), 1, 1024);
        }
        let limits = RadarLimits {
            max_depth: 2,
            row_cap: 8,
            queue_cap: 3,
        };
        let mut budget = 1_000u64;
        let (aggregate, rows, _) = super::root_walk(&top, &limits, &mut budget, &mut progress());
        assert!(aggregate.capped);
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["a", "b", "c"], "the smallest names survive the cut");
    }

    /// The cut subset must not depend on how the filesystem enumerates. NTFS
    /// lists "Aa" before "_x" (uppercase sorts before underscore) while the
    /// lowercase byte sort puts "_x" first, so the kept name tells the two
    /// orders apart.
    #[test]
    fn a_cut_level_keeps_names_in_sort_order_not_read_dir_order() {
        let root = fixture("queue-collation");
        let top = root.path().join("Wide");
        for name in ["_x", "Aa"] {
            seed(&top.join(name), 1, 1024);
        }
        let limits = RadarLimits {
            max_depth: 2,
            row_cap: 8,
            queue_cap: 1,
        };
        let mut budget = 1_000u64;
        let (aggregate, rows, _) = super::root_walk(&top, &limits, &mut budget, &mut progress());
        assert!(aggregate.capped);
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["_x"], "the lowercase-sort smallest name survives");
    }

    /// Root totals are emitted ahead of the ranked children, so a crowded
    /// ranking cannot hide the row that anchors the view.
    #[test]
    fn root_totals_survive_the_child_cutoff() {
        let total = |name: &str, size_kb: i64| DirSizeRow {
            path: format!(r"C:\{name}"),
            name: name.to_string(),
            size_kb,
            parent: r"C:\".to_string(),
            capped: size_kb == 0,
            scanned: 0,
            aggregate: true,
        };
        let child = |name: &str, size_kb: i64| DirSizeRow {
            path: format!(r"C:\Users\{name}"),
            name: name.to_string(),
            size_kb,
            parent: r"C:\Users".to_string(),
            capped: false,
            scanned: 0,
            aggregate: false,
        };
        let totals = vec![total("Users", 0), total("Windows", 500)];
        let mut ranked: Vec<DirSizeRow> = (0..30)
            .map(|i| child(&format!("c{i:02}"), 900 - i))
            .collect();
        super::rank_rows(&mut ranked, 24);
        let out = super::assemble_top(totals, ranked);
        assert_eq!(out.len(), 26, "two totals plus the 24 ranked children");
        assert_eq!(out[0].name, "Users");
        assert!(
            out[0].capped,
            "the unreadable root keeps its 0-byte floor row"
        );
        assert_eq!(out[1].name, "Windows");
        assert!(out[2..].iter().all(|r| !r.aggregate));
    }

    /// A 0-byte floor row occupies a reserved slot only when one is free: with
    /// every slot taken by measured rows it is dropped and counted as omitted.
    #[test]
    fn floor_rows_use_leftover_slots_and_are_counted_when_dropped() {
        let root = fixture("floor-slots");
        let top = root.path().join("Users");
        seed(&top.join("m1"), 1, 4096);
        seed(&top.join("m2"), 1, 4096);
        // A directory holding only a subdirectory stays a 0-byte floor when the
        // depth budget cannot descend.
        std::fs::create_dir_all(top.join("f1").join("deeper")).unwrap();
        std::fs::create_dir_all(top.join("f2").join("deeper")).unwrap();
        let tight = RadarLimits {
            max_depth: 1,
            row_cap: 2,
            queue_cap: 16,
        };
        let mut budget = 1_000u64;
        let (_, rows, omitted) = super::root_walk(&top, &tight, &mut budget, &mut progress());
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|r| r.size_kb > 0));
        assert_eq!(omitted, 2, "both floors were dropped and counted");

        let roomy = RadarLimits {
            max_depth: 1,
            row_cap: 3,
            queue_cap: 16,
        };
        let mut budget = 1_000u64;
        let (_, rows, omitted) = super::root_walk(&top, &roomy, &mut budget, &mut progress());
        assert_eq!(rows.len(), 3, "one floor fits the free slot");
        assert_eq!(rows.iter().filter(|r| r.size_kb == 0).count(), 1);
        assert_eq!(omitted, 1);
    }

    /// The depth cap matches the old recursion: files nine levels below the
    /// listed row are counted, a directory at level ten is only marked.
    #[test]
    fn depth_counts_files_up_to_level_nine() {
        let nine = fixture("depth-nine");
        let mut at_nine = nine.path().to_path_buf();
        for i in 1..=8 {
            at_nine = at_nine.join(format!("l{i}"));
        }
        seed(&at_nine, 1, 4096);
        let mut budget = 1_000u64;
        assert_eq!(
            super::walk_subtree(nine.path(), RADAR_MAX_DEPTH, &mut budget),
            (4096, false)
        );

        let ten = fixture("depth-ten");
        let mut at_ten = ten.path().to_path_buf();
        for i in 1..=9 {
            at_ten = at_ten.join(format!("l{i}"));
        }
        seed(&at_ten, 1, 4096);
        let mut budget = 1_000u64;
        let (bytes, capped) = super::walk_subtree(ten.path(), RADAR_MAX_DEPTH, &mut budget);
        assert_eq!(bytes, 0, "level ten is not read");
        assert!(capped, "and the row says so");
    }

    /// Cancelling stops the walk before it reads another entry, and the walk
    /// reports itself as unfinished (not as an unreadable directory).
    #[test]
    fn a_cancelled_walk_stops_before_reading_entries() {
        let root = fixture("cancel-advance");
        seed(root.path(), 3, 4096);
        let id = crate::scan_task::begin().unwrap();
        // `run` turns a cancelled task into Err by design, so the walk state is
        // captured out of the closure instead of asserted on its return value.
        let mut captured = None;
        let _ = crate::scan_task::run(id, || {
            let WalkStart::Walk(mut walk) = super::start_walk(root.path(), 2) else {
                panic!("fixture must be readable");
            };
            crate::scan_task::cancel(id).unwrap();
            let mut budget = 10u64;
            let mut p = super::WalkProgress::new();
            walk.advance(&mut budget, &mut p);
            captured = Some((budget, walk.inspected, walk.finished, walk.capped));
        });
        let (budget, inspected, finished, capped) = captured.expect("walk ran");
        assert_eq!(budget, 10, "no entry was charged");
        assert_eq!(inspected, 0, "no entry was read");
        assert!(!finished, "a cancelled walk never claims to be complete");
        assert!(capped, "and it is reported as a floor");
    }

    #[test]
    fn list_local_drives_runs() {
        let drives = super::list_local_drives();
        assert!(!drives.is_empty());
        assert!(drives.iter().any(|d| d.is_system));
        for d in &drives {
            assert_eq!(d.letter.len(), 1);
            assert!(d.total_gb >= 0.0);
        }
    }

    /// A real scan with a small budget must still produce rows: an empty result
    /// would mean "this machine is clean", which is exactly the user-visible
    /// failure this walk exists to avoid.
    #[test]
    fn top_dir_sizes_produces_rows_on_a_real_drive() {
        let rows = super::top_dir_sizes_with_budget(None, 20_000);
        assert!(!rows.is_empty(), "a real system drive must list something");
        assert!(
            rows.iter().any(|r| r.aggregate),
            "the root totals are part of the list"
        );
        // Every root that exists on this machine keeps its own total row —
        // none may be pushed out of the list by another root's children.
        for root in super::system_drive_roots() {
            if !root.exists() {
                continue;
            }
            let name = root.file_name().unwrap().to_string_lossy().into_owned();
            assert!(
                rows.iter().any(|r| r.aggregate && r.name == name),
                "the total for {name} must be in the list"
            );
        }
        assert!(
            rows.iter().any(|r| r.size_kb > 0),
            "at least one row measured real bytes"
        );
        for r in &rows {
            assert!(!r.path.is_empty());
            assert!(r.size_kb >= 0);
        }
        // One total per listed root (pinned ahead, largest first) plus the
        // ranked child rows: the bound is the child cutoff plus the roots.
        let roots = super::system_drive_roots().len();
        assert!(
            rows.len() <= DISK_RADAR_TOP_N * 2 + roots,
            "the list is the child cutoff plus one row per root"
        );
        let sizes: Vec<i64> = rows
            .iter()
            .filter(|r| r.aggregate)
            .map(|r| r.size_kb)
            .collect();
        assert!(
            sizes.windows(2).all(|w| w[0] >= w[1]),
            "the pinned totals are ordered largest first"
        );
    }

    #[test]
    fn top_for_unknown_drive_is_empty() {
        // Phantom drive letter should not panic and should return no rows.
        let rows = super::top_dir_sizes_with_budget(Some('Q'), 20_000);
        assert!(rows.is_empty() || rows.iter().all(|r| r.path.starts_with("Q:")));
    }
}
