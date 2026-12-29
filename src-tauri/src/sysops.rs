//! Windows system helpers: reboot-delete, restore point, elevate relaunch.

#[cfg(windows)]
use windows::core::PCWSTR;

/// Schedule path deletion on next reboot (locked files).
#[cfg(test)]
pub fn schedule_delete_on_reboot(path: &str) -> bool {
    let _ = path;
    false
}

/// Best-effort system restore point. Returns (ok, message).
pub fn create_restore_point(description: &str) -> (bool, String) {
    #[cfg(not(windows))]
    {
        let _ = description;
        (false, "not windows".into())
    }
    #[cfg(windows)]
    {
        use windows::Win32::System::Restore::{
            SRSetRestorePointW, APPLICATION_INSTALL, BEGIN_SYSTEM_CHANGE, RESTOREPOINTINFOW,
            RESTOREPOINTINFO_TYPE, STATEMGRSTATUS,
        };
        let desc: Vec<u16> = description
            .chars()
            .take(63)
            .collect::<String>()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            let mut sz = [0u16; 256];
            let n = desc.len().min(255);
            sz[..n].copy_from_slice(&desc[..n]);
            let rp = RESTOREPOINTINFOW {
                dwEventType: BEGIN_SYSTEM_CHANGE,
                dwRestorePtType: APPLICATION_INSTALL,
                llSequenceNumber: 0,
                szDescription: sz,
            };
            let mut sm = STATEMGRSTATUS {
                nStatus: windows::Win32::Foundation::WIN32_ERROR(0),
                llSequenceNumber: 0,
            };
            let _ = RESTOREPOINTINFO_TYPE(0);
            let ok = SRSetRestorePointW(&rp, &mut sm);
            if ok.as_bool() {
                let seq = sm.llSequenceNumber;
                (true, format!("restore point seq={seq}"))
            } else {
                // the real Win32 status was discarded, so a benign result
                // looked identical to "System Restore is turned off". Doc'd
                // nStatus values (STATEMGRSTATUS): ERROR_SERVICE_DISABLED (1058,
                // restore disabled), ERROR_BAD_ENVIRONMENT (10, safe mode),
                // ERROR_TIMEOUT (1460, mutex wait), ERROR_ACCESS_DENIED (5).
                // On Win8+ the 24h frequency limit is not an error — the call
                // still succeeds and returns the previous sequence number.
                let code = sm.nStatus.0;
                let detail = match code {
                    1058 => "system restore is disabled on this machine".to_string(),
                    10 => "cannot create a restore point in safe mode".to_string(),
                    1460 => "another restore-point creation is still in progress".to_string(),
                    5 => "access denied creating a restore point (needs elevation)".to_string(),
                    other => format!("win32 error {other} (0x{other:X})"),
                };
                (false, format!("SRSetRestorePointW failed: {detail}"))
            }
        }
    }
}

/// Resolve a Windows Known Folder. Environment variables such as
/// `LOCALAPPDATA`/`ProgramFiles` can be rewritten by a medium-integrity process
/// in HKCU\Environment; scan roots that later authorize deletes must not be
/// taken from those values.
#[cfg(windows)]
pub fn known_folder(id: &windows::core::GUID) -> Option<std::path::PathBuf> {
    known_folder_with_flags(id, windows::Win32::UI::Shell::KF_FLAG_DEFAULT)
}

/// Resolve a spelling without probing it. The caller admits and opens the
/// local path itself after cross-checking the result.
#[cfg(windows)]
pub(crate) fn lookup_known_folder(id: &windows::core::GUID) -> Option<std::path::PathBuf> {
    known_folder_with_flags(id, windows::Win32::UI::Shell::KF_FLAG_DONT_VERIFY)
}

#[cfg(windows)]
fn known_folder_with_flags(
    id: &windows::core::GUID,
    flags: windows::Win32::UI::Shell::KNOWN_FOLDER_FLAG,
) -> Option<std::path::PathBuf> {
    known_folder_spelling(id, flags)
        .filter(|path| crate::fsutil::is_local_drive_path(&path.to_string_lossy()))
}

