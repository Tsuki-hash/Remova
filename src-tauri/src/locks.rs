//! Locking-process diagnosis via the Windows Restart Manager (SOP §9.3).
//!
//! Diagnosis is read-only. An explicit stop checks the latest failed target,
//! the current holder and its live image under the cleanup lock. The image
//! must be within the recorded root: the app directory, or for app-less
//! cleanup the failed directory or the parent of a failed file.

use crate::protection::tree::Mark;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Failed cleanup paths and the root that owns them. Filled by the executor,
/// never by the webview; this is the only authorization for ending a process
/// from the cleanup report. App cleanups use the install root; app-less
/// cleanups authorize the reported directory, or the parent of a failed file.
#[derive(Default)]
struct Failures {
    roots: HashMap<String, String>,
    files: HashMap<String, FailedFile>,
}
fn failed_lock_roots() -> &'static Mutex<Failures> {
    static ROOTS: OnceLock<Mutex<Failures>> = OnceLock::new();
    ROOTS.get_or_init(|| Mutex::new(Failures::default()))
}

#[derive(Clone)]
pub(crate) struct FailedFile {
    path: PathBuf,
    chain: Vec<Mark>,
    request: String,
}

thread_local! {
    static CONFLICTS:std::cell::RefCell<Option<HashMap<PathBuf,PathBuf>>>=const {std::cell::RefCell::new(None)};
}

/// The original kernel error stays intact. Capture only the failing leaf
/// during the current synchronous cleanup, never a follow-up directory walk.
pub(crate) fn note_conflict(root: &Path, path: &Path, error: &std::io::Error) {
    if matches!(error.raw_os_error(), Some(32 | 33)) {
        CONFLICTS.with_borrow_mut(|entries| {
            if let Some(entries) = entries {
                entries.insert(root.to_owned(), path.to_owned());
            }
        });
    }
}

pub(crate) fn capture_conflicts<T>(
    trees: &crate::protection::Trees,
    run: impl FnOnce() -> T,
) -> (T, HashMap<String, FailedFile>) {
    struct Reset(Option<HashMap<PathBuf, PathBuf>>);
    impl Drop for Reset {
        fn drop(&mut self) {
            CONFLICTS.set(self.0.take());
        }
    }
    let _reset = Reset(CONFLICTS.replace(Some(HashMap::new())));
    let result = run();
    let files = CONFLICTS
        .take()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(root, path)| {
            let tree = trees.get(root.to_str()?)?;
            if !path.starts_with(&root)
                || tree.blocked().is_some()
                || tree.members.get(&path)?.logical_file().is_none()
            {
                return None;
            }
            let chain = path
                .ancestors()
                .take_while(|p| p.starts_with(&root))
                .map(|p| tree.members.get(p).copied())
                .collect::<Option<Vec<_>>>()?;
            let request = crate::inventory::token().ok()?;
            Some((
                crate::fsutil::path_key(&root)?,
                FailedFile {
                    path,
                    chain,
                    request,
                },
            ))
        })
        .collect();
    (result, files)
}

const CHANGED: &str = "lock:unverified";
#[cfg(windows)]
impl FailedFile {
    fn pin(&self) -> Result<(Vec<crate::fsutil::DirPin>, crate::fsutil::DirPin), String> {
        // Attribute-only access still works under a conflicting data handle.
        // Omit FILE_SHARE_DELETE to keep this exact file through the final check.
        let (parents, leaf) =
            crate::fsutil::open_local_scan_leaf(&self.path, 0x80, 3).map_err(|_| CHANGED)?;
        if self.chain.is_empty()
            || self.chain.len() > parents.len() + 1
            || leaf.file_link_count().ok() != Some(1)
        {
            return Err(CHANGED.into());
        }
        for (expected, actual) in self
            .chain
            .iter()
            .zip(std::iter::once(&leaf).chain(parents.iter().rev()))
        {
            if Mark::read(actual).ok().as_ref() != Some(expected) {
                return Err(CHANGED.into());
            }
        }
        Ok((parents, leaf))
    }
}

