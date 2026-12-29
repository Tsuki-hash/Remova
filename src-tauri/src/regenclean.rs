//! Regenerable-layout cleanup (M6.2) — the one class allowed to delete
//! without a Safety Vault backup (safety invariant 7).
//!
//! Admission is strict: a path is deletable only when it byte-matches one of
//! the fixed regenerable layouts (never a keyword, never a child the scan did
//! not list). The layout directory itself is kept — only its contents go — so
//! apps that expect the directory to exist keep working. Locked files are
//! skipped and reported, never counted as reclaimed. `CbsTemp` additionally
//! waits for servicing to be idle.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const RESULT_CAP: usize = 100;
const RESCAN: &str = "cache:rescan";
type Layout = (PathBuf, &'static str);
type ObservedRoots = std::collections::HashMap<PathBuf, (u32, u64)>;

struct LayoutSet {
    paths: Vec<Layout>,
    unverified: u32,
}

// The UI returns an opaque, one-use scan stamp. Keep the proof in this
// process only. Do not hold directory handles while the user reviews a scan.
struct CacheScan {
    id: String,
    created: std::time::Instant,
    rules: String,
    roots: ObservedRoots,
}
static SCANS: std::sync::Mutex<std::collections::VecDeque<CacheScan>> =
    std::sync::Mutex::new(std::collections::VecDeque::new());

impl CacheScan {
    fn remember(rules: String, roots: ObservedRoots) -> Result<String, String> {
        let id = crate::inventory::token()?;
        let mut scans = SCANS.lock().map_err(|_| RESCAN)?;
        if scans.len() >= 32 {
            scans.pop_front();
        }
        scans.push_back(Self {
            id: id.clone(),
            created: std::time::Instant::now(),
            rules,
            roots,
        });
        Ok(id)
    }

    fn take(id: &str) -> Result<Self, String> {
        let mut scans = SCANS.lock().map_err(|_| RESCAN)?;
        let index = scans.iter().position(|s| s.id == id).ok_or(RESCAN)?;
        scans
            .remove(index)
            .filter(|s| s.created.elapsed() < std::time::Duration::from_secs(900))
            .ok_or_else(|| RESCAN.into())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegenerableItem {
    pub path: String,
    /// Stable reason code shared with the triage view.
    pub reason: String,
    #[serde(default)]
    pub size_kb: i64,
    #[serde(default)]
    pub size_capped: bool,
    /// False when a live gate (e.g. servicing busy) blocks this layout now.
    #[serde(default)]
    pub deletable: bool,
    /// Why `deletable` is false, as a stable code the UI localises.
    #[serde(default)]
    pub block_reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegenerableScanResult {
    pub items: Vec<RegenerableItem>,
    #[serde(default)]
    pub omitted: u32,
    #[serde(default)]
    pub unverified: u32,
    /// One-use native reference to the rules and the measured directory IDs.
    #[serde(default)]
    pub rules_stamp: String,
    #[serde(skip)]
    observed: ObservedRoots,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegenerableSkipped {
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegenerableCleanupReport {
    /// Layout roots whose contents were removed (the directory itself is kept).
    pub cleaned: Vec<String>,
    pub skipped: Vec<RegenerableSkipped>,
    /// Estimated space change; unknown if an attempted layout was incomplete.
    pub reclaimed_kb: Option<i64>,
    #[serde(default)]
    pub(crate) volume_changes: Vec<crate::space_meter::VolumeChange>,
}

/// The exact regenerable layouts. Nothing outside this table is ever
/// deletable through this module.
pub fn fixed_layouts(roots: &crate::triage::TriageRoots) -> Vec<(PathBuf, &'static str)> {
    cache_layouts(
        &roots.windows,
        Some(&roots.program_data),
        Some(&roots.local_app_data),
    )
    .paths
}

fn cache_layouts(
    win: &Path,
    program_data: Option<&Path>,
    local_app_data: Option<&Path>,
) -> LayoutSet {
    let mut layouts = vec![
        (
            win.join(r"SoftwareDistribution\Download"),
            "win_update_download",
        ),
        (win.join("CbsTemp"), "cbs_temp"),
        (win.join("Temp"), "win_temp"),
        (win.join("Minidump"), "crash_dumps"),
    ];
    if let Some(path) = program_data {
        layouts.push((path.join(r"Microsoft\Windows\WER"), "wer_reports"));
    }
    if let Some(path) = local_app_data {
        layouts.extend([
            (path.join("Temp"), "user_temp"),
            (path.join("CrashDumps"), "crash_dumps"),
            (path.join("D3DSCache"), "shader_cache"),
        ]);
    }
    // Count omitted sources before the filesystem walk. A known empty
    // directory and a missing source have very different meanings.
    LayoutSet {
        paths: layouts,
        unverified: u32::from(program_data.is_none()) + 3 * u32::from(local_app_data.is_none()),
    }
}

#[cfg(windows)]
fn registered_profile_root(key: &str, value: &str, system_drive: &str) -> Option<PathBuf> {
    ensure_active().ok()?;
    let raw = crate::regscan::read_string(key, value)?;
    // Expand only the drive derived from the actual Windows directory.
    let path = match raw.split_once('\\') {
        Some((prefix, rest)) if prefix.eq_ignore_ascii_case("%SystemDrive%") => {
            format!(r"{system_drive}\{rest}")
        }
        _ => raw,
    };
    if path.contains('%') {
        return None;
    }
    crate::fsutil::is_local_drive_path(&path).then(|| PathBuf::from(path))
}

#[cfg(windows)]
fn confirmed_known_folder(id: &windows::core::GUID, registered: PathBuf) -> Option<PathBuf> {
    ensure_active().ok()?;
    let resolved = crate::sysops::lookup_known_folder(id)?;
    let key = |path: &Path| path.to_string_lossy().trim_end_matches('\\').to_lowercase();
    // Shell expansion can consult the process environment (e.g. USERPROFILE).
    // A redirected or ambiguous result supplies no cache layout.
    (key(&registered) == key(&resolved)).then_some(registered)
}

fn ensure_active() -> Result<(), String> {
    if crate::scan_task::cancelled() {
        Err("scan:cancelled".into())
    } else {
        Ok(())
    }
}

fn system_layouts() -> Result<LayoutSet, String> {
    ensure_active()?;
    #[cfg(test)]
    if let Some((layouts, _)) = test_layouts::current() {
        return Ok(LayoutSet {
            paths: layouts,
            unverified: 0,
        });
    }
    #[cfg(windows)]
    {
        use windows::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
        use windows::Win32::UI::Shell::{FOLDERID_LocalAppData, FOLDERID_ProgramData};
        const PROFILE_LIST: &str =
            r"HKLM64\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList";
        let mut buffer = vec![0u16; 32768];
        let len = unsafe { GetSystemWindowsDirectoryW(Some(&mut buffer)) } as usize;
        let unavailable = || "could not resolve Windows cache roots".to_string();
        if len == 0 || len >= buffer.len() {
            return Err(unavailable());
        }
        let windows = String::from_utf16(&buffer[..len]).map_err(|_| unavailable())?;
        if !crate::fsutil::is_local_drive_path(&windows) {
            return Err(unavailable());
        }
        let system_drive = windows.get(..2).ok_or_else(unavailable)?;
        let program_data = registered_profile_root(PROFILE_LIST, "ProgramData", system_drive)
            .and_then(|root| confirmed_known_folder(&FOLDERID_ProgramData, root));
        ensure_active()?;
        let local_app_data = crate::sysops::current_user_sid()
            .and_then(|sid| {
                registered_profile_root(
                    &format!(r"{PROFILE_LIST}\{sid}"),
                    "ProfileImagePath",
                    system_drive,
                )
            })
            .and_then(|root| {
                confirmed_known_folder(&FOLDERID_LocalAppData, root.join(r"AppData\Local"))
            });
        Ok(cache_layouts(
            Path::new(&windows),
            program_data.as_deref(),
            local_app_data.as_deref(),
        ))
    }
    #[cfg(not(windows))]
    Err("could not resolve Windows cache roots".into())
}

/// Only a complete process enumeration with no servicing process proves idle.
#[cfg(any(windows, test))]
fn servicing_busy_from(
    deadline: std::time::Instant,
    mut next: impl FnMut() -> Result<Option<String>, ()>,
) -> bool {
    for _ in 0..65_536 {
        if crate::scan_task::cancelled() {
            return true;
        }
        let verdict = next();
        if std::time::Instant::now() >= deadline {
            return true;
        }
        match verdict {
            Ok(Some(name)) if !name.is_empty() => {
                if [
                    "TiWorker.exe",
                    "TrustedInstaller.exe",
                    "dism.exe",
                    "DismHost.exe",
                ]
                .iter()
                .any(|exe| name.eq_ignore_ascii_case(exe))
                {
                    return true;
                }
            }
            Ok(None) => return false,
            _ => return true,
        }
    }
    true
}

fn servicing_busy() -> bool {
    #[cfg(windows)]
    {
        use windows::core::HRESULT;
        use windows::Win32::Foundation::{CloseHandle, ERROR_NO_MORE_FILES};
        use windows::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let Ok(handle) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
            return true;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut first = true;
        let busy = servicing_busy_from(deadline, || {
            let reading_first = std::mem::replace(&mut first, false);
            let result = unsafe {
                if reading_first {
                    Process32FirstW(handle, &mut entry)
                } else {
                    Process32NextW(handle, &mut entry)
                }
            };
            match result {
                Ok(()) => {
                    let len = entry
                        .szExeFile
                        .iter()
                        .position(|unit| *unit == 0)
                        .ok_or(())?;
                    String::from_utf16(&entry.szExeFile[..len])
                        .map(Some)
                        .map_err(|_| ())
                }
                Err(error)
                    if !reading_first
                        && error.code() == HRESULT::from_win32(ERROR_NO_MORE_FILES.0) =>
                {
                    Ok(None)
                }
                Err(_) => Err(()),
            }
        });
        let _ = unsafe { CloseHandle(handle) };
        busy
    }
    #[cfg(not(windows))]
    true
}

/// Short-lived cache for the *busy* verdict only, used by the read-only
/// panel scan: a batch of display refreshes should not query processes each
/// time. Fail-closed by construction — caching a "busy" verdict can only
/// keep CbsTemp blocked longer (safe), never release it early; an "idle"
/// verdict is never cached, so the delete path always re-checks live.
fn servicing_busy_cached() -> bool {
    use std::cell::RefCell;
    use std::time::Instant;

    thread_local! {
        static BUSY_UNTIL: RefCell<Option<Instant>> = const { RefCell::new(None) };
    }

    BUSY_UNTIL.with(|c| {
        let mut slot = c.borrow_mut();
        cached_busy_core(&mut slot, Instant::now(), servicing_busy)
    })
}

/// Testable core of the busy-verdict cache: a cached "busy" wins until its
/// deadline; an "idle" verdict is never remembered.
fn cached_busy_core(
    cache: &mut Option<std::time::Instant>,
    now: std::time::Instant,
    live: impl FnOnce() -> bool,
) -> bool {
    use std::time::Duration;

    const BUSY_TTL: Duration = Duration::from_secs(15);

    if let Some(until) = *cache {
        if now < until {
            return true;
        }
    }
    if live() {
        if !crate::scan_task::cancelled() {
            *cache = Some(now + BUSY_TTL);
        }
        true
    } else {
        *cache = None;
        false
    }
}

/// Pure admission check: only exact fixed layouts pass, case-insensitively.
pub fn is_deletable_layout(
    path: &str,
    layouts: &[(PathBuf, &'static str)],
) -> Option<&'static str> {
    matching_layout(path, layouts).map(|(_, reason)| *reason)
}

fn matching_layout<'a>(
    path: &str,
    layouts: &'a [(PathBuf, &'static str)],
) -> Option<&'a (PathBuf, &'static str)> {
    let p = path
        .trim()
        .to_lowercase()
        .trim_end_matches('\\')
        .to_string();
    layouts
        .iter()
        .find(|(root, _)| root.to_string_lossy().to_lowercase().trim_end_matches('\\') == p)
}

/// Read-only scan over the same fixed layouts used for deletion admission.
fn scan_with(layouts: &LayoutSet, busy: bool, measure: bool) -> RegenerableScanResult {
    let mut items = Vec::new();
    let mut omitted = 0u32;
    let mut unverified = layouts.unverified;
    let mut observed = ObservedRoots::new();
    for (path, reason) in &layouts.paths {
        if crate::scan_task::cancelled() {
            break;
        }
        let pins = crate::fsutil::pin_local_scan_path(path);
        #[cfg(test)]
        test_layouts::record_read();
        if crate::scan_task::cancelled() {
            break;
        }
        let pins = match pins {
            Ok(pins) => pins,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                unverified += 1;
                continue;
            }
        };
        let (Some(root), Some(id)) = (pins.last(), directory_identity(&pins)) else {
            unverified += 1;
            continue;
        };
        if items.len() >= RESULT_CAP {
            omitted += 1;
            continue;
        }
        let (size_kb, size_capped) = if measure {
            crate::fsutil::pinned_scan_size(root)
        } else {
            (0, true)
        };
        let cbs = *reason == "cbs_temp";
        if measure && (!cbs || !busy) {
            observed.insert(path.clone(), id);
        }
        items.push(RegenerableItem {
            path: path.to_string_lossy().into_owned(),
            reason: reason.to_string(),
            size_kb,
            size_capped,
            deletable: !cbs || !busy,
            block_reason: if cbs && busy {
                Some("servicing_busy".into())
            } else {
                None
            },
        });
    }
    RegenerableScanResult {
        items,
        omitted,
        unverified,
        rules_stamp: String::new(),
        observed,
        resolved_path: None,
    }
}

/// Check the entire request before deleting any contents, then keep the normal
/// local directory handles open through measurement and deletion.
fn delete_with_rules(
    layouts: &[(PathBuf, &'static str)],
    servicing_blocked: impl Fn() -> bool,
    paths: &[String],
    rules: &crate::ignore::IgnoreList,
    observed: &ObservedRoots,
) -> Result<RegenerableCleanupReport, String> {
    let protected =
        crate::protection::ProtectedRoots::collect(rules.paths.iter().map(String::as_str));
    let mut roots = std::collections::HashSet::new();
    let mut selected = Vec::new();
    for wanted in paths {
        let (path, reason) = matching_layout(wanted, layouts)
            .ok_or_else(|| format!("not a regenerable layout: {wanted}"))?;
        if !roots.insert(path) {
            continue;
        }
        let pins = crate::fsutil::pin_local_scan_path(path).map_err(|_| RESCAN)?;
        let id = directory_identity(&pins).ok_or(RESCAN)?;
        if observed.get(path) != Some(&id) {
            return Err(RESCAN.into());
        }
        selected.push((path, *reason, pins));
    }
    let volumes = crate::space_meter::Volumes::start(selected.iter().map(|(p, _, _)| p.as_path()));
    let mut report = RegenerableCleanupReport {
        reclaimed_kb: Some(0),
        ..Default::default()
    };
    for (path, reason, pins) in selected {
        let display = path.to_string_lossy().into_owned();
        let root = pins.last().ok_or(RESCAN)?;
        if reason == "cbs_temp" && servicing_blocked() {
            report.skipped.push(RegenerableSkipped {
                path: display,
                message: "servicing_busy".into(),
            });
            continue;
        }
        let before = report
            .reclaimed_kb
            .map(|_| crate::fsutil::pinned_scan_size(root));
        let result = crate::fsutil::remove_regenerable_contents(root, path, rules, &protected);
        report.reclaimed_kb = match (report.reclaimed_kb, before, result.is_ok()) {
            (Some(total), Some((before, false)), true) => {
                let (after, capped) = crate::fsutil::pinned_scan_size(root);
                (!capped).then(|| total.saturating_add(before.saturating_sub(after).max(0)))
            }
            _ => None,
        };
        match result {
            Ok(()) => report.cleaned.push(display),
            Err(error) => report.skipped.push(RegenerableSkipped {
                path: display,
                message: format!("{reason}: partially cleaned, {error}"),
            }),
        }
    }
    report.volume_changes = volumes.finish();
    Ok(report)
}

fn directory_identity(pins: &[crate::fsutil::DirPin]) -> Option<(u32, u64)> {
    #[cfg(windows)]
    {
        let root = pins
            .last()
            .filter(|pin| crate::fsutil::is_plain_pinned_directory(pin))?;
        root.file_identity().ok()
    }
    #[cfg(not(windows))]
    {
        let _ = pins;
        None
    }
}

fn restrict_layouts(
    layouts: &mut Vec<(PathBuf, &'static str)>,
    target: &Path,
    pins: &[crate::fsutil::DirPin],
) {
    let Some(wanted) = directory_identity(pins) else {
        layouts.clear();
        return;
    };
    let same_drive = |path: &Path| {
        path.to_str()
            .and_then(|path| path.as_bytes().get(..2))
            .map(|prefix| [prefix[0].to_ascii_uppercase(), prefix[1]])
    };
    layouts.retain(|(path, _)| {
        // File IDs are volume-relative; the drive check also rules out serial
        // and ID duplicates across different cloned disks.
        same_drive(path) == same_drive(target)
            && crate::fsutil::pin_local_scan_path(path)
                .ok()
                .and_then(|pins| directory_identity(&pins))
                == Some(wanted)
    });
    layouts.truncate(1);
}

pub fn scan_regenerable(
    target: Option<&str>,
    probe: bool,
) -> Result<RegenerableScanResult, String> {
    ensure_active()?;
    let (_, stamp) = crate::inventory::visibility()?;
    let mut layouts = system_layouts()?;
    ensure_active()?;
    // Keep the requested chain pinned while measuring the fixed layout. The
    // reported path always originates in the fixed layout table, not the caller.
    let _target_pins = if let Some(target) = target {
        let pins = match crate::fsutil::pin_local_scan_path(Path::new(target)) {
            Ok(pins) => pins,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e.to_string()),
        };
        restrict_layouts(&mut layouts.paths, Path::new(target), &pins);
        if !layouts.paths.is_empty() {
            layouts.unverified = 0;
        }
        Some(pins)
    } else {
        None
    };
    ensure_active()?;
    let busy = layouts
        .paths
        .iter()
        .any(|(_, reason)| *reason == "cbs_temp")
        && servicing_busy_cached();
    ensure_active()?;
    let mut result = scan_with(&layouts, busy, !probe);
    ensure_active()?;
    if !probe && !result.observed.is_empty() {
        result.rules_stamp = CacheScan::remember(stamp, std::mem::take(&mut result.observed))?;
    }
    if target.is_some() {
        result.resolved_path = result.items.first().map(|item| item.path.clone());
    }
    Ok(result)
}

/// Admit only fixed layouts from Windows and delete through the held roots.
pub(crate) fn delete_confirmed(
    paths: &[String],
    expected: &str,
) -> Result<RegenerableCleanupReport, String> {
    let _guard = crate::executor::CLEANUP_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    crate::executor::begin_cleanup_control();
    if crate::executor::reboot::any_pending() {
        return Err(crate::executor::reboot::PENDING_MESSAGE.to_string());
    }
    let scan = CacheScan::take(expected)?;
    let (rules, stamp) = crate::inventory::visibility()?;
    if scan.rules != stamp {
        return Err("inventory:rules".into());
    }
    #[cfg(test)]
    if let Some((layouts, busy)) = test_layouts::current() {
        return delete_with_rules(&layouts, || busy, paths, &rules, &scan.roots);
    }
    let layouts = system_layouts()?;
    delete_with_rules(&layouts.paths, servicing_busy, paths, &rules, &scan.roots)
}

#[cfg(test)]
pub(crate) fn delete_regenerable(paths: &[String]) -> Result<RegenerableCleanupReport, String> {
    let layouts = system_layouts()?;
    if let Some(unknown) = paths
        .iter()
        .find(|p| matching_layout(p, &layouts.paths).is_none())
    {
        return Err(format!("not a regenerable layout: {unknown}"));
    }
    let scan = scan_regenerable(None, false)?;
    delete_confirmed(paths, &scan.rules_stamp)
}

#[cfg(test)]
fn delete_with(
    layouts: &[(PathBuf, &'static str)],
    busy: impl Fn() -> bool,
    paths: &[String],
) -> Result<RegenerableCleanupReport, String> {
    let scan = scan_with(
        &LayoutSet {
            paths: layouts.to_vec(),
            unverified: 0,
        },
        false,
        true,
    );
    delete_with_rules(
        layouts,
        busy,
        paths,
        &crate::ignore::load_checked()?,
        &scan.observed,
    )
}

/// Inject only directories created under an owned temporary root. The real
/// entry point and reboot gate still run; neither environment nor OS roots
/// are redirected, and an open gate can only delete disposable fixture data.
#[cfg(test)]
mod test_layouts {
    use super::*;
    type Layouts = (Vec<(PathBuf, &'static str)>, bool);
    thread_local! {
        static LAYOUTS: std::cell::RefCell<Option<Layouts>> = const { std::cell::RefCell::new(None) };
    }

    thread_local! {
        pub(super) static READS:std::cell::Cell<(u32,usize,usize)>=const{std::cell::Cell::new((0,0,0))};
    }
    pub(super) fn record_read() {
        let (id, limit, n) = READS.get();
        if id != 0 {
            READS.set((id, limit, n + 1));
            if n + 1 == limit {
                assert!(crate::scan_task::cancel(id).unwrap());
            }
        }
    }

    pub fn add_dump_root(root: &crate::test_support::TempDir) {
        LAYOUTS.with(|slot| {
            slot.borrow_mut()
                .as_mut()
                .unwrap()
                .0
                .push((root.join("CrashDumps"), "crash_dumps"))
        });
    }

    pub fn current() -> Option<Layouts> {
        LAYOUTS.with(|layouts| layouts.borrow().clone())
    }

    #[must_use = "keep the temporary layouts installed until cleanup returns"]
    pub struct Fixture<'a> {
        previous: Option<Layouts>,
        _root: &'a crate::test_support::TempDir,
        _not_send: std::marker::PhantomData<std::rc::Rc<()>>,
    }

    impl<'a> Fixture<'a> {
        pub fn new(root: &'a crate::test_support::TempDir) -> Self {
            let layouts = vec![(root.subdir("Temp"), "win_temp")];
            Self {
                previous: LAYOUTS.with(|slot| slot.replace(Some((layouts, false)))),
                _root: root,
                _not_send: std::marker::PhantomData,
            }
        }
    }

    impl Drop for Fixture<'_> {
        fn drop(&mut self) {
            LAYOUTS.with(|slot| slot.replace(self.previous.take()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_measurement_does_not_read_the_next_layout_or_publish() {
        let root = crate::test_support::TempDir::new("cancel-measure");
        let _fixture = test_layouts::Fixture::new(&root);
        root.subdir("CrashDumps");
        test_layouts::add_dump_root(&root);
        crate::ignore::with_test_ignore_path(root.join("rules"), || {
            for probe in [true, false] {
                for limit in [0, 1, 2, 3] {
                    let id = crate::scan_task::begin().unwrap();
                    test_layouts::READS.set((id, limit, 0));
                    let result = crate::scan_task::run(id, || {
                        if limit == 0 {
                            assert!(crate::scan_task::cancel(id).unwrap());
                        }
                        let report = scan_regenerable(None, probe);
                        if limit < 3 {
                            assert_eq!(report.err().as_deref(), Some("scan:cancelled"));
                        } else {
                            assert_eq!(report.unwrap().items.len(), 2);
                        }
                    });
                    let reads = test_layouts::READS.replace((0, 0, 0)).2;
                    println!("probe={probe} limit={limit} reads={reads}");
                    assert_eq!(reads, limit.min(2));
                    assert_eq!(result.is_err(), limit < 3);
                    assert!(crate::scan_task::progress(id).is_none());
                }
            }
        });
    }

    #[test]
    fn admission_is_exact_and_case_insensitive() {
        let l = vec![
            (PathBuf::from(r"C:\W\Temp"), "win_temp"),
            (PathBuf::from(r"C:\U\T"), "user_temp"),
        ];
        assert_eq!(is_deletable_layout(r"c:\w\temp ", &l), Some("win_temp"));
        assert_eq!(is_deletable_layout(r"C:\U\T\", &l), Some("user_temp"));
        assert_eq!(is_deletable_layout(r"C:\W\Temp\Child", &l), None);
        assert_eq!(is_deletable_layout(r"C:\Elsewhere", &l), None);
        assert_eq!(
            is_deletable_layout(r"C:\W\Temp2", &l),
            None,
            "prefix is not enough"
        );
    }

    #[cfg(windows)]
    #[test]
    fn radar_target_requires_the_same_fixed_directory_object() {
        let tmp = crate::test_support::TempDir::new("regenclean-identity");
        let fixed = tmp.subdir("Temp");
        let other = tmp.subdir("other");
        let fixtures = vec![(fixed, "win_temp")];
        for (target, matches) in [
            (tmp.join("TEMP"), true),
            (other, false),
            (tmp.join("missing"), false),
        ] {
            let pins = crate::fsutil::pin_local_scan_path(&target).unwrap_or_default();
            let mut layouts = fixtures.clone();
            restrict_layouts(&mut layouts, &target, &pins);
            assert_eq!(!layouts.is_empty(), matches, "{target:?}");
        }
    }

    #[test]
    fn cbs_temp_is_blocked_while_servicing_is_busy() {
        let tmp = crate::test_support::TempDir::new("regenclean-busy");
        let cbs = tmp.path().join("CbsTemp");
        std::fs::create_dir_all(&cbs).unwrap();
        std::fs::write(cbs.join("pending.xml"), b"x").unwrap();
        let layouts = vec![(cbs.clone(), "cbs_temp")];
        let candidates = LayoutSet {
            paths: layouts.clone(),
            unverified: 0,
        };
        let idle = scan_with(&candidates, false, true);
        assert!(idle.items[0].deletable);
        let busy = scan_with(&candidates, true, false);
        assert!(busy.items[0].size_capped);
        assert!(!busy.items[0].deletable);
        assert_eq!(
            busy.items[0].block_reason.as_deref(),
            Some("servicing_busy")
        );
        // A busy gate skips deletion instead of forcing it.
        let report = delete_with(&layouts, || true, &[cbs.to_string_lossy().into_owned()]).unwrap();
        assert!(report.cleaned.is_empty());
        assert_eq!(report.skipped[0].message, "servicing_busy");
        assert!(cbs.join("pending.xml").exists(), "nothing was deleted");
    }

    #[test]
    fn a_cancelled_service_check_neither_enumerates_more_nor_caches_a_busy_verdict() {
        let mut count = 0;
        let mut cache = None;
        let id = crate::scan_task::begin().unwrap();
        let now = std::time::Instant::now();
        let result = crate::scan_task::run(id, || {
            cached_busy_core(&mut cache, now, || {
                servicing_busy_from(now + std::time::Duration::from_secs(2), || {
                    count += 1;
                    if count == 1 {
                        assert!(crate::scan_task::cancel(id).unwrap());
                    }
                    Ok(Some("fixture.exe".into()))
                })
            })
        });
        assert_eq!(result.unwrap_err(), "scan:cancelled");
        assert_eq!(count, 1);
        assert!(cache.is_none());
        assert!(!cached_busy_core(&mut cache, now, || false));
    }

    #[test]
    fn servicing_requires_a_complete_process_scan() {
        use std::time::{Duration, Instant};
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut idle = [Ok(Some("notepad.exe".to_string())), Ok(None)].into_iter();
        assert!(!servicing_busy_from(deadline, || idle.next().unwrap()));
        assert!(servicing_busy_from(Instant::now(), || Ok(None)));
        assert!(servicing_busy_from(deadline, || Err(())));
        let mut incomplete = [Ok(Some("notepad.exe".to_string())), Err(())].into_iter();
        assert!(servicing_busy_from(deadline, || incomplete.next().unwrap()));
        for running in [
            "TiWorker.exe",
            "DISM.EXE",
            "TrustedInstaller.exe",
            "DismHost.exe",
        ] {
            assert!(servicing_busy_from(deadline, || Ok(Some(
                running.to_string()
            ))));
        }
    }

    #[cfg(windows)]
    #[test]
    fn environment_roots_do_not_authorize_cleaning_an_unrelated_directory() {
        const FIXTURE: &str = "REMOVA_TEST_CACHE_ROOT_FIXTURE";
        const LAYOUTS: [&str; 4] = [
            "Temp",
            r"AppData\Local\Temp",
            r"Microsoft\Windows\WER",
            r"ProgramData\Microsoft\Windows\WER",
        ];
        if let Some(path) = std::env::var_os(FIXTURE).map(PathBuf::from) {
            if let Ok(layouts) = system_layouts() {
                assert!(
                    layouts
                        .paths
                        .iter()
                        .all(|(root, _)| !root.starts_with(&path)),
                    "{:?}",
                    layouts.paths
                );
            }
            for layout in LAYOUTS {
                let temp = path.join(layout);
                let marker = temp.join("keep.txt");
                assert_eq!(std::fs::read(&marker).unwrap(), b"keep");
                let result = delete_regenerable(&[temp.to_string_lossy().into_owned()]);
                let error = result.unwrap_err();
                assert!(
                    error.starts_with("not a regenerable layout")
                        || error == "could not resolve Windows cache roots",
                    "{error}"
                );
                assert_eq!(std::fs::read(marker).unwrap(), b"keep");
            }
            return;
        }
        let fixture = crate::test_support::TempDir::new("regenclean-env-roots");
        for layout in LAYOUTS {
            std::fs::write(fixture.subdir(layout).join("keep.txt"), b"keep").unwrap();
        }
        let exe = std::env::current_exe().unwrap();
        for key in [
            "LOCALAPPDATA",
            "SystemRoot",
            "windir",
            "ProgramData",
            "USERPROFILE",
            "SystemDrive",
        ] {
            let result = std::process::Command::new(&exe)
                .args(["--exact", "regenclean::tests::environment_roots_do_not_authorize_cleaning_an_unrelated_directory"])
                .env(FIXTURE, fixture.path())
                .env(key, fixture.path())
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{key}\n{}\n{}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn the_admitted_cache_root_cannot_be_replaced_while_servicing_is_checked() {
        let fixture = crate::test_support::TempDir::new("regenclean-pinned-root");
        let cbs = fixture.subdir("CbsTemp");
        let unrelated = fixture.subdir("unrelated");
        let marker = unrelated.join("keep.txt");
        let cached = cbs.join("generated.txt");
        std::fs::write(&marker, b"preserve").unwrap();
        std::fs::write(&cached, b"cache").unwrap();
        let layouts = vec![(cbs.clone(), "cbs_temp")];
        let report = delete_with(
            &layouts,
            || {
                assert!(std::fs::rename(&cbs, fixture.join("moved")).is_err());
                false
            },
            &[cbs.to_string_lossy().into_owned()],
        )
        .unwrap();
        assert_eq!(report.cleaned.len(), 1);
        assert!(!cached.exists());
        assert_eq!(std::fs::read(marker).unwrap(), b"preserve");
    }

    #[cfg(windows)]
    #[test]
    fn redirected_library_prevents_emptying_a_cache_layout() {
        let tmp = crate::test_support::TempDir::new("library-layout");
        let layout = tmp.subdir("Temp");
        let child = layout.join("Incoming");
        std::fs::create_dir(&child).unwrap();
        let payload = child.join("a.tmp");
        let marker = layout.join("b.tmp");
        let names = [layout.to_string_lossy().into_owned()];
        let layouts = vec![(layout.clone(), "win_temp")];
        crate::ignore::with_test_ignore_path(tmp.join("rules.json"), || {
            for root in [&layout, &child] {
                std::fs::write(&payload, b"keep").unwrap();
                std::fs::write(&marker, b"keep").unwrap();
                crate::safety::with_test_libraries(vec![root.clone()], || {
                    let report = crate::fsutil::with_delete_observer(
                        |_, done| assert!(!done, "must not remove a library member"),
                        || delete_with(&layouts, || false, &names).unwrap(),
                    );
                    assert!(report.cleaned.is_empty());
                    assert_eq!(std::fs::read(&payload).unwrap(), b"keep");
                    assert_eq!(std::fs::read(&marker).unwrap(), b"keep");
                });
            }
        });
    }

    #[cfg(windows)]
    #[test]
    fn delete_removes_contents_but_keeps_the_layout_directory() {
        let tmp = crate::test_support::TempDir::new("regenclean-del");
        let layout = tmp.path().join("Temp");
        std::fs::create_dir_all(layout.join("sub")).unwrap();
        std::fs::write(layout.join("a.bin"), b"xxxxxxxx").unwrap();
        std::fs::write(layout.join("sub").join("b.bin"), b"xxxxxxxx").unwrap();
        let layouts = vec![(layout.clone(), "win_temp")];
        let report =
            delete_with(&layouts, || false, &[layout.to_string_lossy().into_owned()]).unwrap();
        assert_eq!(report.cleaned, vec![layout.to_string_lossy().into_owned()]);
        assert!(report.skipped.is_empty());
        assert!(
            report.reclaimed_kb.is_some_and(|kb| kb > 0),
            "reclaimed must be counted"
        );
        assert!(layout.is_dir(), "the layout directory itself is kept");
        assert!(!layout.join("a.bin").exists());
        assert!(!layout.join("sub").exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_link_inside_the_layout_is_kept_and_reported() {
        let tmp = crate::test_support::TempDir::new("regenclean-link");
        let layout = tmp.path().join("Temp");
        std::fs::create_dir_all(&layout).unwrap();
        std::fs::write(layout.join("a.bin"), b"x").unwrap();
        // A junction child pointing elsewhere: the cleanup must keep it.
        let elsewhere = tmp.path().join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let status = std::process::Command::new(crate::regops::sys_tool("cmd.exe"))
            .args(["/c", "mklink", "/J"])
            .arg(layout.join("alias"))
            .arg(&elsewhere)
            .status()
            .unwrap();
        assert!(status.success(), "junction fixture failed");

        let layouts = vec![(layout.clone(), "win_temp")];
        let report =
            delete_with(&layouts, || false, &[layout.to_string_lossy().into_owned()]).unwrap();
        assert!(report
            .skipped
            .iter()
            .any(|s| s.message.contains("link not followed")));
        assert!(
            report.reclaimed_kb.is_none(),
            "partial removal has unknown reclaim"
        );
        assert!(layout.join("alias").exists(), "the link must survive");
        assert!(
            elsewhere.join("keep.txt").exists() || elsewhere.is_dir(),
            "target untouched"
        );
        assert!(
            !layout.join("a.bin").exists(),
            "plain contents still removed"
        );
    }

    #[test]
    fn busy_verdict_cache_is_fail_closed_and_forgets_idle() {
        use std::time::{Duration, Instant};

        let t0 = Instant::now();
        let mut cache = None;
        // Idle is not remembered: the next call re-queries.
        assert!(!cached_busy_core(&mut cache, t0, || false));
        assert!(cache.is_none());
        // A busy verdict is cached: live() is not even consulted.
        assert!(cached_busy_core(&mut cache, t0, || true));
        let mut live_called = false;
        assert!(cached_busy_core(
            &mut cache,
            t0 + Duration::from_secs(5),
            || {
                live_called = true;
                false
            }
        ));
        assert!(!live_called, "a cached busy verdict must win until its TTL");
        // Past the deadline the verdict is re-measured.
        assert!(!cached_busy_core(
            &mut cache,
            t0 + Duration::from_secs(31),
            || false
        ));
        assert!(cache.is_none());
    }

    #[test]
    fn a_redirected_layout_root_is_refused_before_any_delete() {
        let tmp = crate::test_support::TempDir::new("regenclean-redirected");
        let outside = tmp.subdir("outside");
        let payload = outside.join("user-data.bin");
        std::fs::write(&payload, b"must survive").unwrap();
        // The layout name itself is a junction pointing at unrelated data.
        let layout = tmp.path().join("Temp");
        #[cfg(windows)]
        {
            assert!(
                std::process::Command::new(crate::regops::sys_tool("cmd.exe"))
                    .args(["/c", "mklink", "/J"])
                    .arg(&layout)
                    .arg(&outside)
                    .status()
                    .unwrap()
                    .success()
            );
        }
        let layouts = vec![(layout.clone(), "win_temp")];
        let err =
            delete_with(&layouts, || false, &[layout.to_string_lossy().into_owned()]).unwrap_err();
        assert!(
            err == RESCAN,
            "a redirected layout root must be refused: {err}"
        );
        assert_eq!(
            std::fs::read(&payload).unwrap(),
            b"must survive",
            "nothing outside the layout may be deleted"
        );
    }

    #[test]
    fn non_layout_paths_are_refused_before_any_delete() {
        let layouts = vec![(PathBuf::from(r"C:\W\Temp"), "win_temp")];
        let err =
            delete_with(&layouts, || false, &[r"C:\Windows\System32".to_string()]).unwrap_err();
        assert!(err.starts_with("not a regenerable layout"));
    }

    #[test]
    fn unresolved_cache_sources_count_all_affected_layouts() {
        let root = crate::test_support::TempDir::new("source-coverage");
        let win = root.subdir("Windows");
        let data = root.subdir("ProgramData");
        let local = root.subdir("Local");
        std::fs::create_dir(win.join("Temp")).unwrap();
        for (machine, user, missing) in [
            (None, None, 4),
            (Some(data.as_path()), None, 3),
            (None, Some(local.as_path()), 1),
            (Some(data.as_path()), Some(local.as_path()), 0),
        ] {
            let layouts = cache_layouts(&win, machine, user);
            let result = scan_with(&layouts, false, true);
            assert_eq!(result.unverified, missing);
            assert_eq!(result.items.len(), 1);
            assert_eq!(result.items[0].reason, "win_temp");
        }
    }

    #[test]
    fn scan_distinguishes_unverified_layouts_from_absent_ones() {
        let dir = crate::test_support::TempDir::new("regenerable-scan");
        let normal = dir.subdir("Valid");
        let changed = dir.join("Changed");
        std::fs::write(&changed, b"not a directory").unwrap();
        let missing = dir.join("Missing");
        let result = scan_with(
            &LayoutSet {
                paths: vec![
                    (normal, "win_temp"),
                    (changed, "win_temp"),
                    (missing, "win_temp"),
                ],
                unverified: 0,
            },
            false,
            false,
        );
        assert_eq!(result.items.len(), 1);
        assert_eq!(serde_json::to_value(result).unwrap()["unverified"], 1);
    }

    #[cfg(windows)]
    #[test]
    fn confirmed_cache_batch_is_bound_to_the_scanned_directories() {
        use std::{cell::RefCell, rc::Rc};
        for change in [
            "unchanged",
            "replaced",
            "empty",
            "missing",
            "outside",
            "probe",
            "replayed",
            "expired",
            "rules",
        ] {
            let temp = crate::test_support::TempDir::new("cache-identity");
            let _guard = test_layouts::Fixture::new(&temp);
            let first = temp.join("Temp");
            let second = temp.subdir("CrashDumps");
            test_layouts::add_dump_root(&temp);
            let old = temp.join("Previous");
            let a = first.join("one.tmp");
            let b = second.join("two.tmp");
            std::fs::write(&a, b"one").unwrap();
            std::fs::write(&b, b"two").unwrap();
            let preferences = crate::test_support::TempDir::new("cache-settings");
            crate::ignore::with_test_ignore_path(preferences.join("ignore.json"), || {
                crate::ignore::save(&Default::default()).unwrap();
                let paths = vec![first.display().to_string(), second.display().to_string()];
                let target =
                    (change == "outside" || change == "probe").then_some(paths[0].as_str());
                let scan = scan_regenerable(target, change == "probe").unwrap();
                assert_eq!(scan.items.len(), if target.is_some() { 1 } else { 2 });
                let stamp = scan.rules_stamp;
                let before = crate::fsutil::local_directory_id(&second).unwrap();
                if matches!(change, "replaced" | "empty" | "missing") {
                    std::fs::rename(&second, &old).unwrap();
                    if change != "missing" {
                        std::fs::create_dir(&second).unwrap();
                        assert_ne!(before, crate::fsutil::local_directory_id(&second).unwrap());
                        if change == "replaced" {
                            std::fs::write(&b, b"new").unwrap();
                        }
                    }
                }
                if change == "rules" {
                    crate::ignore::add_name("sample").unwrap();
                }
                if change == "expired" {
                    let mut scans = SCANS.lock().unwrap();
                    scans
                        .iter_mut()
                        .find(|entry| entry.id == stamp)
                        .unwrap()
                        .created -= std::time::Duration::from_secs(901);
                }
                if change == "replayed" {
                    let report = delete_confirmed(&paths, &stamp).unwrap();
                    assert_eq!(report.cleaned, paths);
                    std::fs::write(&a, b"one").unwrap();
                    std::fs::write(&b, b"two").unwrap();
                }
                let events = Rc::new(RefCell::new(Vec::new()));
                let writes = events.clone();
                let request = match change {
                    "probe" => vec![paths[0].clone()],
                    "unchanged" => vec![paths[0].clone(), paths[0].clone(), paths[1].clone()],
                    _ => paths.clone(),
                };
                let answer = crate::fsutil::with_delete_observer(
                    move |path, done| {
                        if done {
                            writes.borrow_mut().push(path.to_owned())
                        }
                    },
                    || delete_confirmed(&request, &stamp),
                );
                if change == "unchanged" {
                    let report = answer.unwrap();
                    assert_eq!(report.cleaned, paths);
                    assert!(report.skipped.is_empty());
                    assert_eq!(*events.borrow(), [a.clone(), b.clone()]);
                    assert!(first.is_dir() && second.is_dir() && !a.exists() && !b.exists());
                    let single = scan_regenerable(Some(&paths[1]), false).unwrap();
                    std::fs::write(&b, b"new").unwrap();
                    let cleaned = delete_confirmed(&paths[1..], &single.rules_stamp).unwrap();
                    assert_eq!(cleaned.cleaned, paths[1..]);
                    assert!(!b.exists());
                    return;
                }
                assert!(
                    events.borrow().is_empty(),
                    "{change}: {:?} {answer:?}",
                    events.borrow()
                );
                assert!(answer.is_err(), "{change} must require a new scan");
                assert_eq!(std::fs::read(&a).unwrap(), b"one");
                if old.exists() {
                    assert_eq!(std::fs::read(old.join("two.tmp")).unwrap(), b"two");
                    if change == "replaced" {
                        assert_eq!(std::fs::read(&b).unwrap(), b"new");
                    } else {
                        assert!(!b.exists());
                    }
                } else {
                    assert_eq!(std::fs::read(&b).unwrap(), b"two");
                }
            });
        }
    }

    #[test]
    fn layout_rules_guard_each_tree_at_write_time() {
        let root = crate::test_support::TempDir::new("layout-ownership");
        let _layouts = test_layouts::Fixture::new(&root);
        let layout = root.join("Temp");
        let keep = layout.join("Keep");
        std::fs::create_dir_all(&keep).unwrap();
        let payload = keep.join("notes.txt");
        let allowed = layout.join("KeepExtra.tmp");
        std::fs::write(&payload, b"not cache").unwrap();
        std::fs::write(&allowed, b"cache").unwrap();
        let file = root.join("rules.json");
        let paths = [layout.display().to_string()];
        crate::ignore::with_test_ignore_path(file.clone(), || {
            let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            let sink = events.clone();
            crate::fsutil::with_delete_observer(
                move |path, done| {
                    sink.borrow_mut().push((path.to_owned(), done));
                },
                || {
                    std::fs::write(&file, b"broken").unwrap();
                    let denied = delete_regenerable(&paths);
                    assert!(events.borrow().is_empty());
                    assert!(denied.is_err());
                    assert!(payload.exists() && allowed.exists());
                    let protect = |path: &std::path::Path| {
                        crate::ignore::save(&crate::ignore::IgnoreList {
                            paths: vec![path.display().to_string()],
                            ..Default::default()
                        })
                        .unwrap()
                    };
                    crate::ignore::save(&Default::default()).unwrap();
                    let scan = scan_regenerable(None, false).unwrap();
                    protect(&layout);
                    assert_eq!(
                        delete_confirmed(&paths, &scan.rules_stamp).unwrap_err(),
                        "inventory:rules"
                    );
                    let _ = delete_regenerable(&paths);
                    assert!(events.borrow().is_empty());
                    protect(&payload);
                    let report = delete_regenerable(&paths).unwrap();
                    assert_eq!(report.skipped.len(), 1);
                    assert!(report.cleaned.is_empty());
                    assert_eq!(std::fs::read(&payload).unwrap(), b"not cache");
                    assert!(!allowed.exists());
                    assert_eq!(
                        events
                            .borrow()
                            .iter()
                            .filter(|(p, done)| p == &allowed && *done)
                            .count(),
                        1
                    );
                    assert!(events.borrow().iter().all(|(p, _)| p == &allowed));
                    crate::ignore::save(&Default::default()).unwrap();
                    let report = delete_regenerable(&paths).unwrap();
                    assert_eq!(report.cleaned, paths);
                    assert!(layout.exists() && !payload.exists());
                    assert_eq!(
                        events
                            .borrow()
                            .iter()
                            .filter(|(p, done)| p == &payload && *done)
                            .count(),
                        1
                    );
                },
            );
        });
    }

    #[test]
    fn a_pending_reboot_blocks_regenerable_deletion() {
        struct ResetReboot;
        impl Drop for ResetReboot {
            fn drop(&mut self) {
                crate::executor::reboot::reset_for_test();
            }
        }
        crate::executor::reboot::reset_for_test();
        let _reboot = ResetReboot;
        let root = crate::test_support::TempDir::new("regenclean-pending");
        let _layouts = test_layouts::Fixture::new(&root);
        let layout = root.join("Temp");
        let payload = layout.join("must-survive.bin");
        let sibling = root.subdir("not-a-layout").join("keep.bin");
        std::fs::write(&payload, b"pending payload").unwrap();
        std::fs::write(&sibling, b"unrelated payload").unwrap();
        let paths = [layout.to_string_lossy().into_owned()];

        crate::executor::reboot::mark_pending("source\u{0}key\u{0}Temp");
        let outcome = delete_regenerable(&paths);
        // Check the effect before the error: a missing reboot gate stays inside
        // this temp root and makes the preservation assertion red.
        assert_eq!(std::fs::read(&payload).unwrap(), b"pending payload");
        assert_eq!(
            outcome.unwrap_err(),
            crate::executor::reboot::PENDING_MESSAGE
        );
        assert_eq!(std::fs::read(&sibling).unwrap(), b"unrelated payload");

        // Same admitted fixture through the real entry point with the gate open:
        // prove the rejected call was not merely blocked by layout admission.
        crate::executor::reboot::reset_for_test();
        let report = delete_regenerable(&paths).unwrap();
        assert_eq!(report.cleaned, paths);
        assert!(report.skipped.is_empty());
        assert!(layout.is_dir());
        assert!(!payload.exists());
        assert_eq!(std::fs::read(&sibling).unwrap(), b"unrelated payload");
    }
}