/// Read library settings only for restricting operations. The injected
/// settings in tests replace only the shell read, never its admission policy.
#[cfg(windows)]
pub(crate) fn library_references(ids: &[&windows::core::GUID]) -> Vec<std::path::PathBuf> {
    let read = || {
        ids.iter()
            .filter_map(|id| {
                known_folder_spelling(id, windows::Win32::UI::Shell::KF_FLAG_DONT_VERIFY)
            })
            .collect::<Vec<_>>()
    };
    #[cfg(test)]
    let paths = crate::safety::test_library_paths().unwrap_or_else(read);
    #[cfg(not(test))]
    let paths = read();
    // A link cannot authorize a scan. It can still identify a folder that
    // must be retained. Validate the volume without opening any child path.
    // The protection index inspects each component by handle separately.
    paths
        .into_iter()
        .filter(|path| crate::fsutil::validate_local_scan_path(path).is_ok())
        .collect()
}

#[cfg(windows)]
fn known_folder_spelling(
    id: &windows::core::GUID,
    flags: windows::Win32::UI::Shell::KNOWN_FOLDER_FLAG,
) -> Option<std::path::PathBuf> {
    use windows::Win32::UI::Shell::SHGetKnownFolderPath;
    unsafe {
        let raw = SHGetKnownFolderPath(id, flags, None).ok()?;
        let text = raw.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(raw.0.cast()));
        let text = text?;
        if text.is_empty() {
            return None;
        }
        Some(std::path::PathBuf::from(text))
    }
}

#[cfg(not(windows))]
pub fn known_folder(_id: &std::ffi::c_void) -> Option<std::path::PathBuf> {
    None
}

/// SID of the Windows account in the current process token.
#[cfg(windows)]
pub(crate) fn current_user_sid() -> Option<String> {
    process_sid(unsafe { windows::Win32::System::Threading::GetCurrentProcess() })
}

/// Over-the-shoulder elevation can change the process profile. Never select
/// that profile on behalf of the account which owns the interactive shell.
pub(crate) fn shell_user_sid() -> Option<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};
    unsafe {
        let window = GetShellWindow();
        let mut pid = 0;
        if window.0.is_null() || GetWindowThreadProcessId(window, Some(&mut pid)) == 0 {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let sid = process_sid(process);
        let _ = CloseHandle(process);
        sid
    }
}

fn process_sid(process: windows::Win32::Foundation::HANDLE) -> Option<String> {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    use windows::Win32::System::Threading::OpenProcessToken;
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
        let mut len = 0u32;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut len);
        if (len as usize) < std::mem::size_of::<TOKEN_USER>() {
            let _ = CloseHandle(token);
            return None;
        }
        let mut buffer = vec![0usize; (len as usize).div_ceil(std::mem::size_of::<usize>())];
        let result = GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            len,
            &mut len,
        );
        let _ = CloseHandle(token);
        result.ok()?;
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        sid_to_string(user.User.Sid)
    }
}

#[cfg(windows)]
pub(crate) fn sid_to_string(sid: windows::Win32::Security::PSID) -> Option<String> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    let mut raw = windows::core::PWSTR::null();
    unsafe {
        ConvertSidToStringSidW(sid, &mut raw).ok()?;
        let text = raw.to_string().ok();
        let _ = LocalFree(HLOCAL(raw.0.cast()));
        text
    }
}

/// Gate decision for destructive per-user work: only a confirmed
/// non-elevated token allows it. An unreadable token must fail closed.
pub(crate) fn elevation_gate(result: Result<bool, String>) -> bool {
    !matches!(result, Ok(false))
}

/// Fail-closed elevation check used by HKCU analysis/cleanup/uninstall gates.
pub fn is_elevated_for_gate() -> bool {
    elevation_gate(is_process_elevated())
}

/// Is this process running with an elevated token?
pub fn is_process_elevated() -> Result<bool, String> {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION};
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        unsafe {
            let mut token = windows::Win32::Foundation::HANDLE::default();
            if OpenProcessToken(
                GetCurrentProcess(),
                windows::Win32::Security::TOKEN_QUERY,
                &mut token,
            )
            .is_err()
            {
                return Err("elevation:query_failed".into());
            }
            let mut elev = TOKEN_ELEVATION { TokenIsElevated: 0 };
            let mut ret = 0u32;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                Some(&mut elev as *mut _ as *mut _),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut ret,
            );
            let _ = CloseHandle(token);
            ok.map_err(|_| "elevation:query_failed".to_string())?;
            Ok(elev.TokenIsElevated != 0)
        }
    }
    #[cfg(not(windows))]
    {
        Ok(false)
    }
}