fn fill_failed_lock_roots(map: &mut HashMap<String, String>, root: &str, paths: &[(String, bool)]) {
    map.clear();
    let root_key = crate::fsutil::path_key(std::path::Path::new(root));
    for (path, is_dir) in paths {
        let Some(path_key) = crate::fsutil::path_key(std::path::Path::new(path)) else {
            continue;
        };
        let owner_key = match root_key.clone() {
            Some(root) => root,
            None if *is_dir => path_key.clone(),
            None => std::path::Path::new(path)
                .parent()
                .and_then(crate::fsutil::path_key)
                .unwrap_or_default(),
        };
        if !owner_key.is_empty() {
            map.insert(path_key, owner_key);
        }
    }
}

// Only a writer that acquired the cleanup lock can retire the last report.
pub(crate) fn remember_failed_lock_roots(
    _guard: &std::sync::MutexGuard<'_, ()>,
    root: &str,
    paths: &[(String, bool)],
    mut files: HashMap<String, FailedFile>,
) {
    let Ok(mut map) = failed_lock_roots().lock() else {
        return;
    };
    fill_failed_lock_roots(&mut map.roots, root, paths);
    files.retain(|key, _| map.roots.contains_key(key));
    map.files = files;
}

fn authorized_lock_root_in(map: &HashMap<String, String>, target_path: &str) -> Option<String> {
    let target_key = crate::fsutil::path_key(std::path::Path::new(target_path))?;
    map.get(&target_key).cloned()
}

fn authorized_target(target_path: &str) -> Option<(String, FailedFile)> {
    let map = failed_lock_roots().lock().ok()?;
    let root = authorized_lock_root_in(&map.roots, target_path)?;
    let file = map
        .files
        .get(&crate::fsutil::path_key(Path::new(target_path))?)?;
    Some((root, file.clone()))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LockingProcess {
    pub pid: u32,
    pub name: String,
    /// Full image path, empty when the process already exited or access is denied.
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub confirmation: Option<String>,
}

#[cfg(windows)]
pub(crate) fn image_path_for(handle: windows::Win32::Foundation::HANDLE) -> Option<String> {
    use windows::core::PWSTR;
    use windows::Win32::System::Threading::{QueryFullProcessImageNameW, PROCESS_NAME_WIN32};

    let mut buf = vec![0u16; 32_768];
    let mut len = buf.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .ok()?;
    }
    Some(String::from_utf16_lossy(&buf[..len as usize]))
}

#[cfg(windows)]
pub(crate) fn process_created(handle: windows::Win32::Foundation::HANDLE) -> Option<u64> {
    use windows::Win32::{Foundation::FILETIME, System::Threading::GetProcessTimes};
    let mut start = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe {
        GetProcessTimes(handle, &mut start, &mut exit, &mut kernel, &mut user).ok()?;
    }
    Some(filetime(start))
}
#[cfg(windows)]
fn filetime(time: windows::Win32::Foundation::FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

#[cfg(windows)]
fn query_image_path(pid: u32, started: u64) -> Option<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()? };
    let path = if started != 0 && process_created(handle) == Some(started) {
        image_path_for(handle)
    } else {
        None
    };
    unsafe {
        let _ = CloseHandle(handle);
    }
    path
}

fn confirmation(request: &str, pid: u32, started: u64) -> Option<String> {
    if started == 0 || pid == 0 || request.is_empty() {
        return None;
    }
    let stamp = crate::path_seal::map_digest(format!("{request}/{pid}/{started}").as_bytes());
    (!stamp.is_empty()).then_some(stamp)
}

#[cfg(windows)]
pub fn diagnose_locked_path(path: &str) -> Result<Vec<LockingProcess>, String> {
    crate::fsutil::validate_native_name(path)?;
    if !crate::fsutil::is_local_drive_path(path) {
        return Err(CHANGED.into());
    }
    if let Some((_, file)) = authorized_target(path) {
        let _pins = file.pin()?;
        return holders(file.path.to_str().ok_or(CHANGED)?, Some(&file.request));
    }
    // A historical file can still be queried read-only. Never hand a
    // directory to Restart Manager or infer a new target from its contents.
    let (_parents, leaf) = match crate::fsutil::open_local_scan_leaf(Path::new(path), 0x80, 3) {
        Ok(held) => held,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(CHANGED.into()),
    };
    if Mark::read(&leaf)
        .ok()
        .and_then(|m| m.logical_file())
        .is_none()
    {
        return Err(CHANGED.into());
    }
    holders(path, None)
}

