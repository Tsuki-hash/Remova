//! Official uninstaller command resolution and launch.

use super::OfficialUninstallResult;
use crate::msi_target::{resolve_uninstall_exe, uninstall_exe_is_absolute};

fn system_uninstall_tool(relative: &str) -> Option<String> {
    let tool = crate::regops::sys_tool(relative);
    (!tool.is_empty()).then_some(tool)
}

/// Build argv for the official uninstaller (parity with Python `build_uninstall_command`).
/// Store packages (`remova-store:<PackageFullName>`) map to PowerShell Remove-AppxPackage.
pub fn build_uninstall_command(
    uninstall_string: &str,
    quiet_uninstall: &str,
    prefer_quiet: bool,
) -> Option<Vec<String>> {
    let normal = uninstall_string.trim();
    let quiet = quiet_uninstall.trim();
    if let Some(code) = crate::msi_target::resolve(normal, quiet).ok()? {
        return Some(vec![
            system_uninstall_tool("msiexec.exe")?,
            "/x".into(),
            code,
            "/qn".into(),
            "/norestart".into(),
        ]);
    }
    let raw = if prefer_quiet && !quiet.is_empty() {
        quiet
    } else {
        normal
    };
    if raw.is_empty() {
        return None;
    }

    if let Some(full) = raw.strip_prefix("remova-store:") {
        let full = full.trim();
        // Package family names are [A-Za-z0-9._-] only — never interpolate into PS unvalidated.
        if full.is_empty()
            || full.len() > 200
            || !full
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        {
            return None;
        }
        return Some(vec![
            system_uninstall_tool(r"WindowsPowerShell\v1.0\powershell.exe")?,
            "-NoProfile".into(),
            "-NonInteractive".into(),
            "-Command".into(),
            // No surrounding quotes: charset already excludes quote/space/metachars.
            format!("Remove-AppxPackage -Package {full} -ErrorAction Stop"),
        ]);
    }

    let argv = crate::msi_target::split(raw)?;
    argv.first().filter(|s| !s.is_empty())?;
    Some(argv)
}

/// Why an elevated launch of a third-party uninstaller image was refused.
#[derive(Debug, PartialEq, Eq)]
enum ElevatedImageTrust {
    Trusted,
    /// The image is not a local-volume file with a reparse-free prefix chain.
    UntrustedLocation,
    /// A standard account can write the image or the directory holding it, so
    /// it can be swapped between the scan and this launch.
    WritableByStandardAccount,
    /// The security descriptor could not be read; fail closed.
    Unverifiable,
}

impl ElevatedImageTrust {
    fn message(&self) -> &'static str {
        match self {
            Self::Trusted => "",
            Self::UntrustedLocation => {
                "elevated uninstall image is not on a local volume without reparse points; refused"
            }
            Self::WritableByStandardAccount => {
                "elevated uninstall image is writable by a standard account; refused"
            }
            Self::Unverifiable => {
                "elevated uninstall image permissions could not be verified; refused"
            }
        }
    }
}

/// Access bits that let a standard account replace the image or its directory:
/// FILE_WRITE_DATA (FILE_ADD_FILE on a directory), FILE_APPEND_DATA
/// (FILE_ADD_SUBDIRECTORY), FILE_WRITE_EA, FILE_WRITE_ATTRIBUTES, DELETE,
/// WRITE_DAC, WRITE_OWNER and FILE_DELETE_CHILD. The generic rights are
/// included because an ACE may store them unmapped: GENERIC_WRITE and
/// GENERIC_ALL both grant the write bits above.
const STANDARD_ACCOUNT_WRITE_MASK: u32 = 0x0000_0002
    | 0x0000_0004
    | 0x0000_0010
    | 0x0000_0100
    | 0x0001_0000
    | 0x0004_0000
    | 0x0008_0000
    | 0x0000_0040
    | 0x4000_0000
    | 0x1000_0000;

// Creating a sibling at a volume root cannot replace an existing child.
// Windows normally grants Authenticated Users FILE_ADD_SUBDIRECTORY there.
// Retain FILE_DELETE_CHILD and rights that permit changing the root ACL.
const ROOT_REPLACEMENT_MASK: u32 = 0x0000_0040 | 0x0004_0000 | 0x0008_0000 | 0x1000_0000;

/// SIDs whose write access to an elevated launch target is expected: SYSTEM,
/// the local Administrators group, and the service identities that own Windows
/// components. Everything else counts as standard-account writable.
#[cfg(windows)]
fn sid_is_privileged(sid: &str) -> bool {
    matches!(
        sid,
        "S-1-5-18"
            | "S-1-5-32-544"
            | "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464"
    )
}

#[cfg(windows)]
fn owner_can_rewrite_acl(owner: Option<&str>, explicit_owner_rights: bool) -> Result<bool, String> {
    let owner = owner.ok_or("owner unavailable")?;
    Ok(!sid_is_privileged(owner) && !explicit_owner_rights)
}

/// Inspect the owner and the DACL on the same handle. An applicable OWNER
/// RIGHTS ACE replaces the owner's implicit grant. Explicit grants, including
/// grants to OWNER RIGHTS itself, must still pass the normal mask check.
#[cfg(windows)]
fn object_grants_standard_write(path: &std::path::Path, mask: u32) -> Result<bool, String> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::{LocalFree, HANDLE, HLOCAL};
    use windows::Win32::Security::Authorization::{GetSecurityInfo, SE_FILE_OBJECT};
    use windows::Win32::Security::{
        GetAce, ACL, DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
        PSID,
    };
    use windows::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_READ_ATTRIBUTES, READ_CONTROL,
    };
    struct Descriptor(PSECURITY_DESCRIPTOR);
    impl Drop for Descriptor {
        fn drop(&mut self) {
            unsafe {
                let _ = LocalFree(HLOCAL(self.0 .0));
            }
        }
    }
    let file = std::fs::OpenOptions::new()
        .access_mode(READ_CONTROL.0 | FILE_READ_ATTRIBUTES.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .map_err(|_| "security descriptor unavailable")?;
    if file
        .metadata()
        .map_err(|_| "metadata unavailable")?
        .file_attributes()
        & FILE_ATTRIBUTE_REPARSE_POINT.0
        != 0
    {
        return Err("unexpected link".into());
    }
    unsafe {
        let mut owner = PSID::default();
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        GetSecurityInfo(
            HANDLE(file.as_raw_handle()),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            Some(&mut dacl),
            None,
            Some(&mut descriptor),
        )
        .ok()
        .map_err(|_| "security descriptor unavailable")?;
        let _sd = Descriptor(descriptor);
        if dacl.is_null() {
            return Ok(true);
        }
        let owner = (!owner.0.is_null())
            .then(|| crate::sysops::sid_to_string(owner))
            .flatten();
        let mut explicit_owner_rights = false;
        for index in 0..(*dacl).AceCount {
            let mut ace = std::ptr::null_mut();
            GetAce(dacl, index.into(), &mut ace).map_err(|_| "access control entry unreadable")?;
            let header = &*(ace as *const windows::Win32::Security::ACE_HEADER);
            if header.AceFlags & 0x08 != 0 {
                continue;
            }
            // Ordinary access allow/deny ACEs share the same SID layout.
            if !matches!(header.AceType, 0 | 1) {
                return Err("unsupported access control entry".into());
            }
            let entry = &*(ace as *const windows::Win32::Security::ACCESS_ALLOWED_ACE);
            let sid = PSID(std::ptr::addr_of!(entry.SidStart).cast_mut().cast());
            let principal =
                crate::sysops::sid_to_string(sid).ok_or("access principal unavailable")?;
            explicit_owner_rights |= principal == "S-1-3-4";
            if header.AceType == 0 && !sid_is_privileged(&principal) && entry.Mask & mask != 0 {
                return Ok(true);
            }
        }
        owner_can_rewrite_acl(owner.as_deref(), explicit_owner_rights)
    }
}

/// Injectable core of the elevated-launch trust decision, so the allow, refuse
/// and unverifiable outcomes are testable without touching a real ACL.
fn elevated_image_trust_with(
    exe: &str,
    local_volume: impl FnOnce(&str) -> bool,
    standard_writable: impl Fn(&std::path::Path, u32) -> Result<bool, String>,
) -> ElevatedImageTrust {
    if !local_volume(exe) {
        return ElevatedImageTrust::UntrustedLocation;
    }
    let path = std::path::Path::new(exe);
    // The image itself, plus every directory that could replace it. The drive
    // root is the last real ancestor; `ancestors()` ends with an empty path,
    // which is not an object and must not be queried.
    for target in std::iter::once(path)
        .chain(path.ancestors().skip(1))
        .filter(|target| !target.as_os_str().is_empty())
    {
        let mask = if target.parent().is_none() {
            ROOT_REPLACEMENT_MASK
        } else {
            STANDARD_ACCOUNT_WRITE_MASK
        };
        match standard_writable(target, mask) {
            Ok(true) => return ElevatedImageTrust::WritableByStandardAccount,
            Ok(false) => {}
            Err(_) => return ElevatedImageTrust::Unverifiable,
        }
    }
    ElevatedImageTrust::Trusted
}

/// An elevated Remova runs a machine-registered uninstall string as
/// administrator. The registry record proves where the vendor said the
/// uninstaller lives; it says nothing about whether a standard account can
/// still rewrite that file or its directory. Verify the object itself before
/// handing it an elevated token.
#[cfg(windows)]
fn elevated_image_trust(exe: &str) -> ElevatedImageTrust {
    elevated_image_trust_with(
        exe,
        crate::fsutil::is_local_drive_path,
        object_grants_standard_write,
    )
}