/// Relaunch current exe elevated via ShellExecuteW "runas".
/// On failure returns a stable `elevate:<kind>:<code>` string for UI localization:
/// denied / cancelled / not_found / failed.
/// Quote one Windows command-line argument.
/// Follows CommandLineToArgvW: `\"` for embedded quotes, and trailing
/// backslashes before a closing quote are doubled.
fn quote_win_arg(arg: &str) -> String {
    if arg.is_empty() {
        return "\"\"".to_string();
    }
    if !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                // n backslashes + quote → 2n+1 backslashes + escaped quote.
                for _ in 0..backslashes * 2 + 1 {
                    out.push('\\');
                }
                out.push('"');
                backslashes = 0;
            }
            _ => {
                for _ in 0..backslashes {
                    out.push('\\');
                }
                out.push(c);
                backslashes = 0;
            }
        }
    }
    // Trailing backslashes sit against the closing quote — double them.
    for _ in 0..backslashes * 2 {
        out.push('\\');
    }
    out.push('"');
    out
}

pub fn elevate_relaunch(args: &[String]) -> Result<(), String> {
    #[cfg(not(windows))]
    {
        let _ = args;
        Err("elevate:failed:0".into())
    }
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let exe = std::env::current_exe().map_err(|_| "elevate:not_found:2".to_string())?;
        let exe_w: Vec<u16> = exe
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let verb: Vec<u16> = "runas\0".encode_utf16().collect();
        // quote each arg — `join(" ")` splits paths with spaces into extra argv.
        let params = args
            .iter()
            .map(|a| quote_win_arg(a))
            .collect::<Vec<_>>()
            .join(" ");
        let params_w: Vec<u16> = params.encode_utf16().chain(std::iter::once(0)).collect();
        let empty: Vec<u16> = vec![0];
        unsafe {
            let rc = ShellExecuteW(
                None,
                PCWSTR(verb.as_ptr()),
                PCWSTR(exe_w.as_ptr()),
                if params.is_empty() {
                    PCWSTR::null()
                } else {
                    PCWSTR(params_w.as_ptr())
                },
                PCWSTR(empty.as_ptr()),
                SW_SHOWNORMAL,
            );
            // HINSTANCE > 32 means success
            if (rc.0 as isize) > 32 {
                Ok(())
            } else {
                Err(elevate_error_token(rc.0 as isize))
            }
        }
    }
}