#[cfg(windows)]
fn holders(path: &str, request: Option<&str>) -> Result<Vec<LockingProcess>, String> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS};
    use windows::Win32::System::RestartManager::{
        RmEndSession, RmGetList, RmRegisterResources, RmStartSession, CCH_RM_SESSION_KEY,
        RM_PROCESS_INFO,
    };

    if path.trim().is_empty() {
        return Err("empty path".into());
    }
    if !crate::fsutil::is_local_drive_path(path) {
        return Err("path is not a local drive path".into());
    }
    crate::fsutil::validate_native_name(path)?;
    let wide = crate::fsutil::to_wide(path);
    let mut handle = 0u32;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    let started = unsafe { RmStartSession(&mut handle, 0, PWSTR(key.as_mut_ptr())) };
    if started != ERROR_SUCCESS {
        return Err(format!("RmStartSession failed: {}", started.0));
    }
    let files = [windows::core::PCWSTR(wide.as_ptr())];
    let registered = unsafe { RmRegisterResources(handle, Some(&files), None, None) };
    if registered != ERROR_SUCCESS {
        unsafe {
            let _ = RmEndSession(handle);
        }
        return Err(format!("RmRegisterResources failed: {}", registered.0));
    }
    let mut needed = 0u32;
    let mut count = 0u32;
    let mut reasons = 0u32;
    let probe = unsafe { RmGetList(handle, &mut needed, &mut count, None, &mut reasons) };
    if probe != ERROR_MORE_DATA && probe != ERROR_SUCCESS {
        unsafe {
            let _ = RmEndSession(handle);
        }
        return Err(format!("RmGetList failed: {}", probe.0));
    }
    let mut apps: Vec<RM_PROCESS_INFO> = vec![RM_PROCESS_INFO::default(); needed as usize];
    // The process set can grow between the sizing probe and the fill call.
    // Retry a bounded number of times instead of turning a race into an error.
    let mut status;
    let mut attempts = 0u32;
    loop {
        count = apps.len() as u32;
        status = unsafe {
            RmGetList(
                handle,
                &mut needed,
                &mut count,
                Some(apps.as_mut_ptr()),
                &mut reasons,
            )
        };
        if status != ERROR_MORE_DATA || attempts >= 3 {
            break;
        }
        attempts += 1;
        if needed as usize > apps.len() {
            apps.resize(needed as usize, RM_PROCESS_INFO::default());
        }
    }
    unsafe {
        let _ = RmEndSession(handle);
    }
    if status != ERROR_SUCCESS {
        return Err(format!("RmGetList failed: {}", status.0));
    }
    apps.truncate(count as usize);
    Ok(apps
        .into_iter()
        .map(|app| {
            let end = app
                .strAppName
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(app.strAppName.len());
            let pid = app.Process.dwProcessId;
            let start = filetime(app.Process.ProcessStartTime);
            let image = query_image_path(pid, start);
            LockingProcess {
                pid,
                confirmation: image
                    .as_ref()
                    .and_then(|_| confirmation(request?, pid, start)),
                name: String::from_utf16_lossy(&app.strAppName[..end]),
                path: image.unwrap_or_default(),
            }
        })
        .collect())
}

/// The only processes this app may end: a live `.exe` image that sits inside
/// a real install directory (never a drive root, system root or reparse shape).
fn can_end_process(image: &str, install_root: &str) -> bool {
    let Some(img) = crate::fsutil::path_key(std::path::Path::new(image)) else {
        return false;
    };
    let Some(root) = crate::fsutil::path_key(std::path::Path::new(install_root)) else {
        return false;
    };
    if !img.ends_with(".exe") || img == root {
        return false;
    }
    for part in [&img, &root] {
        if part.split('\\').any(|seg| seg == ".." || seg == ".") {
            return false;
        }
    }
    if !crate::safety::is_safe_fs(std::path::Path::new(image))
        || !crate::safety::is_safe_fs(std::path::Path::new(install_root))
    {
        return false;
    }
    img.starts_with(&format!("{root}\\"))
}

fn same_path(a: &str, b: &str) -> bool {
    match (
        crate::fsutil::path_key(std::path::Path::new(a)),
        crate::fsutil::path_key(std::path::Path::new(b)),
    ) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

fn process_still_holds(pid: u32, approved: &str, holders: &[LockingProcess]) -> bool {
    !approved.is_empty()
        && holders
            .iter()
            .any(|p| p.pid == pid && p.confirmation.as_deref() == Some(approved))
}

struct Approval<'a> {
    pid: u32,
    approved: &'a str,
    request: &'a str,
    image: &'a str,
    root: &'a str,
}