/// Windows' own uninstall paths (MSI, Store, and the System32 tools bare names
/// are pinned to) are launched through System32 and are not third-party images.
fn is_system_uninstall_image(exe: &str) -> bool {
    let system32 = crate::regops::system32_dir();
    !system32.is_empty()
        && exe.len() > system32.len()
        && exe
            .get(..system32.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(&system32))
        && exe.as_bytes()[system32.len()] == b'\\'
}

#[cfg(test)]
fn split_win_args(s: &str) -> Vec<String> {
    crate::msi_target::split(s).unwrap_or_default()
}

/// Success codes describe the process. Residual cleanup still needs the
/// product registration check, and 1641 already started a reboot.
fn uninstaller_exit_ok(code: Option<i32>) -> bool {
    matches!(code, Some(0 | 3010 | 1641))
}

/// Diagnostic classification only for Windows Installer. Errors never grant
/// permission to remove residual files, even if the registration is missing.
fn classify_uninstaller_exit(code: Option<i32>) -> &'static str {
    match code {
        Some(0) => "ok",
        Some(3010) => "reboot_required",
        Some(1641) => "reboot_initiated",
        Some(1602) => "user_cancelled",
        Some(1605) => "product_absent",
        Some(1610) => "config_corrupt",
        Some(1612) => "install_source_missing",
        Some(1618) => "another_install_running",
        Some(1603) => "fatal_or_source_missing",
        Some(1614) => "product_not_installed",
        Some(_) => "unknown_failure",
        None => "no_exit_code",
    }
}

/// 1641 means the uninstaller already started the reboot; 3010 merely requests one.
fn uninstaller_reboot_initiated(code: Option<i32>) -> bool {
    code == Some(1641)
}

/// Map one uninstaller exit to the session-wide reboot gate. Kept separate so
/// the producer link (1641 -> pending) is testable without launching a process.
fn record_reboot_exit(code: Option<i32>, app: &crate::apps::InstalledApp) -> (bool, bool) {
    let initiated = uninstaller_reboot_initiated(code);
    let mut persisted = true;
    if initiated {
        persisted = super::reboot::mark_pending(&crate::apps::app_key(app));
        if !persisted {
            // The in-process gate is active, but a restart would lose it. The
            // caller receives `reboot_gate_persisted=false` so the UI can warn.
            eprintln!(
                "reboot gate could not be persisted; cleanup remains blocked in this process"
            );
        }
    }
    (initiated, persisted)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RegistrationState {
    Removed,
    Present,
    Unverified,
}

fn registration_state(reads: impl IntoIterator<Item = Option<bool>>) -> RegistrationState {
    let mut state = RegistrationState::Removed;
    for read in reads {
        match read {
            Some(true) => return RegistrationState::Present,
            Some(false) => {}
            None => state = RegistrationState::Unverified,
        }
    }
    state
}

#[cfg(windows)]
pub(super) fn check_registration(
    scanned: &crate::apps::ScannedApp,
    argv: &[String],
) -> RegistrationState {
    let app = &scanned.app;
    let keys = std::iter::once(&app.registry_key).chain(&scanned.registration_aliases);
    if app.source == "Store" {
        return registration_state(keys.map(|key| {
            key.strip_prefix("Store\\")
                .and_then(crate::storeapps::package_family_present)
        }));
    }

    let other_view = app
        .registry_key
        .strip_prefix("HKLM64\\")
        .map(|subkey| format!("HKLM32\\{subkey}"))
        .or_else(|| {
            app.registry_key
                .strip_prefix("HKLM32\\")
                .map(|subkey| format!("HKLM64\\{subkey}"))
        });
    let keys = keys.chain(other_view.iter());
    // Only the pinned, normalized MSI command emitted by build_uninstall_command
    // carries a product code to verify in Windows Installer's own database.
    let msi_product = argv
        .first()
        .filter(|exe| {
            system_uninstall_tool("msiexec.exe").is_some_and(|path| exe.eq_ignore_ascii_case(&path))
        })
        .and_then(|_| match argv {
            [_, action, code, ..] if action.eq_ignore_ascii_case("/x") => {
                crate::msi_target::code(code)
            }
            _ => None,
        });
    registration_state(
        keys.map(|key| crate::regops::key_present(key))
            .chain(msi_product.iter().map(|code| msi_product_present(code))),
    )
}

#[cfg(windows)]
fn msi_product_present(code: &str) -> Option<bool> {
    use windows::core::PCWSTR;
    use windows::Win32::System::ApplicationInstallationAndServicing::{
        MsiQueryProductStateW, INSTALLSTATE_ABSENT, INSTALLSTATE_ADVERTISED, INSTALLSTATE_DEFAULT,
        INSTALLSTATE_UNKNOWN,
    };
    let code = crate::fsutil::to_wide(code);
    match unsafe { MsiQueryProductStateW(PCWSTR(code.as_ptr())) } {
        INSTALLSTATE_ABSENT | INSTALLSTATE_ADVERTISED | INSTALLSTATE_DEFAULT => Some(true),
        INSTALLSTATE_UNKNOWN => Some(false),
        _ => None,
    }
}

#[cfg(not(windows))]
pub(super) fn check_registration(
    _scanned: &crate::apps::ScannedApp,
    _argv: &[String],
) -> RegistrationState {
    RegistrationState::Unverified
}

fn is_system_msi(exe: &str) -> bool {
    system_uninstall_tool("msiexec.exe").is_some_and(|path| exe.eq_ignore_ascii_case(&path))
}

pub(super) fn restart_required(message: &str) -> bool {
    message == "uninstall requires reboot before verification"
        || message.starts_with("uninstaller finished (reboot required): ")
}

fn uninstall_result_after_exit(
    code: Option<i32>,
    executable: &str,
    app: &crate::apps::InstalledApp,
    verify: impl FnOnce() -> RegistrationState,
) -> OfficialUninstallResult {
    let msi = is_system_msi(executable);
    let (reboot_initiated, reboot_gate_persisted) = record_reboot_exit(code.filter(|_| msi), app);
    let (ok, message) = if !uninstaller_exit_ok(code) || (!msi && code != Some(0)) {
        let class = if msi {
            classify_uninstaller_exit(code)
        } else {
            "vendor_failure"
        };
        (false, format!("uninstaller exited with {code:?} [{class}]"))
    } else {
        // Invalidate pre-uninstall caches even if the product is still listed.
        crate::scanner::reg_scans::invalidate_service_snapshot();
        crate::regscan::invalidate_subkey_cache();
        crate::scanner::reg_scans::invalidate_muicache_cache();
        crate::scanner::fs_scans::clear_scan_caches();
        if reboot_initiated {
            (true, super::reboot::INITIATED_MESSAGE.into())
        } else {
            let state = verify();
            match (state, code) {
                (RegistrationState::Removed, Some(3010)) => (
                    true,
                    "uninstaller finished (reboot required): msiexec.exe".into(),
                ),
                (RegistrationState::Removed, _) => (true, "uninstaller finished: verified".into()),
                (_, Some(3010)) => (
                    false,
                    "uninstall requires reboot before verification".into(),
                ),
                (RegistrationState::Present, _) => {
                    (false, "uninstall registration still present".into())
                }
                (RegistrationState::Unverified, _) => {
                    (false, "uninstall registration could not be verified".into())
                }
            }
        }
    };
    OfficialUninstallResult {
        ok,
        message,
        had_command: true,
        reboot_initiated,
        reboot_gate_persisted,
        review_record_failed: false,
        uninstall_review: None,
    }
}

fn pending_result() -> OfficialUninstallResult {
    OfficialUninstallResult {
        ok: false,
        message: super::reboot::PENDING_MESSAGE.into(),
        had_command: true,
        reboot_initiated: false,
        reboot_gate_persisted: true,
        review_record_failed: false,
        uninstall_review: None,
    }
}

/// Public official-uninstall entry. It shares the destructive-operation lock
/// with full cleanup, broken records and firewall deletion.
pub(crate) fn run_reviewed_uninstall(
    app: &crate::apps::InstalledApp,
    review: Option<&str>,
) -> Result<OfficialUninstallResult, String> {
    let _guard = super::CLEANUP_LOCK.lock().map_err(|_| "cleanup:busy")?;
    if super::dispatch::waiting() {
        return Err("batch:running".into());
    }
    let review = review.ok_or(crate::protection::vendor::STALE)?;
    let generation = crate::protection::vendor::validate(app, Some(review), true)?;
    Ok(run_bound_uninstall(
        app,
        crate::sysops::is_elevated_for_gate(),
        None,
        Some(generation),
    ))
}

#[cfg(test)]
pub fn run_official_uninstall(app: &crate::apps::InstalledApp) -> OfficialUninstallResult {
    if super::reboot::any_pending() {
        return pending_result();
    }
    let _guard = super::CLEANUP_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if super::reboot::any_pending() {
        return pending_result();
    }
    run_official_uninstall_locked(app, crate::sysops::is_elevated_for_gate())
}

/// Apply the reboot gate before any destructive official-uninstall work. The
/// closure is intentionally lazy so a pending reboot cannot reach process spawn.
fn with_no_reboot_pending<T>(work: impl FnOnce() -> T, pending: T) -> T {
    if super::reboot::any_pending() {
        pending
    } else {
        work()
    }
}

/// Internal path for full cleanup, which already owns CLEANUP_LOCK.
#[cfg(test)]
pub(crate) fn run_official_uninstall_locked(
    app: &crate::apps::InstalledApp,
    elevated: bool,
) -> OfficialUninstallResult {
    run_bound_uninstall(app, elevated, None, None)
}

pub(super) fn run_bound_uninstall(
    app: &crate::apps::InstalledApp,
    elevated: bool,
    stamp: Option<&str>,
    generation: Option<u64>,
) -> OfficialUninstallResult {
    with_no_reboot_pending(
        || run_official_uninstall_unchecked(app, elevated, stamp, generation),
        pending_result(),
    )
}

fn finish_vendor(
    code: Option<i32>,
    exe: &str,
    scanned: &crate::apps::ScannedApp,
    argv: &[String],
) -> OfficialUninstallResult {
    let mut result = uninstall_result_after_exit(code, exe, &scanned.app, || {
        check_registration(scanned, argv)
    });
    if result.reboot_initiated || restart_required(&result.message) {
        #[cfg(not(test))]
        if super::pending_review::remember(scanned).is_err() {
            result.review_record_failed = true;
        }
    } else if result.ok {
        result.uninstall_review = super::uninstall_review::issue(scanned.clone(), argv.to_vec());
    }
    result
}

fn observe_remaining(
    mut child: std::process::Child,
    exe: String,
    scanned: crate::apps::ScannedApp,
    argv: Vec<String>,
    message: &str,
) -> OfficialUninstallResult {
    start_observation(message, move |request| {
        // The original child handle identifies the process even if the PID gets reused.
        // If a worker cannot be started, leave the gate closed for this session.
        std::thread::Builder::new()
            .name("uninstall-observer".into())
            .spawn(move || {
                complete_observation(
                    request,
                    &scanned.app,
                    || child.wait(),
                    |status| finish_vendor(status.code(), &exe, &scanned, &argv),
                )
            })
            .map(|_| ())
    })
}

fn complete_observation(
    request: Option<u32>,
    app: &crate::apps::InstalledApp,
    wait: impl FnOnce() -> std::io::Result<std::process::ExitStatus>,
    finish: impl FnOnce(std::process::ExitStatus) -> OfficialUninstallResult,
) {
    // This dedicated thread owns the original handle. A wait error is
    // inconclusive, never an exit code or permission to clean up.
    match wait() {
        Ok(status) => super::dispatch::observed(request, app, finish(status)),
        Err(_) => {
            super::dispatch::unconfirmed();
            super::dispatch::record_observation(request, app, unconfirmed(OBSERVER_UNAVAILABLE))
        }
    }
}

pub(super) const OBSERVER_UNAVAILABLE: &str = "vendor:unavailable";
pub(super) fn observing(message: &str) -> bool {
    matches!(message, "vendor:timeout" | "vendor:wait")
}

fn start_observation(
    message: &str,
    start: impl FnOnce(Option<u32>) -> std::io::Result<()>,
) -> OfficialUninstallResult {
    let request = super::dispatch::begin_wait();
    // A failed start ends inspection only. Nothing proved that the process
    // exited, so the session gate stays closed.
    let message = if start(request).is_err() {
        super::dispatch::unconfirmed();
        OBSERVER_UNAVAILABLE
    } else {
        message
    };
    unconfirmed(message)
}

fn unconfirmed(message: &str) -> OfficialUninstallResult {
    OfficialUninstallResult {
        ok: false,
        message: message.into(),
        had_command: true,
        reboot_initiated: false,
        reboot_gate_persisted: true,
        review_record_failed: false,
        uninstall_review: None,
    }
}

fn verify_handoff(
    requested: &crate::apps::InstalledApp,
    live: &crate::apps::InstalledApp,
    stamp: Option<&str>,
    generation: Option<u64>,
) -> Result<std::sync::MutexGuard<'static, ()>, String> {
    super::dispatch::check_handoff(live, stamp, true)?;
    crate::msi_target::verify(live, None).map_err(|_| crate::protection::vendor::IDENTITY)?;
    if let Some(expected) = generation {
        if !crate::protection::same_registration(requested, live)
            || crate::apps::registration_stamp(live) != Some(expected)
        {
            return Err(crate::protection::vendor::IDENTITY.into());
        }
    }
    crate::ignore::hold_visible_app(live)
}

