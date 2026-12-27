//! Locking-process diagnosis via the Windows Restart Manager (SOP §9.3).
//!
//! Diagnosis is read-only. An explicit stop checks the latest failed target,
//! the current holder and its live image under the cleanup lock. The image
//! must be within the recorded root: the app directory, or for app-less
//! cleanup the failed directory or the parent of a failed file.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// Failed cleanup paths and the root that owns them. Filled by the executor,
/// never by the webview; this is the only authorization for ending a process
/// from the cleanup report. App cleanups use the install root; app-less
/// cleanups authorize the reported directory, or the parent of a failed file.
fn failed_lock_roots() -> &'static Mutex<HashMap<String, String>> {
    static ROOTS: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    ROOTS.get_or_init(|| Mutex::new(HashMap::new()))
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

pub(crate) fn remember_failed_lock_roots(root: &str, paths: &[(String, bool)]) {
    let Ok(mut map) = failed_lock_roots().lock() else {
        return;
    };
    fill_failed_lock_roots(&mut map, root, paths);
}

fn authorized_lock_root_in(map: &HashMap<String, String>, target_path: &str) -> Option<String> {
    let target_key = crate::fsutil::path_key(std::path::Path::new(target_path))?;
    map.get(&target_key).cloned()
}

fn authorized_lock_root(target_path: &str) -> Option<String> {
    let map = failed_lock_roots().lock().ok()?;
    authorized_lock_root_in(&map, target_path)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LockingProcess {
    pub pid: u32,
    pub name: String,
    /// Full image path, empty when the process already exited or access is denied.
    #[serde(default)]
    pub path: String,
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
fn query_image_path(pid: u32) -> Option<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()? };
    let path = image_path_for(handle);
    unsafe {
        let _ = CloseHandle(handle);
    }
    path
}

#[cfg(windows)]
pub fn diagnose_locked_path(path: &str) -> Result<Vec<LockingProcess>, String> {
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
    apps.truncate(count.min(needed) as usize);
    Ok(apps
        .into_iter()
        .map(|app| {
            let end = app
                .strAppName
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(app.strAppName.len());
            LockingProcess {
                pid: app.Process.dwProcessId,
                name: String::from_utf16_lossy(&app.strAppName[..end]),
                path: query_image_path(app.Process.dwProcessId).unwrap_or_default(),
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

fn process_still_holds(pid: u32, holders: &[LockingProcess]) -> bool {
    holders.iter().any(|p| p.pid == pid)
}

/// End one process after verifying the live image path and re-checking that it
/// still holds the failed target. The caller must have obtained user
/// confirmation; this is never called automatically.
#[cfg(windows)]
pub fn end_locking_process(pid: u32, expected_path: &str, target_path: &str) -> Result<(), String> {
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
    let install_root = authorized_lock_root(target_path)
        .ok_or("path is not from the latest cleanup; re-run cleanup and retry")?;
    if !can_end_process(expected_path, &install_root) {
        return Err("process image is not a program under the install directory".into());
    }
    let holders = diagnose_locked_path(target_path)?;
    if !process_still_holds(pid, &holders) {
        return Err("process no longer holds this path; refresh the lock list".into());
    }
    let handle = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE,
            false,
            pid,
        )
    }
    .map_err(|e| format!("OpenProcess failed: {e}"))?;
    let result = (|| {
        let current = image_path_for(handle).ok_or("cannot read process image path")?;
        if !same_path(&current, expected_path) {
            return Err("process image changed; refresh the lock list".to_string());
        }
        if !can_end_process(&current, &install_root) {
            return Err("process image is outside the install directory".to_string());
        }
        unsafe { TerminateProcess(handle, 1) }
            .map_err(|e| format!("TerminateProcess failed: {e}"))?;
        if unsafe { WaitForSingleObject(handle, 5_000) } != WAIT_OBJECT_0 {
            return Err("process did not exit in time".to_string());
        }
        Ok(())
    })();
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
            name: "demo".into(),
            path: r"C:\Apps\Demo\demo.exe".into(),
        }];
        assert!(super::process_still_holds(42, &holders));
        assert!(!super::process_still_holds(43, &holders));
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
        assert!(
            super::end_locking_process(0, r"C:\Apps\Demo\demo.exe", r"C:\Apps\Demo\cache").is_err()
        );
        let this = std::process::id();
        assert!(
            super::end_locking_process(this, r"C:\Apps\Demo\demo.exe", r"C:\Apps\Demo\cache")
                .is_err()
        );
        assert!(
            super::end_locking_process(999_999, r"C:\Other\demo.exe", r"C:\Apps\Demo\cache")
                .is_err()
        );
    }
}