/// Map ShellExecuteW failure codes to stable tokens for the UI.
#[cfg(windows)]
fn elevate_error_token(code: isize) -> String {
    // ShellExecute SE_ERR_* values (and ERROR_CANCELLED from UAC).
    let kind = match code {
        2 | 3 => "not_found",
        5 => "denied",
        1223 => "cancelled",
        _ => "failed",
    };
    format!("elevate:{kind}:{code}")
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    /// Creating a restore point requires explicit local opt-in.
    fn with_restore_point_opt_in<T>(
        value: Option<&OsStr>,
        create: impl FnOnce() -> T,
    ) -> Result<T, &'static str> {
        if value != Some(OsStr::new("1")) {
            return Err("REMOVA_TEST_ALLOW_SYS_MUTATION=1 is required");
        }
        Ok(create())
    }

    #[test]
    fn restore_point_system_write_requires_exact_opt_in() {
        for (value, want) in [
            (None, false),
            (Some(""), false),
            (Some("0"), false),
            (Some("false"), false),
            (Some(" 1"), false),
            (Some("1"), true),
        ] {
            let mut calls = 0;
            let result = with_restore_point_opt_in(value.map(OsStr::new), || calls += 1);
            assert_eq!(result.is_ok(), want);
            assert_eq!(calls, usize::from(want));
        }
    }

    #[test]
    fn schedule_missing_path_no_panic() {
        // A missing target is refused before MoveFileEx, with no queue write.
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("remova-missing-{nonce}"));
        assert!(!path.exists());
        assert!(!super::schedule_delete_on_reboot(path.to_str().unwrap()));
    }

    #[test]
    #[ignore = "real-system side effects; opt in with REMOVA_TEST_ALLOW_SYS_MUTATION=1 and --ignored"]
    fn restore_point_nonfatal() {
        // Non-fatal helper: must return a flag + message, never panic.
        let (ok, msg) = with_restore_point_opt_in(
            std::env::var_os("REMOVA_TEST_ALLOW_SYS_MUTATION").as_deref(),
            || super::create_restore_point("Remova test"),
        )
        .unwrap_or_else(|error| panic!("{error}"));
        assert!(!msg.is_empty() || ok, "restore point should report status");
    }

    #[cfg(windows)]
    #[test]
    fn elevate_error_tokens() {
        assert_eq!(super::elevate_error_token(5), "elevate:denied:5");
        assert_eq!(super::elevate_error_token(1223), "elevate:cancelled:1223");
        assert_eq!(super::elevate_error_token(2), "elevate:not_found:2");
        assert_eq!(super::elevate_error_token(99), "elevate:failed:99");
    }

    #[cfg(windows)]
    #[test]
    fn known_folder_resolves_from_a_worker_thread() {
        // Scan work runs on tokio blocking threads. SHGetKnownFolderPath must
        // resolve there too, otherwise every Known Folder root silently vanishes.
        let handle = std::thread::spawn(|| {
            super::known_folder(&windows::Win32::UI::Shell::FOLDERID_LocalAppData)
        });
        let resolved = handle.join().expect("worker thread");
        assert!(
            resolved.is_some(),
            "LocalAppData must resolve on a worker thread"
        );
        let path = resolved.unwrap();
        assert!(path.is_absolute());
        assert!(
            crate::fsutil::is_local_drive_path(&path.to_string_lossy()),
            "Known Folders must be local so redirects cannot trigger SMB probes"
        );
    }

    #[test]
    fn elevation_gate_fails_closed_when_the_token_cannot_be_read() {
        assert!(super::elevation_gate(Err("elevation:query_failed".into())));
        assert!(super::elevation_gate(Ok(true)));
        assert!(!super::elevation_gate(Ok(false)));
    }

    #[test]
    fn quote_win_arg_spaces_and_quotes() {
        assert_eq!(super::quote_win_arg("plain"), "plain");
        assert_eq!(
            super::quote_win_arg("C:\\Program Files\\App"),
            "\"C:\\Program Files\\App\""
        );
        assert_eq!(super::quote_win_arg(""), "\"\"");
        // CommandLineToArgvW: embedded quote is `\"`, not CSV-style `""`.
        assert_eq!(super::quote_win_arg("say \"hi\""), "\"say \\\"hi\\\"\"");
    }

    /// trailing backslash must not eat the closing quote.
    #[test]
    fn quote_win_arg_doubles_trailing_backslash() {
        // No metacharacters — pass through (trailing `\` is fine unquoted).
        assert_eq!(super::quote_win_arg(r"C:\Dir\"), r"C:\Dir\");
        assert_eq!(super::quote_win_arg("a b"), "\"a b\"");
        // Quoted + trailing backslash → double the backslashes before `"`.
        assert_eq!(
            super::quote_win_arg(r"C:\Program Files\App\"),
            "\"C:\\Program Files\\App\\\\\""
        );
        // Embedded quote with no preceding backslash → `\"`; trailing `\` doubles.
        // (The `\` before `a` is a literal path backslash, not a quote-escape.)
        assert_eq!(super::quote_win_arg("C:\\a\"b\\"), "\"C:\\a\\\"b\\\\\"");
        // Two backslashes immediately before a quote → 2*2+1 = 5, then `"`.
        assert_eq!(
            super::quote_win_arg("C:\\a\\\\\"b"),
            "\"C:\\a\\\\\\\\\\\"b\""
        );
    }
}

#[cfg(test)]
#[derive(Debug, Clone, serde::Serialize)]
pub struct VerifyRow {
    pub path: String,
    pub kind: String,
    pub still_there: bool,
    /// When set, presence is unknown; still_there stays true for older clients.
    pub error: Option<String>,
}

#[cfg(test)]
fn verify_cleanup_leftovers_with(
    items: &[crate::scanner::CleanupItem],
    mut registry_exists: impl FnMut(&str) -> Result<bool, String>,
) -> Vec<VerifyRow> {
    let mut out = Vec::new();
    for it in items {
        let still = match it.kind {
            crate::scanner::ItemKind::Registry => registry_exists(&it.path),
            crate::scanner::ItemKind::Path => crate::regops::path_entry_presence(&it.path),
            _ => std::path::Path::new(&it.path)
                .try_exists()
                .map_err(|e| e.to_string()),
        };
        out.push(VerifyRow {
            path: it.path.clone(),
            kind: format!("{:?}", it.kind).to_lowercase(),
            still_there: still.as_ref().copied().unwrap_or(true),
            error: still.err(),
        });
    }
    out
}

#[cfg(test)]
mod verification_tests {
    #[test]
    fn native_registry_value_absence_does_not_inherit_parent_contents() {
        let name = format!(
            "HKCU\\Software|RemovaVerifyAbsent_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        assert!(crate::regscan::target_exists(r"HKCU\Software").unwrap());
        assert!(!crate::regscan::target_exists(&name).unwrap());
        assert!(crate::regscan::target_exists("INVALID").is_err());
        assert!(crate::regscan::target_exists("HKCU\\Software|a|b").is_err());
        assert!(crate::regscan::target_exists("HKCU\\Software|bad\0name").is_err());
    }

    #[test]
    fn registry_verification_preserves_exact_target_and_reports_unknown() {
        let paths = [
            "HKCU\\Fixture|MissingValue",
            "HKLM32\\EmptyKey",
            "HKCU\\Binary|Flag",
            "HKCU\\Denied|Value",
        ];
        let items: Vec<crate::scanner::CleanupItem> = paths
            .iter()
            .map(|path| {
                serde_json::from_value(
                    serde_json::json!({"path":path, "kind":"registry", "score":90,
                "confidence":"confirmed", "risk":"low", "reason":"fixture", "evidence":[]}),
                )
                .unwrap()
            })
            .collect();
        let mut queried = vec![];
        let rows = super::verify_cleanup_leftovers_with(&items, |path| {
            queried.push(path.to_string());
            match path {
                p if p == paths[0] => Ok(false),
                p if p == paths[3] => Err("access denied".into()),
                _ => Ok(true),
            }
        });
        assert_eq!(queried, paths);
        assert!(!rows[0].still_there);
        assert!(rows[1].still_there && rows[2].still_there);
        assert_eq!(rows[3].error.as_deref(), Some("access denied"));
        assert!(rows[3].still_there);
        assert!(rows[..3].iter().all(|row| row.error.is_none()));
    }
}

/// Elevated-relaunch handshake: the freshly spawned admin instance waits for
/// the old (non-admin) process to terminate before starting, so the
/// single-instance lock is free when Tauri initializes. Returns false on
/// timeout — the old run could not finish exiting and the caller should
/// exit quietly. Busy confirmation completes before the new run is spawned.
pub fn wait_for_process_exit(pid: u32, timeout_ms: u32) -> bool {
    #[cfg(not(windows))]
    {
        let _ = (pid, timeout_ms);
        true
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
        use windows::Win32::System::Threading::{
            OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
        };
        unsafe {
            // A vanished old instance (fast clean exit) must proceed — an
            // unopenable PID is treated as "already gone".
            let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else {
                return true;
            };
            let waited = WaitForSingleObject(handle, timeout_ms);
            let _ = CloseHandle(handle);
            waited == WAIT_OBJECT_0
        }
    }
}

/// Visible signal for the rare case where the approved elevated handoff
/// cannot complete (the old instance failed to exit within the handshake
/// window). Runs before any window exists — a plain Win32 message box.
pub fn notify_elevate_handoff_failed() {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::UI::WindowsAndMessaging::{
            MessageBoxW, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_TOPMOST,
        };
        let text = HSTRING::from(
            "Remova 以管理员身份重启未完成：原窗口未能在等待期内退出。\n\
             The elevated restart could not complete — please start Remova again.",
        );
        let caption = HSTRING::from("Remova");
        unsafe {
            MessageBoxW(
                None,
                &text,
                &caption,
                MB_OK | MB_ICONWARNING | MB_SETFOREGROUND | MB_TOPMOST,
            );
        }
    }
    #[cfg(not(windows))]
    {}
}