impl Approval<'_> {
    fn apply(
        &self,
        created: Option<u64>,
        current: Option<&str>,
        holders: impl FnOnce() -> Result<Vec<LockingProcess>, String>,
        end: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        if confirmation(self.request, self.pid, created.ok_or(CHANGED)?).as_deref()
            != Some(self.approved)
        {
            return Err(CHANGED.into());
        }
        let current = current.ok_or(CHANGED)?;
        if !same_path(current, self.image) || !can_end_process(current, self.root) {
            return Err(CHANGED.into());
        }
        if !process_still_holds(self.pid, self.approved, &holders()?) {
            return Err(CHANGED.into());
        }
        end()
    }
}

/// End one process after verifying the live image path and re-checking that it
/// still holds the failed target. The caller must have obtained user
/// confirmation; this is never called automatically.
#[cfg(windows)]
pub fn end_locking_process(
    pid: u32,
    expected_path: &str,
    target_path: &str,
    approved: &str,
) -> Result<(), String> {
    use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{
        OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    };

    if pid == 0 || pid == std::process::id() {
        return Err("refusing to end this process".into());
    }
    let _guard = crate::executor::CLEANUP_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if crate::executor::reboot::any_pending() {
        return Err(crate::executor::reboot::PENDING_MESSAGE.to_string());
    }
    crate::fsutil::validate_native_name(expected_path)?;
    crate::fsutil::validate_native_name(target_path)?;
    if !crate::fsutil::is_local_drive_path(expected_path)
        || !crate::fsutil::is_local_drive_path(target_path)
    {
        return Err("lock paths must be local drive paths".into());
    }
    if target_path.trim().is_empty() || !std::path::Path::new(target_path).is_absolute() {
        return Err("invalid lock target".into());
    }
    let (install_root, file) = authorized_target(target_path)
        .ok_or("path is not from the latest cleanup; re-run cleanup and retry")?;
    if !can_end_process(expected_path, &install_root) {
        return Err("process image is not a program under the install directory".into());
    }
    let _pins = file.pin()?;
    let handle = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE,
            false,
            pid,
        )
    }
    .map_err(|e| format!("OpenProcess failed: {e}"))?;
    // Both the final identity check and the confirmed action operate on
    // this very handle. Keep it open across the last Restart Manager query.
    let result = Approval {
        pid,
        approved,
        request: &file.request,
        image: expected_path,
        root: &install_root,
    }
    .apply(
        process_created(handle),
        image_path_for(handle).as_deref(),
        || holders(file.path.to_str().ok_or(CHANGED)?, Some(&file.request)),
        || {
            unsafe { TerminateProcess(handle, 1) }
                .map_err(|e| format!("TerminateProcess failed: {e}"))?;
            if unsafe { WaitForSingleObject(handle, 5_000) } != WAIT_OBJECT_0 {
                return Err("process did not exit in time".to_string());
            }
            Ok(())
        },
    );
    unsafe {
        let _ = CloseHandle(handle);
    }
    result
}

#[cfg(not(windows))]
pub fn diagnose_locked_path(_path: &str) -> Result<Vec<LockingProcess>, String> {
    Err("not windows".into())
}