fn run_official_uninstall_unchecked(
    app: &crate::apps::InstalledApp,
    elevated: bool,
    stamp: Option<&str>,
    generation: Option<u64>,
) -> OfficialUninstallResult {
    if app.uninstall_string.trim().is_empty() && app.quiet_uninstall_string.trim().is_empty() {
        return OfficialUninstallResult {
            ok: false,
            message: "no uninstall string".into(),
            had_command: false,
            reboot_initiated: false,
            reboot_gate_persisted: true,
            review_record_failed: false,
            uninstall_review: None,
        };
    }
    // Never execute a command the client invented. Resolve the identity
    // to the server-scanned record and execute *its* command pair, so even a
    // caller that keeps a trusted identity but rewrites the command cannot
    // reach spawn. The recorded source — not the client field — drives the
    // elevated-HKCU refusal below.
    let Some(scanned) = crate::apps::trusted_app_with_registrations(app) else {
        // A command exists but we refuse to run it. Reporting `had_command:
        // false` here told the caller there was nothing to run, so cleanup
        // proceeded to delete leftovers of an app that is still installed —
        // leaving it un-uninstallable from Programs & Features.
        return OfficialUninstallResult {
            ok: false,
            message: "uninstall command not from latest app scan".into(),
            had_command: true,
            reboot_initiated: false,
            reboot_gate_persisted: true,
            review_record_failed: false,
            uninstall_review: None,
        };
    };
    // Per-user uninstall strings are user-writable. Running one from an
    // elevated Remova would execute an arbitrary user-controlled image as
    // administrator; require a non-elevated launch for HKCU entries. The
    // decision uses the recorded scan source, never the client-supplied field.
    if elevated && scanned.app.source.to_ascii_uppercase().starts_with("HKCU") {
        return OfficialUninstallResult {
            ok: false,
            message: "elevated HKCU uninstall refused".into(),
            had_command: true,
            reboot_initiated: false,
            reboot_gate_persisted: true,
            review_record_failed: false,
            uninstall_review: None,
        };
    }
    // An elevated token must not be handed to a third-party image a standard
    // account can still rewrite. The registry record proves where the vendor
    // said the uninstaller lives; it says nothing about who can write that
    // file or its directory. Windows' own uninstall paths run from System32
    // and keep working, and a non-elevated launch is unaffected.
    //
    let cmd = build_uninstall_command(
        &scanned.app.uninstall_string,
        &scanned.app.quiet_uninstall_string,
        true,
    )
    .or_else(|| crate::msi_target::companion(&scanned.app, None).ok());
    #[cfg(windows)]
    if elevated {
        if let Some(argv) = cmd
            .as_ref()
            .and_then(|argv| argv.first())
            .map(|exe| resolve_uninstall_exe(exe))
            .filter(|exe| uninstall_exe_is_absolute(exe) && !is_system_uninstall_image(exe))
        {
            let trust = elevated_image_trust(&argv);
            if trust != ElevatedImageTrust::Trusted {
                return OfficialUninstallResult {
                    ok: false,
                    message: trust.message().to_string(),
                    had_command: true,
                    reboot_initiated: false,
                    reboot_gate_persisted: true,
                    review_record_failed: false,
                    uninstall_review: None,
                };
            }
        }
    }
    if let Err(message) = crate::ignore::load_checked()
        .and_then(|list| crate::ignore::require_visible_app(&list, &scanned.app))
    {
        return OfficialUninstallResult {
            ok: false,
            message,
            had_command: true,
            reboot_initiated: false,
            reboot_gate_persisted: true,
            review_record_failed: false,
            uninstall_review: None,
        };
    }
    match cmd {
        Some(argv) if !argv.is_empty() => {
            let mut parts = argv.iter();
            let exe = resolve_uninstall_exe(&parts.next().unwrap().clone());
            if !uninstall_exe_is_absolute(&exe) {
                // A relative image would be resolved against the process CWD /
                // PATH, which a local user can influence. MSI/Store paths are
                // already resolved to absolute system tools above.
                return OfficialUninstallResult {
                    ok: false,
                    message: "uninstall command uses a relative executable; refused".into(),
                    had_command: true,
                    reboot_initiated: false,
                    reboot_gate_persisted: true,
                    review_record_failed: false,
                    uninstall_review: None,
                };
            }
            let rest: Vec<String> = parts.cloned().collect();
            let Some(started) = super::cleanup_request::launch_vendor(|| {
                let _visibility = verify_handoff(app, &scanned.app, stamp, generation)?;
                super::uninstall_review::retire(&scanned.app);
                Ok::<_, String>(std::process::Command::new(&exe).args(&rest).spawn())
            }) else {
                return OfficialUninstallResult {
                    ok: false,
                    message: "cleanup cancelled".into(),
                    had_command: true,
                    reboot_initiated: false,
                    reboot_gate_persisted: true,
                    review_record_failed: false,
                    uninstall_review: None,
                };
            };
            let started = match started {
                Ok(result) => result,
                Err(message) => {
                    return OfficialUninstallResult {
                        ok: false,
                        message,
                        had_command: true,
                        reboot_initiated: false,
                        reboot_gate_persisted: true,
                        review_record_failed: false,
                        uninstall_review: None,
                    }
                }
            };
            match started {
                Ok(mut child) => {
                    let timeout =
                        std::time::Duration::from_secs(crate::constants::UNINSTALL_TIMEOUT_SECS);
                    let start = std::time::Instant::now();
                    let mut cancel_noted = false;
                    loop {
                        match child.try_wait() {
                            Ok(Some(status)) => {
                                return finish_vendor(status.code(), &exe, &scanned, &argv);
                            }
                            Ok(None) => {
                                // Cancellation never kills a running vendor
                                // uninstaller: half-removed products are worse
                                // than a bounded wait. Record it so the caller's
                                // post-wait checkpoint aborts residual deletion.
                                if !cancel_noted && super::cleanup_cancelled() {
                                    cancel_noted = true;
                                    eprintln!(
                                        "cleanup cancel requested; waiting for the vendor uninstaller to exit without killing it"
                                    );
                                }
                                if start.elapsed() >= timeout {
                                    return observe_remaining(
                                        child,
                                        exe,
                                        scanned,
                                        argv,
                                        "vendor:timeout",
                                    );
                                }
                                std::thread::sleep(std::time::Duration::from_millis(200));
                            }
                            Err(_) => {
                                return observe_remaining(child, exe, scanned, argv, "vendor:wait")
                            }
                        }
                    }
                }
                Err(e) => OfficialUninstallResult {
                    ok: false,
                    message: format!("uninstall launch failed: {e}"),
                    had_command: true,
                    reboot_initiated: false,
                    reboot_gate_persisted: true,
                    review_record_failed: false,
                    uninstall_review: None,
                },
            }
        }
        _ => {
            // A command string exists but cannot be turned into argv (dirty
            // vendor data: an unterminated quote, or a `remova-store:`
            // PackageFullName with illegal characters / over 200 chars).
            // Reporting `had_command: false` here was a lie — it told the caller
            // there was nothing to run, so `pipeline`'s `had_command && !ok`
            // abort gate never fired and cleanup deleted the leftovers of an app
            // that is still registered in Programs & Features, leaving it
            // un-uninstallable from there.
            OfficialUninstallResult {
                ok: false,
                message: "unusable uninstall command".into(),
                had_command: true,
                reboot_initiated: false,
                reboot_gate_persisted: true,
                review_record_failed: false,
                uninstall_review: None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The elevated-launch gate has to allow a protected image, refuse one a
    /// standard account can rewrite, and fail closed when the permissions
    /// cannot be read at all. It must also refuse a location that is not a
    /// local volume, before any file is touched.
    #[test]
    fn elevated_image_trust_allows_protected_and_refuses_writable_paths() {
        use std::cell::RefCell;
        let image = r"C:\Program Files\Vendor\unins000.exe";
        let always = |_: &std::path::Path, _: u32| Ok(false);
        assert_eq!(
            elevated_image_trust_with(image, |_| true, always),
            ElevatedImageTrust::Trusted
        );
        assert_eq!(
            elevated_image_trust_with(image, |_| false, always),
            ElevatedImageTrust::UntrustedLocation
        );

        // A writable parent directory is enough to swap the image.
        let parent = std::path::Path::new(image).parent().unwrap();
        assert_eq!(
            elevated_image_trust_with(image, |_| true, |path, _| Ok(path == parent)),
            ElevatedImageTrust::WritableByStandardAccount
        );
        // The image itself is checked before any ancestor.
        assert_eq!(
            elevated_image_trust_with(
                image,
                |_| true,
                |path, _| { Ok(path == std::path::Path::new(image)) }
            ),
            ElevatedImageTrust::WritableByStandardAccount
        );
        // An unreadable descriptor must not become an allow.
        assert_eq!(
            elevated_image_trust_with(image, |_| true, |_, _| Err("denied".into())),
            ElevatedImageTrust::Unverifiable
        );

        // The whole chain up to the drive root is inspected, and every target
        // is asked with the write mask. The empty trailing ancestor is not an
        // object and must never reach the permission query.
        let seen = RefCell::new(Vec::new());
        let trust = elevated_image_trust_with(
            image,
            |_| true,
            |path, mask| {
                seen.borrow_mut()
                    .push((path.to_string_lossy().into_owned(), mask));
                Ok(false)
            },
        );
        assert_eq!(trust, ElevatedImageTrust::Trusted);
        let seen = seen.into_inner();
        assert_eq!(seen.first().unwrap().0, image);
        assert!(seen.iter().all(|(path, mask)| *mask
            == if path == r"C:\" {
                ROOT_REPLACEMENT_MASK
            } else {
                STANDARD_ACCOUNT_WRITE_MASK
            }));
        assert!(seen
            .iter()
            .any(|(path, _)| path.eq_ignore_ascii_case(r"C:\Program Files")));
        assert!(seen
            .iter()
            .any(|(path, _)| path.eq_ignore_ascii_case(r"C:\")));
        assert!(
            seen.iter().all(|(path, _)| !path.is_empty()),
            "an empty path would make the real permission query fail closed on every image: {seen:?}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn ownership_controls_implicit_dacl_access() {
        for owner in [
            "S-1-5-18",
            "S-1-5-32-544",
            "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464",
        ] {
            assert!(!owner_can_rewrite_acl(Some(owner), false).unwrap());
        }
        assert!(owner_can_rewrite_acl(None, true).is_err());
        assert!(owner_can_rewrite_acl(Some("S-1-5-21-1-2-3-1001"), false).unwrap());
        assert!(!owner_can_rewrite_acl(Some("S-1-5-21-1-2-3-1001"), true).unwrap());
    }

    #[cfg(windows)]
    #[test]
    fn elevated_uninstall_checks_real_file_and_parent_acls_before_launch() {
        use std::cell::Cell;
        use std::path::Path;

        // Only the inert files in this fixture are modified. Make a fresh
        // protected descriptor for each case, without inheriting TEMP rights.
        let temp = crate::test_support::TempDir::new("uninstall-acl");
        let parent = temp.subdir("Vendor");
        let image = parent.join("uninstall.exe");
        std::fs::write(&image, b"inert").unwrap();
        let sid = crate::sysops::current_user_sid().unwrap();
        use std::os::windows::fs::OpenOptionsExt;
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, WRITE_DAC};
        // Reserve the fixture's cleanup handles before restricting its owner.
        let control = |path: &Path| {
            std::fs::OpenOptions::new()
                .access_mode(WRITE_DAC.0)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
                .open(path)
                .unwrap()
        };
        let parent_handle = control(&parent);
        let image_handle = control(&image);
        let configure = |path: &Path, extra: u32, rights: &str| {
            use windows::core::PCWSTR;
            use windows::Win32::Foundation::{LocalFree, HLOCAL};
            use windows::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
            use windows::Win32::Security::{
                SetKernelObjectSecurity, DACL_SECURITY_INFORMATION,
                PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
            };

            // Replace the whole DACL, including any explicit grants on the
            // runner. Keep the test principal separate from the token owner.
            let sddl = format!(
                "D:P(A;;FA;;;SY)(A;;FA;;;BA){rights}(A;;FRFX;;;{sid})(A;;0x{:x};;;S-1-5-21-1-2-3-1001)",
                0x0012_0089 | extra
            );
            let wide: Vec<u16> = sddl.encode_utf16().chain(Some(0)).collect();
            let target = if path == parent {
                &parent_handle
            } else {
                &image_handle
            };
            let mut sd = PSECURITY_DESCRIPTOR::default();
            unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    PCWSTR(wide.as_ptr()),
                    1,
                    &mut sd,
                    None,
                )
                .unwrap();
                let result = SetKernelObjectSecurity(
                    HANDLE(target.as_raw_handle()),
                    DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                    sd,
                )
                .ok();
                let _ = LocalFree(HLOCAL(sd.0.cast()));
                result.unwrap();
            }
        };
        let starts = Cell::new(0);
        let check = || {
            let trust = elevated_image_trust_with(
                image.to_str().unwrap(),
                crate::fsutil::is_local_drive_path,
                |target, mask| {
                    // The test owns only this subtree. Model its ancestors as
                    // protected, without changing permissions outside it.
                    if target.starts_with(&parent) {
                        object_grants_standard_write(target, mask)
                    } else {
                        Ok(false)
                    }
                },
            );
            if trust == ElevatedImageTrust::Trusted {
                starts.set(starts.get() + 1);
            }
            trust
        };
        configure(&image, 0, "");
        let implicit = object_grants_standard_write(&image, STANDARD_ACCOUNT_WRITE_MASK).unwrap();
        let set_acl = |path: &Path, extra| configure(path, extra, "(A;;RC;;;OW)");
        set_acl(&image, 0);
        set_acl(&parent, 0);
        let protected = check();
        set_acl(&parent, 0x40); // FILE_DELETE_CHILD
        let deletable = check();
        set_acl(&parent, 0x04); // FILE_ADD_SUBDIRECTORY
        let root_writable = object_grants_standard_write(&parent, ROOT_REPLACEMENT_MASK).unwrap();
        set_acl(&parent, 0);
        set_acl(&image, 0x02); // FILE_WRITE_DATA
        let writable = check();
        // Restore caller access before cleanup, including on a standard token.
        configure(&parent, 0, "");
        configure(&image, 0, "");
        drop(image_handle);
        drop(parent_handle);
        crate::backup::apply_private_acl(&parent).unwrap();
        crate::backup::apply_private_acl(&image).unwrap();
        std::fs::remove_file(&image).unwrap();
        let missing = check();
        if !crate::sysops::is_elevated_for_gate() {
            assert!(implicit);
        }
        assert!(!root_writable);
        assert_eq!(protected, ElevatedImageTrust::Trusted);
        assert_eq!(deletable, ElevatedImageTrust::WritableByStandardAccount);
        assert_eq!(writable, ElevatedImageTrust::WritableByStandardAccount);
        assert_eq!(missing, ElevatedImageTrust::Unverifiable);
        assert_eq!(starts.get(), 1);
    }

    /// The generic rights matter: an ACE may store GENERIC_WRITE or
    /// GENERIC_ALL unmapped, and both grant the write bits that let a standard
    /// account swap the image.
    #[test]
    fn generic_write_and_all_count_as_standard_account_write() {
        const GENERIC_WRITE: u32 = 0x4000_0000;
        const GENERIC_ALL: u32 = 0x1000_0000;
        for right in [GENERIC_WRITE, GENERIC_ALL] {
            assert_ne!(
                right & STANDARD_ACCOUNT_WRITE_MASK,
                0,
                "{right:#x} must be covered by the write mask"
            );
        }
    }

    /// Windows' own uninstall tools stay launchable: MSI and Store commands
    /// resolve to System32 and must not be treated as third-party images.
    #[cfg(windows)]
    #[test]
    fn system32_images_are_not_third_party_uninstallers() {
        assert!(is_system_uninstall_image(&crate::regops::sys_tool(
            "msiexec.exe"
        )));
        assert!(is_system_uninstall_image(&crate::regops::sys_tool(
            r"WindowsPowerShell\v1.0\powershell.exe"
        )));
        assert!(!is_system_uninstall_image(
            r"C:\Program Files\Vendor\unins000.exe"
        ));
        // A sibling directory that merely shares the System32 prefix text.
        let system32 = crate::regops::system32_dir();
        assert!(!is_system_uninstall_image(&format!(
            r"{system32}x\evil.exe"
        )));
        assert!(!is_system_uninstall_image("msiexec.exe"));
    }

    #[test]
    fn exit_codes_classify_per_the_msi_table() {
        assert_eq!(classify_uninstaller_exit(Some(0)), "ok");
        assert_eq!(classify_uninstaller_exit(Some(3010)), "reboot_required");
        assert_eq!(classify_uninstaller_exit(Some(1641)), "reboot_initiated");
        // The 1600 range: "nothing left" is distinct from a real failure.
        assert_eq!(classify_uninstaller_exit(Some(1605)), "product_absent");
        assert_eq!(classify_uninstaller_exit(Some(1610)), "config_corrupt");
        assert_eq!(
            classify_uninstaller_exit(Some(1612)),
            "install_source_missing"
        );
        assert_eq!(
            classify_uninstaller_exit(Some(1618)),
            "another_install_running"
        );
        assert_eq!(
            classify_uninstaller_exit(Some(1603)),
            "fatal_or_source_missing"
        );
        assert_eq!(
            classify_uninstaller_exit(Some(1614)),
            "product_not_installed"
        );
        assert_eq!(classify_uninstaller_exit(Some(1)), "unknown_failure");
        assert_eq!(classify_uninstaller_exit(None), "no_exit_code");
    }

    #[test]
    fn reboot_required_exit_codes_count_as_success() {
        for code in [0, 3010, 1641] {
            assert!(
                uninstaller_exit_ok(Some(code)),
                "{code} must not abort cleanup"
            );
        }
        for code in [1603, 5, 1] {
            assert!(!uninstaller_exit_ok(Some(code)));
        }
        assert!(!uninstaller_exit_ok(None));
    }

    #[test]
    fn exit_success_requires_verified_absence_before_cleanup() {
        let app = crate::apps::InstalledApp {
            name: "RegistrationCheckFixture".into(),
            version: String::new(),
            publisher: String::new(),
            install_location: String::new(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            source: "HKLM64".into(),
            registry_key: "HKLM64\\SOFTWARE\\RegistrationCheckFixture".into(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        for (code, reads, ok, message) in [
            (
                0,
                vec![Some(false), Some(true)],
                false,
                "uninstall registration still present",
            ),
            (
                0,
                vec![Some(false), None],
                false,
                "uninstall registration could not be verified",
            ),
            (
                0,
                vec![Some(false), Some(false)],
                true,
                "uninstaller finished: verified",
            ),
            (
                3010,
                vec![Some(true)],
                false,
                "uninstall requires reboot before verification",
            ),
            (
                3010,
                vec![Some(false)],
                true,
                "uninstaller finished (reboot required): msiexec.exe",
            ),
        ] {
            let result = uninstall_result_after_exit(
                Some(code),
                &system_uninstall_tool("msiexec.exe").unwrap(),
                &app,
                || registration_state(reads),
            );
            assert_eq!((result.ok, result.message.as_str()), (ok, message));
            assert!(!result.reboot_initiated);
            assert!(!crate::executor::reboot::any_pending());
        }
        let exe = system_uninstall_tool("msiexec.exe").unwrap();
        for state in [
            RegistrationState::Present,
            RegistrationState::Removed,
            RegistrationState::Unverified,
        ] {
            for code in [0, 1602, 1603, 1605, 1610, 1612, 3010, 1641] {
                let result = uninstall_result_after_exit(Some(code), &exe, &app, || state);
                assert_eq!(
                    result.ok,
                    code == 1641
                        || (matches!(code, 0 | 3010) && state == RegistrationState::Removed)
                );
                assert_eq!(result.message.ends_with("[user_cancelled]"), code == 1602);
                assert_eq!(result.reboot_initiated, code == 1641);
                assert_eq!(restart_required(&result.message), code == 3010);
                assert!(result.uninstall_review.is_none());
                crate::executor::reboot::reset_for_test();
            }
        }
        for code in [1602, 1603, 1605, 1610, 1612, 3010, 1641] {
            for exe in ["fixture.exe", r"C:\Tools\msiexec.exe"] {
                let result = uninstall_result_after_exit(Some(code), exe, &app, || {
                    panic!("unverified executable")
                });
                assert!(
                    !result.ok
                        && !result.reboot_initiated
                        && result.message.ends_with("[vendor_failure]")
                );
                assert!(!crate::executor::reboot::any_pending());
            }
        }
        let result = uninstall_result_after_exit(
            Some(1641),
            &system_uninstall_tool("msiexec.exe").unwrap(),
            &app,
            || panic!("restart already initiated"),
        );
        assert!(result.ok && result.reboot_initiated);
        assert!(crate::executor::reboot::any_pending());
        crate::executor::reboot::reset_for_test();
    }

    fn observer_app() -> crate::apps::InstalledApp {
        crate::apps::InstalledApp {
            name: "Observer fixture".into(),
            version: "1".into(),
            source: "HKCU".into(),
            registry_key: r"HKCU\Observer".into(),
            install_location: String::new(),
            publisher: String::new(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            display_icon: String::new(),
            install_date: String::new(),
            estimated_size_kb: 0,
        }
    }

    #[test]
    fn wait_failure_after_observer_start_has_a_terminal_receipt() {
        crate::test_support::isolated(|| {
            use crate::executor::dispatch;
            let app = observer_app();
            for reason in ["vendor:timeout", "vendor:wait"] {
                let id = if reason == "vendor:timeout" { 770 } else { 771 };
                let calls = std::cell::Cell::new(0);
                let result = dispatch::single(id, &app, || {
                    Ok(start_observation(reason, |request| {
                        complete_observation(
                            request,
                            &app,
                            || {
                                calls.set(calls.get() + 1);
                                assert_eq!(calls.get(), 1, "a failed handle cannot verify exit");
                                Err(std::io::Error::other("wait failed"))
                            },
                            |_| panic!("exit was not observed"),
                        );
                        Ok(())
                    }))
                })
                .unwrap();
                assert_eq!(calls.get(), 1);
                assert_eq!(result.message, reason);
                let reply = serde_json::to_value(
                    dispatch::inspect_cleanup_request(id, app.clone()).unwrap(),
                )
                .unwrap();
                assert_eq!(reply["late"]["message"], "vendor:unavailable");
                assert_eq!(
                    dispatch::measurement_ready().unwrap_err(),
                    "vendor:unavailable"
                );
                assert_eq!(reply["late"]["ok"], false);
                assert!(dispatch::waiting());
            }
        });
    }

    #[test]
    fn unavailable_observer_keeps_the_gate_and_stores_the_original_request() {
        crate::test_support::isolated(|| {
            use crate::executor::dispatch;
            let app = observer_app();
            for (i, reason) in ["vendor:timeout", "vendor:wait"].into_iter().enumerate() {
                let id = i as u32 + 90;
                let mut starts = 0;
                let outcome = dispatch::single(id, &app, || {
                    Ok(start_observation(reason, |request| {
                        starts += 1;
                        assert_eq!(request, Some(id));
                        assert!(dispatch::waiting());
                        Err(std::io::Error::other("no thread available"))
                    }))
                })
                .unwrap();
                assert_eq!(starts, 1);
                assert!(dispatch::waiting() && !outcome.ok && outcome.had_command);
                assert!(outcome.uninstall_review.is_none());
                assert_eq!(outcome.message, "vendor:unavailable");
                assert_eq!(
                    dispatch::measurement_ready().unwrap_err(),
                    "vendor:unavailable"
                );
                let mut other = app.clone();
                other.version.push('2');
                assert!(dispatch::inspect_cleanup_request(id, other).is_err());
                for _ in 0..2 {
                    let reply = serde_json::to_value(
                        dispatch::inspect_cleanup_request(id, app.clone()).unwrap(),
                    )
                    .unwrap();
                    assert_eq!(reply["late"]["message"], outcome.message);
                    assert_eq!(reply["late"]["ok"], false);
                    assert!(dispatch::waiting());
                }
            }
        });
    }

    #[test]
    #[ignore = "uses the process-wide waiting gate and a private delayed child"]
    fn late_vendor_exit_is_bound_to_the_request_and_never_killed() {
        use crate::executor::dispatch;
        use std::os::windows::process::CommandExt;
        let tmp = crate::test_support::TempDir::new("vendor-late");
        let image = system_uninstall_tool(r"WindowsPowerShell\v1.0\powershell.exe").unwrap();
        let app = crate::apps::InstalledApp {
            name: "Late".into(),
            version: "1".into(),
            source: "HKLM64".into(),
            registry_key: r"HKLM64\Late".into(),
            install_location: tmp.to_string_lossy().into_owned(),
            publisher: String::new(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            display_icon: String::new(),
            install_date: String::new(),
            estimated_size_kb: 0,
        };
        let child = std::process::Command::new(&image)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Start-Sleep -Milliseconds 450; exit 1603",
            ])
            .creation_flags(0x08000000)
            .spawn()
            .unwrap();
        dispatch::start(901, &app).unwrap();
        let outcome = observe_remaining(
            child,
            image.clone(),
            crate::apps::ScannedApp {
                app: app.clone(),
                registration_aliases: vec![],
            },
            vec![image],
            "vendor:timeout",
        );
        assert!(!outcome.ok && dispatch::waiting());
        assert!(dispatch::measurement_ready().is_err());
        let mut other = app.clone();
        other.version = "2".into();
        assert!(dispatch::inspect_cleanup_request(901, other).is_err());
        let start = std::time::Instant::now();
        while dispatch::waiting() && start.elapsed().as_secs() < 12 {
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        assert!(!dispatch::waiting());
        assert!(dispatch::measurement_ready().is_ok());
        let observed =
            serde_json::to_value(dispatch::inspect_cleanup_request(901, app).unwrap()).unwrap();
        assert_eq!(
            observed["late"]["message"],
            "uninstaller exited with Some(1603) [vendor_failure]"
        );
    }

    #[test]
    fn elevated_hkcu_uninstall_is_refused_before_spawn() {
        let _g = crate::apps::trust_test_support::guard();
        let app = crate::apps::InstalledApp {
            name: "PerUserUninstall".into(),
            publisher: "Vendor".into(),
            version: "1".into(),
            install_location: r"C:\Users\demo\AppData\Local\PerUserUninstall".into(),
            uninstall_string: r"C:\Users\demo\AppData\Local\PerUserUninstall\unins000.exe".into(),
            quiet_uninstall_string: String::new(),
            source: "HKCU".into(),
            registry_key: r"HKCU\SOFTWARE\PerUserUninstall".into(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        crate::apps::remember_uninstall_commands(std::slice::from_ref(&app));
        let result = super::run_official_uninstall_unchecked(&app, true, None, None);
        assert!(!result.ok);
        assert!(result.message.contains("elevated HKCU"));
        assert!(result.had_command);
    }

    #[test]
    fn relative_uninstall_images_are_refused() {
        assert!(uninstall_exe_is_absolute(
            r"C:\Program Files\App\unins000.exe"
        ));
        assert!(!uninstall_exe_is_absolute(r"\\server\share\unins000.exe"));
        assert!(!uninstall_exe_is_absolute(
            r"\\?\C:\Program Files\App\unins000.exe"
        ));
        assert!(!uninstall_exe_is_absolute("unins000.exe"));
        assert!(!uninstall_exe_is_absolute(r"bin\unins000.exe"));
    }

    #[test]
    fn bare_system_tools_are_pinned_to_system32() {
        let resolved = resolve_uninstall_exe("rundll32.exe");
        assert!(
            uninstall_exe_is_absolute(&resolved),
            "a bare system tool must become an absolute System32 path: {resolved}"
        );
        assert!(resolved
            .to_ascii_lowercase()
            .contains(r"\system32\rundll32.exe"));
        // Unknown bare names are pinned too; they must not fall back to CWD/PATH.
        let unknown = resolve_uninstall_exe("vendor-uninstaller.exe");
        assert!(uninstall_exe_is_absolute(&unknown));
        assert!(unknown.to_ascii_lowercase().contains(r"\system32\"));
        // A relative path with separators/`..` must not escape System32.
        assert!(resolve_uninstall_exe(r"..\Users\Public\evil.exe").is_empty());
        assert!(resolve_uninstall_exe(r"bin\evil.exe").is_empty());
    }

    #[test]
    fn only_reboot_initiated_blocks_residual_cleanup() {
        assert!(uninstaller_reboot_initiated(Some(1641)));
        for code in [0, 3010, 1603] {
            assert!(!uninstaller_reboot_initiated(Some(code)));
        }
        assert!(!uninstaller_reboot_initiated(None));
    }

    #[test]
    fn exit_1641_marks_the_global_reboot_gate() {
        let app = crate::apps::InstalledApp {
            name: "RebootProducerFixture".into(),
            publisher: "Vendor".into(),
            version: "1.0".into(),
            install_location: String::new(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            source: "HKLM64".into(),
            registry_key: r"HKLM64\SOFTWARE\RebootProducerFixture".into(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        crate::executor::reboot::reset_for_test();
        assert!(record_reboot_exit(Some(1641), &app).0);
        assert!(crate::executor::reboot::is_pending(&crate::apps::app_key(
            &app
        )));
        assert!(crate::executor::reboot::any_pending());

        let other = crate::apps::InstalledApp {
            name: "OtherFixture".into(),
            ..app.clone()
        };
        assert!(!record_reboot_exit(Some(3010), &other).0);
        assert!(!crate::executor::reboot::is_pending(&crate::apps::app_key(
            &other
        )));
        crate::executor::reboot::reset_for_test();
        assert!(!crate::executor::reboot::any_pending());
    }

    #[test]
    fn reboot_pending_prevents_official_uninstall_work_before_spawn() {
        let app = crate::apps::InstalledApp {
            name: "PendingGateFixture".into(),
            publisher: "Vendor".into(),
            version: "1.0".into(),
            install_location: String::new(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            source: "HKLM64".into(),
            registry_key: r"HKLM64\SOFTWARE\PendingGateFixture".into(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        crate::executor::reboot::reset_for_test();
        assert!(record_reboot_exit(Some(1641), &app).0);
        let mut spawn_calls = 0;
        let blocked = with_no_reboot_pending(
            || {
                spawn_calls += 1;
                "spawned"
            },
            "blocked",
        );
        assert_eq!(blocked, "blocked");
        assert_eq!(spawn_calls, 0);

        crate::executor::reboot::reset_for_test();
        assert!(!record_reboot_exit(Some(3010), &app).0);
        let allowed = with_no_reboot_pending(
            || {
                spawn_calls += 1;
                "spawned"
            },
            "blocked",
        );
        assert_eq!(allowed, "spawned");
        assert_eq!(spawn_calls, 1);
        crate::executor::reboot::reset_for_test();
    }

    #[test]
    fn a_rewritten_source_cannot_reuse_another_identitys_trust() {
        let _g = crate::apps::trust_test_support::guard();
        let scanned = crate::apps::InstalledApp {
            name: "HkcuUserApp".into(),
            publisher: "Vendor".into(),
            version: "1.0".into(),
            install_location: String::new(),
            uninstall_string: r"C:\Users\me\AppData\Local\UserApp\uninstall.exe".into(),
            quiet_uninstall_string: String::new(),
            source: "HKCU".into(),
            registry_key: r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\HkcuUserApp"
                .into(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        crate::apps::remember_uninstall_commands(std::slice::from_ref(&scanned));
        assert!(crate::apps::trusted_scan_source(&scanned).is_some());

        // Same command bytes, forged identity: the trust record is keyed by the
        // scanned identity, so this must no longer resolve.
        let forged = crate::apps::InstalledApp {
            source: "HKLM64".into(),
            registry_key: r"HKLM64\SOFTWARE\Vendor\HkcuUserApp".into(),
            ..scanned.clone()
        };
        assert!(
            crate::apps::trusted_scan_source(&forged).is_none(),
            "a forged source/registry key must not inherit trust"
        );

        // The recorded identity still resolves, and reports its scanned source
        // (which is what the elevated-HKCU decision now consumes).
        assert_eq!(
            crate::apps::trusted_scan_source(&scanned).as_deref(),
            Some("HKCU")
        );
    }

    #[test]
    fn msi_substrings_do_not_replace_vendor_commands() {
        let guid = "{9A1B2C3D-1111-2222-3333-444455556666}";
        for exe in [
            "msiexec-helper.exe",
            r"C:\msiexec\uninstall.exe",
            "vendor.exe",
        ] {
            let raw = format!("\"{exe}\" --msiexec {guid}");
            let cmd = build_uninstall_command(&raw, "", false).unwrap();
            assert_eq!(cmd, vec![exe.to_string(), "--msiexec".into(), guid.into()]);
        }
        for exe in ["msiexec", "MSIEXEC.EXE", r"C:\System Tools\msiexec.exe"] {
            let cmd = build_uninstall_command(&format!("\"{exe}\" /x {guid}"), "", false).unwrap();
            assert_eq!(cmd[0], crate::regops::sys_tool("msiexec.exe"));
            assert!(cmd[2].eq_ignore_ascii_case(guid));
        }
    }

    #[test]
    fn only_whole_product_actions_can_generate_product_removals() {
        let a = "{11111111-1111-4111-8111-111111111111}";
        let b = "{22222222-2222-4222-8222-222222222222}";
        let good = format!("msiexec /X{a}");
        for other in [
            format!("/I {a} MSIPATCHREMOVE={b} /qb"),
            format!("/i{a} \"MSIPATCHREMOVE={b}\""),
            format!("/I {a} REMOVE=Extension"),
            format!("/I {a} REMOVE=all"),
            format!("/I {a} remove=ALL"),
            format!("/uninstall {a} /uninstall {b}"),
            format!("/uninstall {b} /uninstall {a}"),
            format!("REMOVE=One,Two /X{a}"),
            format!("/X{a} REMOVE=ALL ADDLOCAL=Utility"),
            format!("/I{a} PATCH=fix.msp"),
            format!("/fa {a}"),
            format!("/package {a} /uninstall {b}"),
        ] {
            let cmd = format!("msiexec {other}");
            for (normal, quiet) in [(&cmd[..], ""), ("", &cmd[..]), (&cmd, &good), (&good, &cmd)] {
                for prefer in [true, false] {
                    assert_eq!(
                        build_uninstall_command(normal, quiet, prefer),
                        None,
                        "{normal} {quiet}"
                    );
                }
            }
            assert!(crate::msi_target::parse(&cmd)
                .unwrap()
                .codes
                .contains(&a.to_string()));
        }
    }

    #[test]
    fn equivalent_product_switches_do_not_block_an_unambiguous_product() {
        let a = "{11111111-1111-4111-8111-111111111111}";
        let good = format!("msiexec /X{a}");
        let expected = build_uninstall_command(&good, "", true).unwrap();
        for flags in ["/uninstall", "/X", "/i"] {
            for ui in [
                "/quiet /norestart",
                "/qb-",
                "/qb-!",
                "/qb!-",
                "/qb+!",
                "/qb!+",
                "REMOVE=ALL REBOOT=ReallySuppress",
                "/qn",
                "/qb",
            ] {
                let cmd = format!("msiexec {flags} {a} {ui}");
                for pair in [("", &cmd[..]), (&cmd[..], ""), (&good, &cmd)] {
                    assert_eq!(
                        build_uninstall_command(pair.0, pair.1, true).as_ref(),
                        Some(&expected),
                        "{cmd}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_quiet_image_cannot_replace_the_selected_program() {
        let a = r"C:\Tools\One\remove.exe";
        let b = r"C:\Tools\Two\remove.exe /S";
        for (left, right) in [(a, b), (b, a), (a, "remova-store:Store.Package_123")] {
            for prefer in [true, false] {
                assert!(build_uninstall_command(left, right, prefer).is_none());
                assert!(crate::msi_target::resolve(left, right).is_err());
            }
        }
        let quiet = r#""C:\Tools\ONE\remove.exe" /S"#;
        assert_eq!(build_uninstall_command(a, quiet, true).unwrap()[1], "/S");
        assert_eq!(build_uninstall_command(a, quiet, false).unwrap(), vec![a]);
    }

    #[test]
    fn product_is_bound_to_the_installer_action() {
        let a = "{11111111-1111-4111-8111-111111111111}";
        let b = "{22222222-2222-4222-8222-222222222222}";
        for exe in ["msiexec", "MSIEXEC.EXE", r#""C:\System Tools\msiexec.exe""#] {
            for action in [format!("/X{a}"), format!("/i {a}"), format!("/x\"{a}\"")] {
                let log = format!(r#"/l*v "C:\Test Logs\{b}.log""#);
                for args in [
                    action.clone(),
                    format!("{action} {log}"),
                    format!("{log} {action}"),
                ] {
                    for (plain, quiet) in [
                        (format!("{exe} {args}"), String::new()),
                        (String::new(), format!("{exe} {args}")),
                        (format!("{exe} {args}"), format!("msiexec /x {a}")),
                    ] {
                        let cmd = build_uninstall_command(&plain, &quiet, true).unwrap();
                        assert_eq!(cmd[1], "/x");
                        assert_eq!(cmd[2], a, "{plain} {quiet}");
                    }
                }
            }
        }
    }

    #[test]
    fn ambiguous_product_commands_have_no_dispatch() {
        let a = "{11111111-1111-4111-8111-111111111111}";
        let b = "{22222222-2222-4222-8222-222222222222}";
        let good = format!("msiexec /x {a}");
        for quiet in [
            format!("msiexec /X{b}"),
            format!("msiexec /i {b}"),
            b.into(),
            r"C:\Vendor\setup.exe".into(),
        ] {
            for prefer in [true, false] {
                assert!(
                    build_uninstall_command(&good, &quiet, prefer).is_none(),
                    "{quiet}"
                );
            }
        }
        for args in [
            format!("/log {a}"),
            format!("/x {a} /X{b}"),
            format!("/i {a} /x {a}"),
            format!("/X {a}junk"),
            format!("/x /log {b}"),
            format!("/x \"{a}"),
            format!("PROPERTY={a}"),
            format!("/x \"C:\\Test\\{a}.msi\""),
        ] {
            assert!(
                build_uninstall_command(&format!("msiexec {args}"), "", true).is_none(),
                "{args}"
            );
        }
    }

    #[test]
    fn msi_only_for_msiexec_or_bare_guid() {
        // MSI product code string
        let bare = build_uninstall_command(r"{9A1B2C3D-1111-2222-3333-444455556666}", "", false);
        assert!(
            matches!(bare.as_deref(), Some([msi, ..]) if msi == &crate::regops::sys_tool("msiexec.exe"))
        );
        assert!(std::path::Path::new(&bare.unwrap()[0]).is_absolute());
        // msiexec with extra args
        let msi = build_uninstall_command(
            r#"C:\Windows\System32\msiexec.exe /x {9A1B2C3D-1111-2222-3333-444455556666}"#,
            "",
            false,
        );
        assert!(msi.is_some());
        // Non-MSI uninstall that merely contains a GUID → quoted exe path
        let other = build_uninstall_command(
            r#""C:\Program Files\Vendor\App\unins000.exe" /GUID={9A1B2C3D-1111-2222-3333-444455556666}"#,
            "",
            false,
        )
        .expect("quoted exe");
        assert_eq!(other[0], r"C:\Program Files\Vendor\App\unins000.exe");
        assert!(!other[0].eq_ignore_ascii_case("msiexec.exe"));
    }

    #[test]
    fn store_uninstall_maps_to_powershell() {
        let cmd = build_uninstall_command(
            "remova-store:Microsoft.WindowsCalculator_10.2210.0.0_x64__8wekyb3d8bbwe",
            "",
            true,
        )
        .unwrap();
        assert_eq!(
            cmd[0],
            crate::regops::sys_tool(r"WindowsPowerShell\v1.0\powershell.exe")
        );
        assert!(std::path::Path::new(&cmd[0]).is_absolute());
        assert!(cmd.iter().any(|a| a.contains("Remove-AppxPackage")));
        assert!(cmd
            .iter()
            .any(|a| a.contains("Microsoft.WindowsCalculator_10.2210.0.0_x64__8wekyb3d8bbwe")));
    }

    #[test]
    fn msi_guid() {
        let cmd = build_uninstall_command(
            r"MsiExec.exe /X{12345678-1234-1234-1234-1234567890AB}",
            "",
            true,
        )
        .unwrap();
        assert_eq!(cmd[0], crate::regops::sys_tool("msiexec.exe"));
        assert!(
            cmd.contains(&"/x".to_string()) || cmd.iter().any(|x| x.eq_ignore_ascii_case("/x"))
        );
        assert!(cmd
            .iter()
            .any(|x| x.eq_ignore_ascii_case("{12345678-1234-1234-1234-1234567890AB}")));
    }

    #[test]
    fn quoted_exe() {
        let cmd =
            build_uninstall_command(r#""C:\Program Files\App\uninst.exe" /S /foo=bar"#, "", true)
                .unwrap();
        assert_eq!(cmd[0], r"C:\Program Files\App\uninst.exe");
        assert!(cmd.iter().any(|x| x == "/S"));
    }

    #[test]
    fn split_win_args_follows_windows_quoting_rules() {
        assert_eq!(
            split_win_args("C:\\a\\uninst.exe /S /v"),
            vec!["C:\\a\\uninst.exe", "/S", "/v"]
        );
        // A space inside quotes stays in one token.
        assert_eq!(
            split_win_args("C:\\a.exe --log=\"C:\\My Logs\\x.txt\" --q"),
            vec!["C:\\a.exe", "--log=C:\\My Logs\\x.txt", "--q"]
        );
        // Doubled quotes inside a quoted run collapse to one literal quote.
        assert_eq!(
            split_win_args("\"C:\\a\\un \"\"weird\"\" inst.exe\""),
            vec!["C:\\a\\un \"weird\" inst.exe"]
        );
        // A backslash before a quote escapes it instead of closing the run.
        assert_eq!(split_win_args("\"C:\\p\\\" x\""), vec!["C:\\p\" x"]);
        // An even run of backslashes halves and still closes the quote.
        assert_eq!(
            split_win_args("\"C:\\tools\\\\\" /S"),
            vec!["C:\\tools\\", "/S"]
        );
        // An explicitly empty quoted argument survives.
        assert_eq!(
            split_win_args("C:\\a.exe \"\" /S"),
            vec!["C:\\a.exe", "", "/S"]
        );
        assert!(split_win_args("   ").is_empty());
    }

    #[test]
    fn prefer_quiet() {
        let cmd =
            build_uninstall_command(r"C:\a\uninst.exe", r#""C:\a\uninst.exe" /S"#, true).unwrap();
        assert!(cmd.iter().any(|x| x == "/S"));
    }

    #[test]
    fn empty_none() {
        assert!(build_uninstall_command("", "", true).is_none());
    }

    #[test]
    fn official_uninstall_no_string() {
        let _g = crate::apps::trust_test_support::guard();
        let app = crate::apps::InstalledApp {
            name: "Ghost".into(),
            version: String::new(),
            publisher: String::new(),
            install_location: String::new(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            source: "HKLM64".into(),
            registry_key: String::new(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        crate::apps::remember_uninstall_commands(std::slice::from_ref(&app));
        let r = run_official_uninstall(&app);
        assert!(!r.had_command);
        assert!(!r.ok);
        assert_eq!(r.message, "no uninstall string");
    }

    /// A command that exists but is refused must not be reported as "there was
    /// no command". The pipeline aborts on `had_command && !ok`; reporting
    /// `false` here made it proceed and delete the leftovers of an app that is
    /// still installed, leaving it un-uninstallable from Programs & Features.
    #[test]
    fn refused_uninstaller_still_counts_as_having_a_command() {
        // An uninstall string the trust set has never seen, so the command is
        // present but refused.
        let app = crate::apps::InstalledApp {
            name: "Stale".into(),
            version: String::new(),
            publisher: String::new(),
            install_location: String::new(),
            uninstall_string: r"C:\Vendor\unins000.exe".into(),
            quiet_uninstall_string: String::new(),
            source: "HKLM64".into(),
            registry_key: String::new(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        let r = run_official_uninstall(&app);
        assert!(!r.ok);
        assert_eq!(r.message, "uninstall command not from latest app scan");
        assert!(
            r.had_command,
            "a refused command must still be reported so cleanup aborts"
        );
    }

    /// An uninstall string that is present but cannot be parsed into argv must
    /// also count as "there was a command". Both shapes below are reachable
    /// from real vendor data (dirty `UninstallString` values), and reporting
    /// `had_command: false` for them meant the pipeline's abort gate never
    /// fired, so cleanup deleted the leftovers of an app that is still
    /// registered in Programs & Features.
    #[test]
    fn unparseable_uninstall_string_still_counts_as_having_a_command() {
        let _trust = crate::apps::trust_test_support::guard();
        for bad in [
            // Opens a quoted exe path but never closes the quote.
            r#""C:\Vendor\My App\unins000.exe /SILENT"#,
            // Appx PackageFullName with a character outside [A-Za-z0-9._-].
            "remova-store:Vendor App_1.2.3.0_x64__8wekyb3d8bbwe!",
            // Over the 200-char PackageFullName ceiling.
            format!("remova-store:{}", "a".repeat(201)).as_str(),
        ] {
            let app = crate::apps::InstalledApp {
                name: "Dirty".into(),
                version: String::new(),
                publisher: String::new(),
                install_location: String::new(),
                uninstall_string: bad.to_string(),
                quiet_uninstall_string: String::new(),
                source: "HKLM64".into(),
                registry_key: String::new(),
                estimated_size_kb: 0,
                install_date: String::new(),
                display_icon: String::new(),
            };
            // The command string must be non-empty, or the early return is the
            // legitimate "there really is no command" case.
            assert!(!app.uninstall_string.trim().is_empty());
            assert!(
                build_uninstall_command(&app.uninstall_string, &app.quiet_uninstall_string, true)
                    .is_none(),
                "fixture must actually be unparseable"
            );
            // Arm the trust set for exactly this command so the run reaches the
            // parse step instead of the earlier "not from latest scan" refusal,
            // then put the process-wide set back the way it was found.
            crate::apps::remember_uninstall_commands(std::slice::from_ref(&app));
            let r = run_official_uninstall(&app);
            assert!(!r.ok);
            assert_eq!(
                r.message, "unusable uninstall command",
                "the message must not claim there was no command for {bad:?}"
            );
            assert!(
                r.had_command,
                "an unparseable command must still be reported so cleanup aborts"
            );
        }
    }
}

#[cfg(windows)]
#[test]
fn handoff_rechecks_rules_after_short_name_registration() {
    use crate::apps::inventory_test_support;
    let root = crate::test_support::TempDir::new("equivalent-registration");
    let long = root.join("Fixture Shared Components");
    std::fs::create_dir(&long).unwrap();
    let short = crate::fsutil::short_path_form(&long).unwrap_or_default();
    if short.is_empty() || std::path::Path::new(&short).file_name() == long.file_name() {
        eprintln!("No distinct short-name fixture available on this volume");
        return;
    }
    let id = crate::fsutil::local_directory_id(&long).unwrap();
    assert_eq!(
        crate::fsutil::local_directory_id(std::path::Path::new(&short)).unwrap(),
        id
    );
    eprintln!("Confirmed distinct short and long directory names with matching identity");
    let full = long.display().to_string();
    let nested = format!(
        r"{}\{}",
        root.display(),
        std::path::Path::new(&short)
            .file_name()
            .unwrap()
            .to_string_lossy()
    );
    use std::os::windows::fs::OpenOptionsExt;
    let check = |occupied: bool| {
        let _held = occupied.then(|| {
            std::fs::OpenOptions::new()
                .access_mode(0x81)
                .share_mode(0)
                .custom_flags(0x02200000)
                .open(&long)
                .unwrap()
        });
        let mut counts = vec![];
        for (path, rule) in [
            (short.clone(), full.clone()),
            (full.clone(), short.clone()),
            (format!(r"{nested}\not-created"), full.clone()),
            (format!(r"{full}\child"), short.clone()),
            (format!("{full}Other"), short.clone()),
            (full.clone(), format!(r"{short}\child")),
            (short.clone(), String::new()),
        ] {
            let file = root.join("rules.json");
            crate::ignore::with_test_ignore_path(file, || {
                crate::ignore::save(&Default::default()).unwrap();
                let app = crate::apps::InstalledApp {
                    name: "Fixture".into(),
                    version: "1".into(),
                    source: "HKCU".into(),
                    registry_key: r"HKCU\Fixture".into(),
                    install_location: path,
                    uninstall_string: "fixture.exe".into(),
                    quiet_uninstall_string: String::new(),
                    publisher: String::new(),
                    display_icon: String::new(),
                    estimated_size_kb: 0,
                    install_date: String::new(),
                };
                let row = app.clone();
                let _source = inventory_test_support::use_source(move || {
                    crate::ignore::save(&crate::ignore::IgnoreList {
                        paths: if rule.is_empty() {
                            vec![]
                        } else {
                            vec![rule.clone()]
                        },
                        ..Default::default()
                    })
                    .unwrap();
                    (
                        vec![row.clone()],
                        crate::scan_contract::ScanCompleteness::complete(),
                    )
                });
                counts.push(usize::from(verify_handoff(&app, &app, None, None).is_ok()));
            })
        }
        eprintln!("verified dispatch counters while occupied={occupied}: {counts:?}");
        assert_eq!(counts, [0, 0, 0, 0, 1, 1, 1]);
    };
    check(false);
    check(true);
    assert_eq!(crate::fsutil::local_directory_id(&long).unwrap(), id);
    check(false);
}

#[test]
fn handoff_rechecks_rules_after_registration_read_before_dispatch() {
    use crate::apps::inventory_test_support;
    let _lock = crate::test_support::EnvLock::new();
    for change in [
        "none",
        "name",
        "publisher",
        "path",
        "unreadable",
        "quoted",
        "variable",
        "prefix",
        "adjacent",
        "variable_rule",
    ] {
        let root = crate::test_support::TempDir::new("handoff-visibility");
        let file = root.join("ignore.json");
        let _var = crate::test_support::EnvVar::set("REMOVA_REVIEW_ROOT", root.as_os_str());
        let absolute = root.join("app").display().to_string();
        crate::ignore::with_test_ignore_path(file.clone(), || {
            crate::ignore::save(&Default::default()).unwrap();
            let app = crate::apps::InstalledApp {
                name: "Tool".into(),
                version: "2".into(),
                source: "HKCU".into(),
                registry_key: "HKCU\\Fixture".into(),
                publisher: "Vendor".into(),
                install_location: match change {
                    "quoted" => format!("\"{absolute}\\child\""),
                    "variable" => r#""%REMOVA_REVIEW_ROOT%/app/child""#.into(),
                    "prefix" => format!(r"\\?\{absolute}\child"),
                    "adjacent" => format!("{absolute}Extra"),
                    _ => absolute.clone(),
                },
                display_icon: String::new(),
                estimated_size_kb: 1,
                install_date: String::new(),
                uninstall_string: "fixture-uninstall.exe --tool".into(),
                quiet_uninstall_string: String::new(),
            };
            let row = app.clone();
            let mut first = true;
            let _source = inventory_test_support::use_source(move || {
                if first {
                    first = false;
                    match change {
                        "name" => {
                            crate::ignore::add_name(&row.name).unwrap();
                        }
                        "publisher" => {
                            crate::ignore::add_publisher(&row.publisher).unwrap();
                        }
                        "path" | "quoted" | "variable" | "prefix" | "adjacent"
                        | "variable_rule" => {
                            crate::ignore::save(&crate::ignore::IgnoreList {
                                paths: vec![if change == "variable_rule" {
                                    r#""%REMOVA_REVIEW_ROOT%\app""#.to_string()
                                } else {
                                    absolute.clone()
                                }],
                                ..Default::default()
                            })
                            .unwrap();
                        }
                        "unreadable" => std::fs::write(&file, b"{").unwrap(),
                        _ => (),
                    }
                }
                (
                    vec![row.clone()],
                    crate::scan_contract::ScanCompleteness::complete(),
                )
            });
            let mut dispatches = 0;
            if let Ok(_guard) = verify_handoff(&app, &app, None, None) {
                dispatches += 1;
            }
            assert_eq!(
                dispatches,
                usize::from(matches!(change, "none" | "adjacent")),
                "{change}"
            );
        });
    }
}

#[test]
fn handoff_checks_the_consumed_generation_for_each_source() {
    use crate::apps::inventory_test_support as fixture;
    let root = crate::test_support::TempDir::new("handoff-generation");
    crate::ignore::with_test_ignore_path(root.join("ignore.json"), || {
        for source in ["HKCU", "HKLM64", "HKLM32", "Store"] {
            let app = crate::apps::InstalledApp {
                name: "App".into(),
                version: "1".into(),
                source: source.into(),
                registry_key: format!(r"{source}\Example"),
                publisher: "Fixture".into(),
                install_location: String::new(),
                display_icon: String::new(),
                estimated_size_kb: 0,
                install_date: "2026-01-01".into(),
                uninstall_string: "unused.exe".into(),
                quiet_uninstall_string: String::new(),
            };
            let row = app.clone();
            let _guard = fixture::use_source(move || {
                (
                    vec![row.clone()],
                    crate::scan_contract::ScanCompleteness::complete(),
                )
            });
            let prior = fixture::REGISTRATION_TIME.with(|v| v.replace(133_000_000_000_000_000));
            let bound = crate::apps::registration_stamp(&app);
            assert!(verify_handoff(&app, &app, None, bound).is_ok());
            fixture::REGISTRATION_TIME.with(|v| v.set(v.get() + 300_000_000));
            assert!(verify_handoff(&app, &app, None, bound).is_err());
            assert!(
                verify_handoff(&app, &app, None, crate::apps::registration_stamp(&app)).is_ok()
            );
            fixture::REGISTRATION_TIME.with(|v| v.set(prior));
        }
    });
}