#[cfg(not(windows))]
pub fn end_locking_process(
    _pid: u32,
    _expected_path: &str,
    _target_path: &str,
    _approved: &str,
) -> Result<(), String> {
    Err("not windows".into())
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    #[test]
    fn lock_diagnosis_never_probes_unc_or_device_paths() {
        for path in [
            r"\\server\share\locked.exe",
            r"\\?\C:\Apps\locked.exe",
            r"\\.\PhysicalDrive0",
            "relative\\path",
        ] {
            assert!(
                super::diagnose_locked_path(path).is_err(),
                "must reject {path} before contacting a remote or device object"
            );
        }
    }

    #[test]
    fn empty_path_is_rejected() {
        assert!(super::diagnose_locked_path("  ").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn missing_path_has_no_locking_processes() {
        let result = super::diagnose_locked_path(r"C:\RemovaNoSuchFile_xyz\missing.bin");
        assert!(result.is_ok(), "{result:?}");
        assert!(result.unwrap().is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn only_images_under_a_real_install_root_may_be_ended() {
        let root = r"C:\Apps\Demo";
        assert!(super::can_end_process(r"C:\Apps\Demo\demo.exe", root));
        assert!(super::can_end_process(r"C:\Apps\Demo\bin\demo.exe", root));
        assert!(!super::can_end_process(r"C:\Apps\DemoTool\demo.exe", root));
        assert!(!super::can_end_process(
            r"C:\Windows\System32\demo.exe",
            root
        ));
        assert!(!super::can_end_process(r"C:\Apps\Demo\demo.dll", root));
        assert!(!super::can_end_process(r"C:\Apps\Demo", root));
        assert!(!super::can_end_process(
            r"C:\Apps\Demo\..\Windows\demo.exe",
            root
        ));
        assert!(!super::can_end_process(r"C:\Apps\demo.exe", r"C:\Apps"));
        assert!(super::same_path(
            r"C:\Apps\Demo\Demo.EXE",
            r"c:/apps/demo/demo.exe"
        ));
        let holders = vec![super::LockingProcess {
            pid: 42,
            confirmation: Some("approved".into()),
            name: "demo".into(),
            path: r"C:\Apps\Demo\demo.exe".into(),
        }];
        assert!(super::process_still_holds(42, "approved", &holders));
        assert!(!super::process_still_holds(43, "approved", &holders));
    }

    #[test]
    fn lock_approval_is_for_one_process_lifetime_even_if_name_and_pid_match() {
        let check = |pid, started: u64, live: u64| {
            let holder = super::LockingProcess {
                pid: 42,
                name: "same".into(),
                path: r"C:\Apps\Demo\same.exe".into(),
                confirmation: super::confirmation("request", 42, live),
            };
            let prior = super::confirmation("request", 42, started).unwrap_or_default();
            super::process_still_holds(pid, &prior, std::slice::from_ref(&holder))
        };
        assert_ne!(
            super::confirmation("request", 42, 1234),
            super::confirmation("new", 42, 1234)
        );
        assert!(check(42, 1234, 1234));
        assert!(!check(43, 1234, 1234));
        assert!(!check(42, 1234, 1235));
        assert!(!check(42, 0, 0));
    }

    #[cfg(windows)]
    #[test]
    fn a_failed_tree_retains_only_the_reviewed_file_and_its_original_ancestors() {
        use crate::{
            fsutil,
            protection::tree::{Budget, Tree},
            test_support::TempDir,
        };
        use std::{fs, os::windows::fs::OpenOptionsExt};
        for kind in ["file", "directory", "nested"] {
            let fixture = TempDir::new("locked-leaf");
            let dir = fixture.subdir("app/cache");
            let base = if kind == "nested" {
                fixture.subdir("app/cache/sub")
            } else {
                dir.clone()
            };
            let name = base.join("index");
            fs::write(&name, b"cache").unwrap();
            let target = if kind == "file" { &name } else { &dir };
            let expected = Tree::inspect(target, &mut Budget::new());
            assert!(expected.blocked().is_none());
            let limit = expected.members.len();
            let trees = std::collections::HashMap::from([(target.display().to_string(), expected)]);
            let lock = fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&name)
                .unwrap();
            let (failed, files) = super::capture_conflicts(&trees, || {
                fsutil::PinnedLocalDeleteTree::with_entry_limit(target, limit)
            });
            assert!(matches!(failed,Err(ref e) if e.raw_os_error()==Some(32)));
            assert_eq!(files.len(), 1);
            let file = files.get(&fsutil::path_key(target).unwrap()).unwrap();
            assert_eq!(file.path, name);
            let _pins = file.pin().unwrap();
            let live = super::holders(file.path.to_str().unwrap(), Some(&file.request)).unwrap();
            let me = live
                .iter()
                .find(|p| p.pid == std::process::id())
                .expect("only the test process holds the file");
            let approved = me.confirmation.as_deref().unwrap();
            assert!(super::process_still_holds(me.pid, approved, &live));
            assert!(!super::process_still_holds(me.pid, "stale", &live));
            assert!(!super::process_still_holds(me.pid, approved, &[]));
            println!("reviewed {kind} resource=index original holder verified, stale and unrelated rejected");
            drop(_pins);
            drop(lock);
            let old = fixture.join("old");
            fs::rename(&name, &old).unwrap();
            fs::write(&name, b"cache").unwrap();
            assert!(file.pin().is_err());
            assert_eq!(fs::read(&name).unwrap(), b"cache");
            assert_eq!(fs::read(&old).unwrap(), b"cache");
            let (_, unrelated) = super::capture_conflicts(&trees, || {
                super::note_conflict(
                    target,
                    &base.join("unknown"),
                    &std::io::Error::from_raw_os_error(32),
                );
            });
            assert!(unrelated.is_empty());
        }
    }

    #[test]
    fn only_the_original_live_holder_can_trigger_a_confirmed_action() {
        let image = r"C:\Apps\Demo\demo.exe";
        let original = super::confirmation("request", 42, 455).unwrap();
        for change in [
            "same",
            "new-handle",
            "new-holder",
            "lost",
            "unreadable",
            "foreign",
            "other-root",
            "old-report",
            "rm-error",
        ] {
            let grant = super::Approval {
                pid: 42,
                approved: &original,
                request: if change == "old-report" {
                    "later"
                } else {
                    "request"
                },
                image,
                root: if change == "other-root" {
                    r"C:\Apps\Other"
                } else {
                    r"C:\Apps\Demo"
                },
            };
            let mut calls = 0;
            let result = grant.apply(
                match change {
                    "new-handle" => Some(456),
                    "unreadable" => None,
                    _ => Some(455),
                },
                Some(if change == "foreign" {
                    r"C:\Apps\Demo\second.exe"
                } else {
                    image
                }),
                || {
                    if change == "lost" {
                        return Ok(vec![]);
                    }
                    if change == "rm-error" {
                        return Err("access denied".into());
                    }
                    Ok(vec![super::LockingProcess {
                        pid: 42,
                        name: "same".into(),
                        path: image.into(),
                        confirmation: super::confirmation(
                            "request",
                            42,
                            if change == "new-holder" { 456 } else { 455 },
                        ),
                    }])
                },
                || {
                    calls += 1;
                    Ok(())
                },
            );
            assert_eq!(calls, usize::from(change == "same"), "{change}");
            assert_eq!(result.is_ok(), change == "same", "{change}");
            println!("mock action {change} calls={calls}");
        }
    }

    #[test]
    fn failed_lock_roots_authorize_only_remembered_targets() {
        // Pure map: these tests never touch the process-global authorization
        // table, so parallel pipeline tests cannot clear it mid-assertion.
        let mut map = std::collections::HashMap::new();
        super::fill_failed_lock_roots(
            &mut map,
            r"C:\Apps\R41Demo",
            &[(r"C:\Apps\R41Demo\cache".to_string(), true)],
        );
        assert_eq!(
            super::authorized_lock_root_in(&map, r"c:/apps/r41demo/cache"),
            Some(r"c:\apps\r41demo".to_string())
        );
        assert!(super::authorized_lock_root_in(&map, r"C:\Apps\R41Demo\other").is_none());
        super::fill_failed_lock_roots(&mut map, r"C:\Apps\R41Demo", &[]);
        assert!(super::authorized_lock_root_in(&map, r"C:\Apps\R41Demo\cache").is_none());
    }

    #[test]
    fn app_less_cleanup_authorizes_the_containing_directory() {
        let mut map = std::collections::HashMap::new();
        super::fill_failed_lock_roots(
            &mut map,
            "",
            &[(r"C:\Orphans\Demo\locked.dll".to_string(), false)],
        );
        assert_eq!(
            super::authorized_lock_root_in(&map, r"c:/orphans/demo/locked.dll"),
            Some(r"c:\orphans\demo".to_string())
        );
        super::fill_failed_lock_roots(&mut map, "", &[(r"C:\Orphans\Demo".to_string(), true)]);
        assert_eq!(
            super::authorized_lock_root_in(&map, r"C:\Orphans\Demo"),
            Some(r"c:\orphans\demo".to_string())
        );
    }

    #[cfg(windows)]
    #[test]
    fn end_process_refuses_self_and_unrelated_images() {
        assert!(super::end_locking_process(
            0,
            r"C:\Apps\Demo\demo.exe",
            r"C:\Apps\Demo\cache",
            "old"
        )
        .is_err());
        let this = std::process::id();
        assert!(super::end_locking_process(
            this,
            r"C:\Apps\Demo\demo.exe",
            r"C:\Apps\Demo\cache",
            "old"
        )
        .is_err());
        assert!(super::end_locking_process(
            999_999,
            r"C:\Other\demo.exe",
            r"C:\Apps\Demo\cache",
            "old"
        )
        .is_err());
    }
}
