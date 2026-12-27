//! Safety guards — port of Python safety.py for later delete paths.
//! Read-only phase: functions are unit-tested here for parity.

#[cfg(windows)]
pub(crate) mod libraries;

/// Critical Windows service names that must never be deleted or disabled via manage IPC.
pub fn critical_service_names() -> &'static [&'static str] {
    &[
        "eventlog",
        "dhcp",
        "dnscache",
        "lanmanserver",
        "lanmanworkstation",
        "winmgmt",
        "wuauserv",
        "bits",
        "cryptsvc",
        "trustedinstaller",
        "wscsvc",
        "mpssvc",
        "rpcss",
        "schedule",
        "spooler",
        "themes",
        // Manage-path expansions : core OS / security / session services.
        "appinfo",
        "profsvc",
        "dcomlaunch",
        "power",
        "windefend",
        "securityhealthservice",
        "eventsystem",
        "lsm",
        "samss",
        "netlogon",
        "msiserver",
        "rpceptmapper",
        "gpsvc",
        "iphlpsvc",
        "nsi",
        "sens",
        "shellhwdetection",
        "trkwks",
        "wcmsvc",
        "wlansvc",
        "wudfsvc",
        "w32time",
        "usosvc",
        "waasmedicsvc",
        "dosvc",
        "sppsvc",
        "winrm",
    ]
}

/// True when `name` is a critical system service (case-insensitive).
pub fn is_critical_service(name: &str) -> bool {
    let n = name.trim();
    if n.is_empty() {
        return true;
    }
    critical_service_names()
        .iter()
        .any(|c| c.eq_ignore_ascii_case(n))
}

/// Manage IPC may only write REG_BINARY under these StartupApproved roots.
pub fn is_allowed_startup_approved_key(key_path: &str) -> bool {
    let low = key_path.trim().replace('/', "\\").to_uppercase();
    const ALLOWED: &[&str] = &[
        r"HKCU\SOFTWARE\MICROSOFT\WINDOWS\CURRENTVERSION\EXPLORER\STARTUPAPPROVED\PACKAGEDSTARTUP",
        r"HKCU\SOFTWARE\MICROSOFT\WINDOWS\CURRENTVERSION\EXPLORER\STARTUPAPPROVED\STARTUPFOLDER",
        r"HKCU\SOFTWARE\MICROSOFT\WINDOWS\CURRENTVERSION\EXPLORER\STARTUPAPPROVED\RUN",
        r"HKLM\SOFTWARE\MICROSOFT\WINDOWS\CURRENTVERSION\EXPLORER\STARTUPAPPROVED\RUN",
        r"HKLM64\SOFTWARE\MICROSOFT\WINDOWS\CURRENTVERSION\EXPLORER\STARTUPAPPROVED\RUN",
        r"HKLM32\SOFTWARE\MICROSOFT\WINDOWS\CURRENTVERSION\EXPLORER\STARTUPAPPROVED\RUN",
        r"HKLM\SOFTWARE\WOW6432NODE\MICROSOFT\WINDOWS\CURRENTVERSION\EXPLORER\STARTUPAPPROVED\RUN",
    ];
    ALLOWED.iter().any(|a| low == *a)
}

/// Run / RunOnce keys that manage may enable/disable (StartupApproved companions).
pub fn is_allowed_run_key(key_path: &str) -> bool {
    let low = key_path.trim().replace('/', "\\").to_uppercase();
    let low = crate::regops::normalize_reg_exe_hive(&low).to_uppercase();
    const ALLOWED: &[&str] = &[
        r"HKLM\SOFTWARE\MICROSOFT\WINDOWS\CURRENTVERSION\RUN",
        r"HKLM\SOFTWARE\MICROSOFT\WINDOWS\CURRENTVERSION\RUNONCE",
        r"HKLM\SOFTWARE\WOW6432NODE\MICROSOFT\WINDOWS\CURRENTVERSION\RUN",
        r"HKLM\SOFTWARE\WOW6432NODE\MICROSOFT\WINDOWS\CURRENTVERSION\RUNONCE",
        r"HKCU\SOFTWARE\MICROSOFT\WINDOWS\CURRENTVERSION\RUN",
        r"HKCU\SOFTWARE\MICROSOFT\WINDOWS\CURRENTVERSION\RUNONCE",
        r"HKLM\SOFTWARE\MICROSOFT\WINDOWS\CURRENTVERSION\POLICIES\EXPLORER\RUN",
        r"HKCU\SOFTWARE\MICROSOFT\WINDOWS\CURRENTVERSION\POLICIES\EXPLORER\RUN",
    ];
    ALLOWED.iter().any(|a| low == *a)
}

/// Critical by name OR Microsoft-family — the single rule that manage writes
/// AND native deletions/stop-start must agree on, so a service the write gate
/// protects can never be removed or stopped through another path.
pub(crate) fn is_protected_service_name(name: &str) -> bool {
    if is_critical_service(name) {
        return true;
    }
    // Microsoft-family services (MSMQ, MsSqlServer, Microsoft*, MS *).
    let low = name.trim().to_lowercase();
    low.starts_with("microsoft")
        || low.starts_with("ms ")
        || low == "msmq"
        || low.starts_with("mssql")
        || low.starts_with("msdtc")
        || low.starts_with("mspq")
        || low.starts_with("mstee")
}

/// Unified write-policy for manage IPC ( light): critical service + startup-approved keys.
pub fn allow_manage_service_write(name: &str) -> Result<(), String> {
    crate::fsutil::validate_native_name(name)?;
    let n = name.trim();
    if n.is_empty() || n.contains('\\') || n.contains('/') {
        return Err(crate::error::manage_err("bad_name", "bad service name").to_ipc());
    }
    if is_protected_service_name(n) {
        return Err(crate::error::manage_err("protected", n).to_ipc());
    }
    Ok(())
}

pub fn allow_manage_reg_write(
    key_path: &str,
    require_startup_approved: bool,
) -> Result<(), String> {
    crate::fsutil::validate_native_name(key_path)?;
    if require_startup_approved {
        if !is_allowed_startup_approved_key(key_path) {
            return Err(crate::error::manage_err("protected_registry", key_path).to_ipc());
        }
        return Ok(());
    }
    if !is_allowed_run_key(key_path) && !is_allowed_startup_approved_key(key_path) {
        return Err(crate::error::manage_err("protected_registry", key_path).to_ipc());
    }
    Ok(())
}

/// intrinsic write-target allowlist for registry value primitives.
/// Covers every legitimate writer in the codebase — Uninstall roots (product
/// metadata), Run/RunOnce + StartupApproved (startup management) and
/// per-service keys (start type) — so a value write can
/// never land outside these shapes even if a future caller forgets its gate.
pub fn allow_reg_value_write(key_path: &str, value_name: Option<&str>) -> Result<(), String> {
    crate::fsutil::validate_native_name(key_path)?;
    if let Some(name) = value_name {
        crate::fsutil::validate_native_name(name)?;
    }
    let low = normalize_hklm(key_path);
    const UNINSTALL_ROOTS: &[&str] = &[
        "HKLM\\SOFTWARE\\MICROSOFT\\WINDOWS\\CURRENTVERSION\\UNINSTALL",
        "HKLM\\SOFTWARE\\WOW6432NODE\\MICROSOFT\\WINDOWS\\CURRENTVERSION\\UNINSTALL",
        "HKCU\\SOFTWARE\\MICROSOFT\\WINDOWS\\CURRENTVERSION\\UNINSTALL",
        "HKCU\\SOFTWARE\\WOW6432NODE\\MICROSOFT\\WINDOWS\\CURRENTVERSION\\UNINSTALL",
    ];
    const SERVICES_PREFIX: &str = "HKLM\\SYSTEM\\CURRENTCONTROLSET\\SERVICES\\";
    if UNINSTALL_ROOTS
        .iter()
        .any(|r| low == *r || low.starts_with(&format!("{r}\\")))
        || is_allowed_run_key(key_path)
        || is_allowed_startup_approved_key(key_path)
    {
        return Ok(());
    }
    // Services: intrinsic gate must refuse critical / Microsoft-family names
    // even if a future caller skips `allow_manage_service_write`. Writes are
    // also value-name whitelisted: only the `Start` start-type value is ever
    // legitimately managed — a planted `ServiceDll` or similar must not be
    // overwritable through the write primitives.
    if low.starts_with(SERVICES_PREFIX) && low.len() > SERVICES_PREFIX.len() {
        if !value_name.is_some_and(|v| v.eq_ignore_ascii_case("Start")) {
            return Err(crate::error::safety_err(format!(
                "registry write outside allowlist: {key_path} (services accept only Start)"
            ))
            .to_ipc());
        }
        let leaf = registry_key_part(key_path)
            .replace('/', "\\")
            .rsplit('\\')
            .next()
            .unwrap_or("")
            .to_string();
        allow_manage_service_write(&leaf)?;
        return Ok(());
    }
    Err(crate::error::safety_err(format!("registry write outside allowlist: {key_path}")).to_ipc())
}

pub(crate) fn normalize_hklm(key_path: &str) -> String {
    let low = key_path.replace('/', "\\").to_uppercase();
    let low = low
        .strip_prefix("HKLM64\\")
        .map(|s| format!("HKLM\\{s}"))
        .unwrap_or(low);
    let low = low
        .strip_prefix("HKLM32\\")
        .map(|s| format!("HKLM\\{s}"))
        .unwrap_or(low);
    // A trailing separator must never survive normalization: root-refusal
    // arms compare equality, while allow arms match `{root}\` prefixes — an
    // untrimmed `...\Uninstall\` would pass the allow arm and authorize
    // deleting the protected root itself.
    low.trim_end_matches(['\\', '/']).to_string()
}

/// Registry paths may carry a trailing `|ValueName`. Gates that judge the key
/// tree (protected prefixes, service names) must compare the key part only —
/// otherwise `HKLM\SYSTEM|X` slips past `HKLM\SYSTEM` / `HKLM\SYSTEM\`.
pub(crate) fn registry_key_part(key_path: &str) -> &str {
    match key_path.rsplit_once('|') {
        Some((key, _)) => key,
        None => key_path,
    }
}

/// Final gate for registry key/value paths (same shape as Python `is_safe_to_delete_registry`).
pub fn is_safe_to_delete_registry(key_path: &str) -> Result<(), String> {
    crate::fsutil::validate_native_name(key_path)?;
    if key_path.trim().is_empty() {
        return Err(crate::error::safety_err("empty registry path").to_ipc());
    }
    // Value-shaped `key|Value`: empty name never authorizes deleting the key.
    // Tree rules below always judge the key part only (see `registry_key_part`).
    let value_name = match key_path.rsplit_once('|') {
        Some((_, val)) => {
            if val.trim().is_empty() {
                return Err(
                    crate::error::safety_err("registry value name must not be empty").to_ipc(),
                );
            }
            Some(val)
        }
        None => None,
    };
    let low = normalize_hklm(registry_key_part(key_path));
    // An explicit 32-bit view must not slip past the protected-prefix arms.
    let low = low.replace("\\SOFTWARE\\WOW6432NODE\\", "\\SOFTWARE\\");

    let uninstall_roots = [
        "HKLM\\SOFTWARE\\MICROSOFT\\WINDOWS\\CURRENTVERSION\\UNINSTALL",
        "HKLM\\SOFTWARE\\WOW6432NODE\\MICROSOFT\\WINDOWS\\CURRENTVERSION\\UNINSTALL",
        "HKCU\\SOFTWARE\\MICROSOFT\\WINDOWS\\CURRENTVERSION\\UNINSTALL",
        "HKCU\\SOFTWARE\\WOW6432NODE\\MICROSOFT\\WINDOWS\\CURRENTVERSION\\UNINSTALL",
    ];
    for root in uninstall_roots {
        if low == root {
            return Err(crate::error::safety_err("uninstall root protected").to_ipc());
        }
        if low.starts_with(&format!("{root}\\")) {
            return Ok(());
        }
    }

    // A product whose DisplayName is exactly a shared vendor name must never
    // turn the whole vendor tree into a delete target. Subkeys stay eligible.
    const VENDOR_ROOTS: &[&str] = &[
        "MICROSOFT",
        "ADOBE",
        "INTEL",
        "GOOGLE",
        "NVIDIA",
        "AMD",
        "APPLE",
        "ORACLE",
        "MOZILLA",
    ];
    for hive in ["HKLM\\SOFTWARE", "HKCU\\SOFTWARE"] {
        for vendor in VENDOR_ROOTS {
            if low == format!("{hive}\\{vendor}") {
                return Err(crate::error::safety_err("vendor root protected").to_ipc());
            }
        }
    }

    let app_paths_roots = [
        "HKLM\\SOFTWARE\\MICROSOFT\\WINDOWS\\CURRENTVERSION\\APP PATHS",
        "HKLM\\SOFTWARE\\WOW6432NODE\\MICROSOFT\\WINDOWS\\CURRENTVERSION\\APP PATHS",
        "HKCU\\SOFTWARE\\MICROSOFT\\WINDOWS\\CURRENTVERSION\\APP PATHS",
        "HKCU\\SOFTWARE\\WOW6432NODE\\MICROSOFT\\WINDOWS\\CURRENTVERSION\\APP PATHS",
    ];
    for root in app_paths_roots {
        if low == root {
            return Err(crate::error::safety_err("app paths root protected").to_ipc());
        }
        if low.starts_with(&format!("{root}\\")) {
            return Ok(());
        }
    }

    // Windows Firewall rule values (SOP §8-1): only the value-shaped form on
    // the exact FirewallRules key. The dedicated command re-scans the rule and
    // backs the key up before calling the primitive.
    if value_name.is_some_and(|v| !v.trim().is_empty())
        && low
            == "HKLM\\SYSTEM\\CURRENTCONTROLSET\\SERVICES\\SHAREDACCESS\\PARAMETERS\\FIREWALLPOLICY\\FIREWALLRULES"
    {
        return Ok(());
    }

    // MuiCache (M4/SOP §8-2): only the exact shell cache key, and only a
    // FriendlyAppName value. The key itself (or any other value) must never be
    // deletable — the scanner only ever emits these trace values.
    const MUICACHE_KEY: &str =
        "HKCU\\SOFTWARE\\CLASSES\\LOCAL SETTINGS\\SOFTWARE\\MICROSOFT\\WINDOWS\\SHELL\\MUICACHE";
    if low == MUICACHE_KEY {
        return match value_name {
            Some(v) if v.trim().to_lowercase().ends_with(".friendlyappname") => Ok(()),
            _ => Err(
                crate::error::safety_err("MuiCache accepts only FriendlyAppName values").to_ipc(),
            ),
        };
    }

    // Installer database (SOP §9.7): everything under Classes\Installer is
    // protected except the packed 32-hex product key directly under
    // Products (either view). Callers must still match ProductName against a
    // freshly scanned app.
    for installer_root in [
        "HKLM\\SOFTWARE\\CLASSES\\INSTALLER",
        "HKLM\\SOFTWARE\\WOW6432NODE\\CLASSES\\INSTALLER",
    ] {
        if low == installer_root || low.starts_with(&format!("{installer_root}\\")) {
            let products = format!("{installer_root}\\PRODUCTS");
            if let Some(rest) = low.strip_prefix(&format!("{products}\\")) {
                if rest.len() == 32
                    && !rest.contains('\\')
                    && rest.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    return Ok(());
                }
            }
            return Err(
                crate::error::safety_err("only packed installer product keys allowed").to_ipc(),
            );
        }
    }

    // Services: direct child only; critical names blocked
    let services_root = "HKLM\\SYSTEM\\CURRENTCONTROLSET\\SERVICES";
    if low == services_root {
        return Err(crate::error::safety_err("services root protected").to_ipc());
    }
    if let Some(rest) = low.strip_prefix(&format!("{services_root}\\")) {
        // `rest` is already the key part (value name stripped above).
        if rest.contains('\\') {
            return Err(crate::error::safety_err("only top-level service keys allowed").to_ipc());
        }
        if rest.is_empty() {
            // `Services\|Start` — no service named; never authorize.
            return Err(crate::error::safety_err("service key name must not be empty").to_ipc());
        }
        if is_protected_service_name(rest) {
            return Err(crate::error::safety_err("critical system service protected").to_ipc());
        }
        return Ok(());
    }

    // Task Cache tree: block Microsoft\, allow vendor tasks
    let task_root =
        "HKLM\\SOFTWARE\\MICROSOFT\\WINDOWS NT\\CURRENTVERSION\\SCHEDULE\\TASKCACHE\\TREE";
    if low == task_root {
        return Err(crate::error::safety_err("task tree root protected").to_ipc());
    }
    if let Some(rest) = low.strip_prefix(&format!("{task_root}\\")) {
        if rest == "MICROSOFT" || rest.starts_with("MICROSOFT\\") {
            return Err(crate::error::safety_err("system scheduled tasks protected").to_ipc());
        }
        return Ok(());
    }

    // Run/RunOnce values: key|ValueName only, never the key itself.
    // Empty ValueName (`…\Run|`) must NOT authorize deleting the whole Run key
    // (handled above). A value on a Run root is legal; the bare root is not.
    let run_roots = [
        "HKLM\\SOFTWARE\\MICROSOFT\\WINDOWS\\CURRENTVERSION\\RUN",
        "HKLM\\SOFTWARE\\MICROSOFT\\WINDOWS\\CURRENTVERSION\\RUNONCE",
        "HKLM\\SOFTWARE\\WOW6432NODE\\MICROSOFT\\WINDOWS\\CURRENTVERSION\\RUN",
        "HKLM\\SOFTWARE\\WOW6432NODE\\MICROSOFT\\WINDOWS\\CURRENTVERSION\\RUNONCE",
        "HKCU\\SOFTWARE\\MICROSOFT\\WINDOWS\\CURRENTVERSION\\RUN",
        "HKCU\\SOFTWARE\\MICROSOFT\\WINDOWS\\CURRENTVERSION\\RUNONCE",
    ];
    for root in run_roots {
        if low == root {
            if value_name.is_some() {
                return Ok(());
            }
            return Err(crate::error::safety_err("run root protected").to_ipc());
        }
    }

    // PROTECTED prefixes (Python parity)
    let protected = [
        "HKLM\\SYSTEM",
        "HKLM\\HARDWARE",
        "HKLM\\SAM",
        "HKLM\\SECURITY",
        "HKLM\\SOFTWARE\\MICROSOFT\\WINDOWS",
        "HKLM\\SOFTWARE\\MICROSOFT\\WINDOWS NT",
        "HKLM\\SOFTWARE\\MICROSOFT\\WINDOWS\\CURRENTVERSION",
        "HKLM\\SOFTWARE\\MICROSOFT\\CRYPTOGRAPHY",
        "HKCU\\SOFTWARE\\MICROSOFT\\WINDOWS",
        "HKCU\\SOFTWARE\\MICROSOFT\\WINDOWS\\CURRENTVERSION",
    ];
    for pref in protected {
        if low == pref || low.starts_with(&format!("{pref}\\")) {
            return Err(crate::error::safety_err("protected registry prefix").to_ipc());
        }
    }

    Ok(())
}

/// Drive-relative SYSTEM roots, protected on EVERY drive. Shared by the
/// delete gate (`is_safe_fs`) and the restore gate (`is_safe_restore_target`)
/// so deletion and restore cannot disagree about `D:\Windows\...`-shaped paths.
/// Install roots (\program files*) are deliberately NOT here for delete:
/// secondary-drive install dirs are legitimate cleanup targets — they stay
/// delete-protected via `protected_fs_prefixes` subtrees on the system drive.
const PROTECTED_AFTER_DRIVE_SUFFIXES: [&str; 3] =
    [r"\windows", r"\windows.old", r"\programdata\microsoft"];

/// Restore additionally refuses install roots on any drive: restore targets
/// are user-writable locations; app reinstall owns these trees.
const RESTORE_EXTRA_SUFFIXES: [&str; 2] = [r"\program files", r"\program files (x86)"];

/// Unified filesystem safety gate (scanner + executor).
/// Rejects protected prefixes, drive roots (`C:` / `C:\`), and shallow paths.
/// Prefixes come from environment (SystemRoot / ProgramData / ProgramFiles…) with `c:\` fallbacks.
/// Non-UTF-8 paths fail closed (no lossy conversion into the comparison).
pub fn is_safe_fs(p: &std::path::Path) -> bool {
    let Some(s) = path_utf8_lower(p) else {
        return false;
    };
    // extended-length / 8.3 shapes must not slip past prefix matching.
    if is_abnormal_path_shape(&s) {
        return false;
    }
    let trimmed = s.trim_end_matches('\\');
    // Drive root: "c:" or "c:\"
    if trimmed.len() == 2 && trimmed.ends_with(':') {
        return false;
    }
    // reject path traversal segments before any prefix comparison.
    if trimmed.split('\\').any(|seg| seg == ".." || seg == ".") {
        return false;
    }
    // absolute drive path only — no relative paths, no UNC/device shares, and
    // no drive-relative `\foo` forms (RootDir counts as has_root but resolves
    // against the process's current drive, the same rule the restore gate
    // enforces).
    if !p.has_root() || trimmed.starts_with('\\') {
        return false;
    }
    //exact Common Files roots are never deletable (vendor subpaths via policy association).
    if crate::shared::is_common_files_root(trimmed) {
        return false;
    }
    // Shallow: must be at least `drive:\dir\file-or-dir` (4 components on Windows).
    let comps = p.components().count();
    if comps < 4 {
        return false;
    }
    // Drive-relative system roots are protected on EVERY drive — `D:\Windows\...`
    // is as dangerous as `C:\Windows\...` (same table the restore gate uses).
    let after_drive = trimmed
        .split_once(':')
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    for pref in PROTECTED_AFTER_DRIVE_SUFFIXES {
        if after_drive == pref || after_drive.starts_with(&format!("{pref}\\")) {
            return false;
        }
    }
    let protected = protected_fs_prefixes();
    !protected
        .iter()
        .any(|pref| s == *pref || s.starts_with(&format!("{pref}\\")))
}

/// Lowercased, per-segment Win32-normalized form of a path string, or `None` when
/// the path cannot be named (fail-closed).
///
/// Delegates to `fsutil::path_key`, which is the same function the allow-lists and
/// the PATH-entry comparison now use. This module was the only one of the four
/// normalizers that already stripped per-segment trailing dots and spaces, so the
/// red lines here and the allow-list keys elsewhere could disagree about what a
/// path was; one implementation removes that possibility. `.` / `..` segments are
/// preserved so traversal rejection still works.
fn path_utf8_lower(p: &std::path::Path) -> Option<String> {
    crate::fsutil::path_key(p)
}

fn env_dir_lower(name: &str) -> Option<String> {
    std::env::var_os(name).map(|v| {
        std::path::PathBuf::from(v)
            .to_string_lossy()
            .replace('/', "\\")
            .to_lowercase()
            .trim_end_matches('\\')
            .to_string()
    })
}

/// Protected FS prefixes: hardcoded C-drive defaults + live environment roots.
pub fn protected_fs_prefixes() -> Vec<String> {
    let mut out = vec![
        r"c:\windows".to_string(),
        r"c:\windows.old".to_string(),
        r"c:\programdata\microsoft".to_string(),
        r"c:\program files\windowsapps".to_string(),
        //protect Microsoft Shared subtree; Common Files vendor subpaths need association (policy).
        r"c:\program files\common files\microsoft shared".to_string(),
        r"c:\program files (x86)\common files\microsoft shared".to_string(),
        r"c:\users\default".to_string(),
        r"c:\users\public\documents".to_string(),
        r"c:\users\public\desktop".to_string(),
        r"c:\users\public\downloads".to_string(),
    ];
    if let Some(root) = env_dir_lower("SystemRoot") {
        out.push(root.clone());
        out.push(format!("{root}.old"));
    }
    if let Some(pd) = env_dir_lower("ProgramData") {
        out.push(format!(r"{pd}\microsoft"));
    }
    if let Some(pf) = env_dir_lower("ProgramFiles") {
        out.push(format!(r"{pf}\windowsapps"));
        out.push(format!(r"{pf}\common files\microsoft shared"));
    }
    if let Some(pf86) = env_dir_lower("ProgramFiles(x86)") {
        out.push(format!(r"{pf86}\common files\microsoft shared"));
    }
    if let Some(sd) = std::env::var_os("SystemDrive") {
        let sd = sd.to_string_lossy().replace('/', "\\").to_lowercase();
        let sd = sd.trim_end_matches('\\').to_string();
        if sd.len() >= 2 {
            out.push(format!(r"{sd}\users\default"));
            out.push(format!(r"{sd}\users\public\documents"));
            out.push(format!(r"{sd}\users\public\desktop"));
            out.push(format!(r"{sd}\users\public\downloads"));
        }
    }
    out
}

/// 8.3 short-name segment (`NAME~DIGITS` / `NAME~DIGITS.EXT`), 1–8 alnum + 1–8 digits.
fn is_83_short_segment(seg: &str) -> bool {
    let low = seg.to_ascii_lowercase();
    let base = low.split('.').next().unwrap_or(low.as_str());
    let Some((name, num)) = base.split_once('~') else {
        return false;
    };
    if name.is_empty() || name.len() > 8 || !name.chars().all(|c| c.is_ascii_alphanumeric()) {
        return false;
    }
    !num.is_empty() && num.len() <= 8 && num.chars().all(|c| c.is_ascii_digit())
}

/// True when the path uses an abnormal Windows shape that can bypass prefix/segment matching:
/// extended-length / device prefixes (`\\?\`, `\\.\`) or any non-profile 8.3 short segment
/// (`WINDOWS~1`, `PROGRA~3`, `COMMON~1`, …). Profile short names (`Users\RUNNER~1\…`) stay legal.
pub fn is_abnormal_path_shape(p: &str) -> bool {
    let s = p.replace('/', "\\");
    if s.contains("\\\\?\\") || s.contains("\\\\.\\") {
        return true;
    }
    let segs: Vec<&str> = s.split('\\').collect();
    for (i, seg) in segs.iter().enumerate() {
        if !is_83_short_segment(seg) {
            continue;
        }
        // Users\<short>\… is a legitimate profile home (CI `RUNNER~1`).
        if i > 0 && segs[i - 1].eq_ignore_ascii_case("users") {
            continue;
        }
        return true;
    }
    false
}

/// Delete-grade gate on top of [`is_safe_fs`]: also rejects the user-data and sync-conflict red
/// lines. Scanner proposal filtering keeps using [`is_safe_fs`] so those items are still surfaced
/// (flagged `user_data`) for the "why we kept this" explanation instead of vanishing. Any code that
/// is about to *remove* something must call this instead of [`is_safe_fs`].
pub fn is_safe_fs_for_delete(p: &std::path::Path) -> bool {
    let Some(s) = p.to_str() else {
        return false;
    };
    is_safe_fs(p)
        && !is_user_data_path(s)
        && !looks_like_sync_conflict(s)
        && !crate::yarn_classic::state_parent()
            .is_some_and(|parent| crate::yarn_classic::is_state_path(p, parent, true))
}

/// Restore target gate: write-back must not hit library roots, sync-conflict trees, or
/// protected system prefixes. Unlike delete, 8.3 profile names (`Users\RUNNER~1\…`) are
/// legitimate restore destinations ( + CI temp homes).
pub fn is_safe_restore_target(p: &std::path::Path) -> bool {
    p.to_str().is_some_and(|s| !is_user_data_path(s)) && is_safe_restore_parent(p)
}

/// Check the existing container separately from the actual destination.
/// A sealed child may be put back inside a library, never over the library.
pub(crate) fn is_safe_restore_parent(p: &std::path::Path) -> bool {
    let Some(s) = p.to_str().map(|s| s.to_string()) else {
        // Non-UTF-8 destinations never restore (no lossy compare).
        return false;
    };
    if s.trim().is_empty() {
        return false;
    }
    if looks_like_sync_conflict(&s) {
        return false;
    }
    // Same fail-closed shape gate as delete (8.3 short names / extended prefixes).
    // Profile short homes (`Users\RUNNER~1\…`) remain legal via `is_abnormal_path_shape`.
    if is_abnormal_path_shape(&s) {
        return false;
    }
    let low = s.replace('/', "\\").to_lowercase();
    // Reject traversal segments on the raw path first — trailing-dot strip
    // below would turn `..` into an empty segment and hide it.
    if low.split('\\').any(|seg| seg == ".." || seg == ".") {
        return false;
    }
    // Win32 strips per-segment trailing dots/spaces when resolving paths —
    // compare on the normalized form so `C:\Windows.` cannot slip past the
    // protected roots (same normalization the delete side uses).
    let normalized: String = low
        .split('\\')
        .map(|seg| seg.trim_end_matches(['.', ' ']))
        .collect::<Vec<_>>()
        .join("\\");
    let trimmed = normalized.trim_end_matches('\\');
    if trimmed.split('\\').any(|seg| seg == ".." || seg == ".") {
        return false;
    }
    // absolute drive paths only — no relative targets, no UNC,
    // not even drive-relative backslash-led forms (`\srv`, same rule as
    // the delete gate enforces via `is_safe_fs`).
    if !p.has_root() || trimmed.starts_with('\\') {
        return false;
    }
    // Reuse delete-adjacent system roots without the 8.3 ban.
    if trimmed.len() == 2 && trimmed.ends_with(':') {
        return false;
    }
    // match system roots on the normalized path (drive + suffix).
    // A bare `\windows` prefix never matches `c:\windows\...` — strip the drive first.
    let after_drive = trimmed
        .split_once(':')
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    for pref in PROTECTED_AFTER_DRIVE_SUFFIXES
        .iter()
        .chain(RESTORE_EXTRA_SUFFIXES.iter())
        .copied()
    {
        if after_drive == pref || after_drive.starts_with(&format!("{pref}\\")) {
            return false;
        }
    }
    // Env-specific protected roots (SystemRoot on D:, ProgramData, …).
    for pref in protected_fs_prefixes() {
        if trimmed == pref || trimmed.starts_with(&format!("{pref}\\")) {
            return false;
        }
    }
    // Never write into Startup (persistence). Library *subpaths* stay restorable —
    // path_map is the server-side record of where the file came from (roots already blocked).
    !(trimmed.contains("\\start menu\\programs\\startup")
        || trimmed.contains("\\microsoft\\windows\\start menu\\programs\\startup"))
}

/// Lowercased, per-segment Win32-normalized form of a path string: trailing
/// dots/spaces are stripped from every segment (the OS does this when
/// resolving) so `C:\Users\a\Documents.` cannot slip past a segment-name
/// red line. `.` / `..` segments are kept for traversal checks.
fn normalize_path_segments(p: &str) -> String {
    let s = p.replace('/', "\\").to_lowercase();
    let trimmed = s.trim_end_matches('\\');
    trimmed
        .split('\\')
        .map(|seg| {
            if seg == "." || seg == ".." {
                seg
            } else {
                seg.trim_end_matches(['.', ' '])
            }
        })
        .collect::<Vec<_>>()
        .join("\\")
}

#[cfg(test)]
thread_local! {
    static TEST_LIBRARIES: std::cell::RefCell<Option<Vec<std::path::PathBuf>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn test_library_paths() -> Option<Vec<std::path::PathBuf>> {
    TEST_LIBRARIES.with_borrow(Clone::clone)
}

#[cfg(test)]
pub(crate) fn replace_test_libraries(paths: Vec<std::path::PathBuf>) {
    TEST_LIBRARIES.with(|slot| slot.replace(Some(paths)));
    #[cfg(windows)]
    crate::regops::InstallationWatch::notify_test_libraries();
}

#[cfg(test)]
pub(crate) fn with_test_libraries<T>(paths: Vec<std::path::PathBuf>, f: impl FnOnce() -> T) -> T {
    struct Reset(Option<Vec<std::path::PathBuf>>);
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_LIBRARIES.with(|slot| slot.replace(self.0.take()));
            #[cfg(windows)]
            libraries::reset_test_settings();
        }
    }
    #[cfg(windows)]
    libraries::reset_test_settings();
    let _reset = Reset(TEST_LIBRARIES.with(|slot| slot.replace(Some(paths))));
    f()
}

/// Red line: the user's library **roots** (Documents/Downloads/…) and sync-conflict trees.
/// Never delete these. Subfolders under a library (e.g. `Documents\<App>`, updater caches)
/// are **not** red-lined — they may be cleaned when associated. See [`is_user_library_path`].
pub fn is_user_data_path(p: &str) -> bool {
    #[cfg(windows)]
    if libraries::includes_root(p) {
        return true;
    }
    is_profile_library_root(p)
}

pub(crate) fn is_profile_library_root(p: &str) -> bool {
    // Library-root red line is based on segment names. Abnormal `\\?\` / 8.3 shapes are
    // rejected by `is_safe_fs` for deletes; they must not mark every `Users\RUNNER~1\…`
    // as user_data or restores into CI/profile temp homes become impossible.
    // Segments are Win32-normalized (trailing dots/spaces) before matching.
    profile_library_key(&normalize_path_segments(p))
}

fn profile_library_key(trimmed: &str) -> bool {
    // Exact profile / public library roots (last path segment match).
    const SEGMENTS: &[&str] = &[
        "documents",
        "my documents",
        "desktop",
        "downloads",
        "pictures",
        "videos",
        "music",
        "onedrive",
    ];
    let last = trimmed.rsplit('\\').next().unwrap_or("");
    if !SEGMENTS.contains(&last) {
        return false;
    }
    // This fallback recognizes the standard profile layout when the shell
    // location is unavailable. A leaf anywhere below a profile can also be
    // an ordinary package, command, or backup file. Redirected locations
    // are checked separately using their resolved path and object identity.
    let mut parts = trimmed.rsplit('\\').skip(1);
    let Some(parent) = parts.next() else {
        return false;
    };
    if parent.is_empty() {
        return false;
    }
    let level = parts.next();
    matches!(level, Some("users" | "user"))
        || ((parent == "onedrive" || parent.starts_with("onedrive - "))
            && level.is_some_and(|name| !name.is_empty())
            && matches!(parts.next(), Some("users" | "user")))
}

/// Path sits **under** a user library folder but is not the root itself. Cleanable when
/// associated; never default-selected (may hold saves / personal files).
pub fn is_user_library_path(p: &str) -> bool {
    user_path_flags(p).1
}

/// Compute (protected root or ancestor, library descendant) from one
/// observation. A root takes precedence over membership in another library.
pub(crate) fn user_path_flags(p: &str) -> (bool, bool) {
    #[cfg(windows)]
    let (root, under) = libraries::classify(p);
    #[cfg(not(windows))]
    let (root, under) = (false, false);
    let low = normalize_path_segments(p);
    if root || profile_library_key(&low) {
        return (true, false);
    }
    // Compare each parent with the same normalized profile layout as a
    // root. An unrelated intermediate segment named Music is not a library.
    (
        false,
        under
            || low
                .match_indices('\\')
                .any(|(i, _)| profile_library_key(&low[..i])),
    )
}

/// Sync-conflict style folders often hold real user files.
/// segment-aware — a bare `conflict` substring (`MyConflictApp`) must not match.
pub fn looks_like_sync_conflict(p: &str) -> bool {
    let low = normalize_path_segments(p);
    if low.contains("同步冲突") {
        return true;
    }
    for seg in low.split('\\') {
        let s = seg.trim();
        if s.is_empty() {
            continue;
        }
        // Exact conflict folder names.
        if s == "conflict" || s == "conflicts" || s == "sync_conflict" || s == "sync conflict" {
            return true;
        }
        // Known sync-client conflict naming.
        if s.contains("conflicted copy")
            || s.starts_with("sync_conflict")
            || s.starts_with("sync conflict")
        {
            return true;
        }
        // `name - conflict` / `name (conflict…)` / `name_conflict` / `name.conflict`
        if s.ends_with(" - conflict")
            || s.ends_with("_conflict")
            || s.ends_with(".conflict")
            || s.contains(" (conflict")
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    #[test]
    fn native_names_reject_nul_before_policy_and_wide_conversion() {
        use super::*;
        let run = r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
        for name in ["\0Vendor", "Vendor\0Tail", "Vendor\0"] {
            assert!(allow_manage_service_write(name).is_err());
            assert!(allow_reg_value_write(run, Some(name)).is_err());
            assert!(is_safe_to_delete_registry(&format!("{run}|{name}")).is_err());
            assert!(allow_manage_reg_write(&format!("{run}\0{name}"), false).is_err());
            assert!(crate::fsutil::validate_native_name(name).is_err());
            #[cfg(windows)]
            assert!(crate::fsutil::to_wide_name(name).is_err());
        }
        assert!(allow_manage_service_write("VendorHelper").is_ok());
        assert!(allow_reg_value_write(run, Some("VendorHelper")).is_ok());
        #[cfg(windows)]
        assert_eq!(
            crate::fsutil::to_wide_name("厂商").unwrap(),
            "厂商"
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn startup_write_policy_accepts_both_registry_views() {
        for alias in ["HKLM64", "HKLM32", "HKCU"] {
            for leaf in ["Run", "RunOnce"] {
                let key = format!(r"{alias}\SOFTWARE\Microsoft\Windows\CurrentVersion\{leaf}");
                assert!(crate::policy::allow_manage_reg_write(&key, false).is_ok());
                assert!(super::allow_reg_value_write(&key, Some("Vendor")).is_ok());
                assert!(
                    crate::policy::allow_manage_reg_write(&format!("{key}Extra"), false).is_err()
                );
            }
        }
    }

    #[test]
    fn protected_service_families_are_symmetric() {
        let spy = crate::test_support::native_commands::Spy::new();
        for name in [
            "MicrosoftEdgeUpdate",
            "MS Example",
            "MSMQ",
            "MSSQLSERVER",
            "MSDTC",
            "MSPQ",
            "MSTEE",
            "W32Time",
            "UsoSvc",
            "WaaSMedicSvc",
            "DoSvc",
            "sppsvc",
            "WinRM",
            "LSM",
            "lsm",
        ] {
            assert!(super::is_protected_service_name(name));
            assert!(super::allow_manage_service_write(name).is_err());
            let key = format!(r"HKLM64\SYSTEM\CurrentControlSet\Services\{name}");
            assert!(super::is_safe_to_delete_registry(&key).is_err());
            assert!(super::allow_reg_value_write(&key, Some("Start")).is_err());
            let deleted = crate::regops::sc_delete_service(name);
            assert!(
                spy.calls().is_empty(),
                "protected service reached native commands: {name}"
            );
            assert!(!deleted);
            let running = crate::regops::sc_set_service_running(name, false);
            assert!(
                spy.calls().is_empty(),
                "protected service state reached native commands: {name}"
            );
            assert!(running.is_err());
        }
        assert!(super::allow_manage_service_write("VendorService").is_ok());
        assert!(
            spy.calls().is_empty(),
            "protected services reached native commands"
        );
    }
    use super::*;
    use std::path::Path;

    /// registry value primitives may only write inside the allowlist.
    #[test]
    fn reg_value_write_allowlist() {
        // Allowed shapes.
        assert!(allow_reg_value_write(
            r"HKLM64\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\App",
            None
        )
        .is_ok());
        assert!(
            allow_reg_value_write(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", None)
                .is_ok()
        );
        assert!(allow_reg_value_write(
            r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder",
            Some("DemoApp.exe"),
        )
        .is_ok());
        assert!(allow_reg_value_write(
            r"HKLM64\SYSTEM\CurrentControlSet\Services\VendorSvc",
            Some("Start")
        )
        .is_ok());
        // Services accept ONLY the Start value — anything else (or unknown)
        // must be refused, a planted ServiceDll must not be overwritable.
        assert!(allow_reg_value_write(
            r"HKLM64\SYSTEM\CurrentControlSet\Services\VendorSvc",
            Some("ServiceDll")
        )
        .is_err());
        assert!(
            allow_reg_value_write(r"HKLM64\SYSTEM\CurrentControlSet\Services\VendorSvc", None)
                .is_err()
        );
        // Everything else is refused — even plausible-but-unlisted keys.
        assert!(allow_reg_value_write(r"HKCU\Software\Vendor\Config", Some("x")).is_err());
        assert!(allow_reg_value_write(
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\App Paths\evil.exe",
            None
        )
        .is_err());
        assert!(allow_reg_value_write(r"HKCU\Environment", None).is_err());
        assert!(
            allow_reg_value_write(r"HKLM64\SYSTEM\CurrentControlSet\Services", Some("Start"))
                .is_err()
        );
        assert!(allow_reg_value_write(r"HKCU\Software\Classes\*\shell\OtherTool", None).is_err());
        assert!(allow_reg_value_write("", Some("x")).is_err());
    }

    /// System roots are protected on EVERY drive on the delete side too,
    /// matching the restore gate: `D:\Windows\...` must not become deletable
    /// just because the env-derived roots are C:-anchored. Install roots on
    /// secondary drives remain legitimate cleanup targets.
    #[test]
    fn delete_gate_protects_system_roots_on_any_drive() {
        assert!(!is_safe_fs(Path::new(r"D:\Windows\Temp\x.dll")));
        assert!(!is_safe_fs(Path::new(r"E:\Windows.old\Users\a\f.txt")));
        assert!(!is_safe_fs(Path::new(r"D:\ProgramData\Microsoft\Crypto\x")));
        assert!(is_safe_fs(Path::new(r"D:\Program Files\MyApp")));
        assert!(is_safe_fs(Path::new(r"C:\Program Files\MyApp")));
    }

    /// Protected roots accept value deletes only when the key part is judged.
    /// `HKLM\SYSTEM|X` must fail the prefix gate the same way `HKLM\SYSTEM` does.
    #[test]
    fn reg_delete_gate_blocks_protected_root_value_shapes() {
        for path in [
            r"HKLM\SYSTEM|X",
            r"HKLM\SYSTEM|MachineGuid",
            r"HKLM\SECURITY|X",
            r"HKLM\SAM|X",
            r"HKLM\HARDWARE|X",
            r"HKLM\SOFTWARE\Microsoft\Cryptography|MachineGuid",
            r"HKLM\SOFTWARE\Microsoft\Windows|X",
            r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion|X",
            r"HKCU\SOFTWARE\Microsoft\Windows|X",
            r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion|X",
        ] {
            assert!(
                is_safe_to_delete_registry(path).is_err(),
                "protected root value must be refused: {path}"
            );
        }
        // Uninstall product values remain legal (existing contract).
        assert!(is_safe_to_delete_registry(
            r"HKLM64\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{ABC}|QuietUninstallString"
        )
        .is_ok());
    }

    /// Intrinsic write allowlist must refuse critical services even when a
    /// future caller skips `allow_manage_service_write`.
    #[test]
    fn reg_value_write_blocks_critical_services() {
        for key in [
            r"HKLM64\SYSTEM\CurrentControlSet\Services\WinDefend",
            r"HKLM\SYSTEM\CurrentControlSet\Services\Winmgmt",
            r"HKLM\SYSTEM\CurrentControlSet\Services\DcomLaunch",
            r"HKLM\SYSTEM\CurrentControlSet\Services\TrustedInstaller",
            r"HKLM\SYSTEM\CurrentControlSet\Services\MicrosoftEdgeUpdate",
        ] {
            assert!(
                allow_reg_value_write(key, Some("Start")).is_err(),
                "critical/Microsoft service write must be refused: {key}"
            );
        }
        // Non-critical vendor service still allowed.
        assert!(allow_reg_value_write(
            r"HKLM64\SYSTEM\CurrentControlSet\Services\VendorSvc",
            Some("Start")
        )
        .is_ok());
    }

    /// Value-shaped `Services|value` paths must not bypass the critical list.
    #[test]
    fn reg_delete_gate_blocks_service_value_shape() {
        let err =
            is_safe_to_delete_registry(r"HKLM\SYSTEM\CurrentControlSet\Services\WinDefend|Start")
                .unwrap_err();
        assert!(err.contains("critical system service protected"), "{err}");
        assert!(is_safe_to_delete_registry(
            r"HKLM\SYSTEM\CurrentControlSet\Services\VendorSvc|Start"
        )
        .is_ok());
        // Empty service name in the value shape must not pass either — with
        // trailing-separator normalization this lands on the services-root
        // refusal (`Services\` == the root itself).
        let empty_name =
            is_safe_to_delete_registry(r"HKLM\SYSTEM\CurrentControlSet\Services\|Start")
                .unwrap_err();
        assert!(
            empty_name.contains("services root protected")
                || empty_name.contains("service key name must not be empty"),
            "{empty_name}"
        );
    }

    /// Restore-target gate must judge the Win32-normalized path (trailing
    /// dots/spaces per segment are stripped by the OS when resolving).
    #[test]
    fn restore_target_blocks_trailing_dot_shapes() {
        assert!(!is_safe_restore_target(Path::new(r"C:\Windows.\evil.dll")));
        assert!(!is_safe_restore_target(Path::new(
            r"C:\Program Files.\evil.exe"
        )));
        assert!(!is_safe_restore_target(Path::new(r"C:\Windows. \evil.dll")));
        // Ordinary dotted names keep restoring fine.
        assert!(is_safe_restore_target(Path::new(
            r"C:\Users\testuser\AppData\Local\App\v1.2\file.dll"
        )));
    }

    #[test]
    fn fs_rejects_drive_root() {
        assert!(!is_safe_fs(Path::new(r"C:\")));
        assert!(!is_safe_fs(Path::new("C:")));
        assert!(!is_safe_fs(Path::new(r"D:\")));
    }

    #[test]
    fn fs_rejects_shallow() {
        assert!(!is_safe_fs(Path::new(r"C:\foo")));
    }

    #[test]
    fn fs_rejects_protected() {
        assert!(!is_safe_fs(Path::new(r"C:\Windows\System32")));
        assert!(!is_safe_fs(Path::new(r"c:\programdata\microsoft\x")));
    }

    #[test]
    fn fs_env_prefixes_include_system_root() {
        let prefixes = protected_fs_prefixes();
        assert!(prefixes.iter().any(|p| p.contains("windows")));
        // SystemRoot on this machine (usually C:\Windows) must be present when env is set.
        if let Ok(sr) = std::env::var("SystemRoot") {
            let low = sr
                .replace('/', "\\")
                .to_lowercase()
                .trim_end_matches('\\')
                .to_string();
            assert!(
                prefixes.iter().any(|p| p == &low
                    || p.starts_with(&format!("{low}\\"))
                    || p == &format!("{low}.old")
                    || low.starts_with(&format!("{p}\\"))
                    || p.starts_with(&low)),
                "SystemRoot {low} not reflected in {prefixes:?}"
            );
            // Deep path under SystemRoot is rejected.
            let deep_s = format!(r"{sr}\System32\drivers\etc");
            let deep = Path::new(&deep_s);
            if deep.components().count() >= 4 {
                assert!(
                    !is_safe_fs(deep),
                    "SystemRoot subtree must be protected: {deep:?}"
                );
            }
        }
    }

    #[test]
    fn fs_rejects_path_traversal() {
        assert!(!is_safe_fs(Path::new(
            r"C:\Program Files\DemoApp\..\..\..\Windows\System32\x"
        )));
        assert!(!is_safe_fs(Path::new(r"C:\Users\a\Documents\..\Windows")));
    }

    #[test]
    fn fs_allows_normal_install() {
        assert!(is_safe_fs(Path::new(r"C:\Program Files\MyApp")));
        assert!(is_safe_fs(Path::new(r"D:\Games\SomeGame")));
    }

    #[test]
    fn library_descendants_use_the_same_profile_boundaries_as_their_roots() {
        let tmp = crate::test_support::TempDir::new("library-descendants");
        let library = tmp.subdir("My files");
        let editor = tmp.subdir("My files/Editor");
        let sibling = tmp.subdir("My files copy/Editor");
        super::with_test_libraries(vec![library], || {
            for path in [
                r"C:\Users\ExampleUser\Music\Studio",
                r"C:\Users\ExampleUser\OneDrive - Work\Documents\Studio",
                r"C:\Users\Public\Downloads\Editor",
                editor.to_str().unwrap(),
            ] {
                assert!(super::is_user_library_path(path), "{path}");
            }
            for path in [
                r"C:\Users\ExampleUser\AppData\Local\Vendor\Music\Studio",
                r"C:\Users\ExampleUser\AppData\Roaming\Desktop\MyApp",
                r"C:\Users\ExampleUser\AppData\Local\Vendor\Audio\Studio",
                sibling.to_str().unwrap(),
            ] {
                assert!(!super::is_user_library_path(path), "{path}");
            }
        });
    }

    #[test]
    fn user_data_exact_profile_roots_flagged() {
        // Red line = library roots only (last segment + Users prefix).
        for p in [
            r"C:\Users\a\Documents",
            r"C:\Users\a\Documents\",
            r"c:\users\a\desktop",
            r"C:\Users\a\Downloads",
            r"C:\Users\Public\Documents",
            r"C:\Users\Public\Downloads",
            r"D:\Users\b\Pictures",
        ] {
            assert!(is_user_data_path(p), "expected user_data for {p}");
        }
        // Library subpaths are cleanable when associated (not the red line).
        assert!(!is_user_data_path(
            r"C:\Users\a\Documents\App\Config\file.txt"
        ));
        assert!(is_user_library_path(
            r"C:\Users\a\Documents\App\Config\file.txt"
        ));
        assert!(!is_user_data_path(r"C:\Users\a\Downloads\x.msi"));
        // AppData / updater caches are ordinary leftovers.
        assert!(!is_user_data_path(
            r"C:\Users\a\AppData\Local\Acme\updater\pkg.exe"
        ));
        assert!(!is_user_library_path(
            r"C:\Users\a\AppData\Local\Acme\updater\pkg.exe"
        ));
        assert!(!is_user_data_path(r"C:\Program Files\MyApp"));
    }

    #[test]
    fn fs_rejects_common_files_and_public_roots() {
        assert!(!is_safe_fs(Path::new(r"C:\Program Files\Common Files")));
        assert!(!is_safe_fs(Path::new(
            r"C:\Program Files (x86)\Common Files"
        )));
        assert!(!is_safe_fs(Path::new(r"C:\Users\Public\Documents")));
        //Microsoft Shared subtree still protected; bare vendor CF dir is not FS-protected.
        assert!(!is_safe_fs(Path::new(
            r"C:\Program Files\Common Files\Microsoft Shared\X"
        )));
        assert!(is_safe_fs(Path::new(
            r"C:\Program Files\Common Files\Acme\Component"
        )));
    }

    #[test]
    fn delete_gate_adds_user_data_red_lines_to_shape_gate() {
        // Library roots and sync-conflict trees: shape gate still surfaces them for
        // the kept-list explanation, but the delete-grade gate must reject them.
        for p in [
            r"C:\Users\a\Documents",
            r"C:\Users\a\Documents\坚果云同步冲突\x",
        ] {
            assert!(
                is_safe_fs(Path::new(p)),
                "shape gate should still propose {p} for the kept-list explanation"
            );
            assert!(
                !is_safe_fs_for_delete(Path::new(p)),
                "delete gate must reject {p}"
            );
        }
        // Library subpaths and updater caches are cleanable when associated.
        assert!(is_safe_fs_for_delete(Path::new(
            r"C:\Users\a\Documents\App\Config"
        )));
        assert!(is_safe_fs_for_delete(Path::new(
            r"C:\Users\a\Downloads\setup.msi"
        )));
        assert!(is_safe_fs_for_delete(Path::new(
            r"C:\Users\a\AppData\Local\Acme\updater\pkg.exe"
        )));
        assert!(is_safe_fs_for_delete(Path::new(r"C:\Program Files\MyApp")));
        assert!(is_safe_fs_for_delete(Path::new(
            r"C:\Users\a\AppData\Roaming\MyApp"
        )));
    }

    #[test]
    fn uninstall_product_key_ok() {
        assert!(is_safe_to_delete_registry(
            r"HKLM64\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{ABC}"
        )
        .is_ok());
    }

    #[test]
    fn uninstall_root_blocked() {
        assert!(is_safe_to_delete_registry(
            r"HKLM64\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"
        )
        .is_err());
    }

    #[test]
    fn critical_service_blocked() {
        assert!(
            is_safe_to_delete_registry(r"HKLM64\SYSTEM\CurrentControlSet\Services\Winmgmt")
                .is_err()
        );
    }

    #[test]
    fn critical_service_names_include_security_stack() {
        assert!(is_critical_service("WinDefend"));
        assert!(is_critical_service("windefend"));
        assert!(is_critical_service("DcomLaunch"));
        assert!(is_critical_service("Appinfo"));
        assert!(is_critical_service("Power"));
        assert!(!is_critical_service("DemoVendorHelper"));
        assert!(
            is_safe_to_delete_registry(r"HKLM64\SYSTEM\CurrentControlSet\Services\WinDefend")
                .is_err()
        );
    }

    #[test]
    fn startup_approved_key_whitelist() {
        assert!(is_allowed_startup_approved_key(
            r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\PackagedStartup"
        ));
        assert!(is_allowed_startup_approved_key(
            r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"
        ));
        assert!(!is_allowed_startup_approved_key(
            r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Run"
        ));
        assert!(!is_allowed_startup_approved_key(
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\App Paths\evil.exe"
        ));
    }

    #[test]
    fn manage_policy_helpers() {
        assert!(allow_manage_service_write("WinDefend").is_err());
        assert!(allow_manage_service_write("DemoVendorHelper").is_ok());
        // Microsoft-prefixed services are write-protected even if not critical.
        assert!(allow_manage_service_write("MicrosoftEdgeUpdate").is_err());
        assert!(allow_manage_service_write("microsoft some svc").is_err());
        assert!(allow_manage_reg_write(r"HKLM\SOFTWARE\Evil\Config", false).is_err());
        assert!(allow_manage_reg_write(
            r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\PackagedStartup",
            true
        )
        .is_ok());
        assert!(allow_manage_reg_write(
            r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Run",
            false
        )
        .is_ok());
    }

    #[test]
    fn run_key_whitelist() {
        assert!(is_allowed_run_key(
            r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Run"
        ));
        assert!(is_allowed_run_key(
            r"HKLM64\SOFTWARE\Microsoft\Windows\CurrentVersion\Run"
        ));
        assert!(!is_allowed_run_key(
            r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders"
        ));
        assert!(!is_allowed_run_key(r"HKLM\SOFTWARE\EvilCorp\Config"));
    }

    #[test]
    fn vendor_service_ok() {
        assert!(is_safe_to_delete_registry(
            r"HKLM64\SYSTEM\CurrentControlSet\Services\DemoVendorHelper"
        )
        .is_ok());
    }

    #[test]
    fn microsoft_task_blocked() {
        assert!(is_safe_to_delete_registry(
            r"HKLM64\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Schedule\TaskCache\Tree\Microsoft"
        )
        .is_err());
    }

    #[test]
    fn vendor_task_ok() {
        assert!(is_safe_to_delete_registry(
            r"HKLM64\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Schedule\TaskCache\Tree\DemoVendor"
        )
        .is_ok());
    }

    #[test]
    fn whole_vendor_roots_are_never_delete_targets() {
        for key in [
            r"HKLM\SOFTWARE\Microsoft",
            r"HKLM\SOFTWARE\Adobe",
            r"HKCU\SOFTWARE\Google",
            r"HKLM64\SOFTWARE\NVIDIA",
        ] {
            assert!(
                is_safe_to_delete_registry(key).is_err(),
                "{key} must not authorize deleting a shared vendor tree"
            );
        }
        // A concrete product under the vendor root remains eligible.
        assert!(is_safe_to_delete_registry(r"HKLM\SOFTWARE\Microsoft\Edge").is_ok());
    }

    #[test]
    fn run_root_blocked_value_ok() {
        let root = r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
        assert!(is_safe_to_delete_registry(root).is_err());
        assert!(is_safe_to_delete_registry(&format!("{root}|DemoApp")).is_ok());
        // empty value name must not authorize deleting the whole key.
        assert!(is_safe_to_delete_registry(&format!("{root}|")).is_err());
        assert!(is_safe_to_delete_registry(&format!("{root}| ")).is_err());
        let run_root = r"HKCU\SOFTWARE\MICROSOFT\WINDOWS\CURRENTVERSION\RUN";
        assert!(is_safe_to_delete_registry(&format!("{run_root}|Demo")).is_ok());
        assert!(is_safe_to_delete_registry(&format!("{run_root}|")).is_err());
    }

    #[test]
    fn hklm32_normalize_matches_64() {
        assert!(is_safe_to_delete_registry(
            r"HKLM32\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{ABC}"
        )
        .is_ok());
    }

    #[test]
    fn user_data_paths_flagged() {
        assert!(super::is_user_data_path(r"C:\Users\a\Documents"));
        assert!(super::is_user_data_path(r"C:\Users\a\Downloads"));
        assert!(!super::is_user_data_path(
            r"C:\Users\a\Documents\App\file.txt"
        ));
        assert!(super::is_user_library_path(
            r"C:\Users\a\Documents\App\file.txt"
        ));
        assert!(!super::is_user_data_path(r"C:\Users\a\Downloads\x.msi"));
        assert!(super::is_user_library_path(r"C:\Users\a\Downloads\x.msi"));
        assert!(!super::is_user_data_path(r"C:\Program Files\App\bin.exe"));
    }

    /// Win32 strips per-segment trailing dots/spaces when resolving —
    /// the red-line comparisons must judge the normalized segments, not raw ones.
    #[test]
    fn user_data_red_line_survives_trailing_dot_segments() {
        assert!(super::is_user_data_path(r"C:\Users\a\Documents."));
        assert!(super::is_user_data_path(r"C:\Users\a\Documents. "));
        assert!(super::is_user_data_path(r"C:\Users.\a\Documents."));
        assert!(super::is_user_library_path(
            r"C:\Users\a\Documents.\App\saves.db"
        ));
        // Red line still must not fire outside a Users-style prefix.
        assert!(!super::is_user_data_path(
            r"C:\Program Files\App\Documents."
        ));
        assert!(super::looks_like_sync_conflict(
            r"C:\Users\a\Documents\conflict."
        ));
        assert!(super::looks_like_sync_conflict(
            r"C:\Users\a\Documents\MyApp - conflict."
        ));
        assert!(super::looks_like_sync_conflict(
            r"C:\Users\a\Documents\report (conflicted copy 2024). docx."
        ));
    }

    #[test]
    fn sync_conflict_flagged() {
        assert!(super::looks_like_sync_conflict(
            r"C:\Users\a\Documents\坚果云同步冲突"
        ));
        assert!(!super::looks_like_sync_conflict(r"C:\ProgramData\App"));
        // bare `conflict` substring must not match ordinary product names.
        assert!(!super::looks_like_sync_conflict(
            r"C:\Program Files\MyConflictApp"
        ));
        assert!(!super::looks_like_sync_conflict(
            r"C:\Program Files\ConflictResolution\bin"
        ));
        assert!(super::looks_like_sync_conflict(
            r"C:\Users\a\Documents\conflict\save.dat"
        ));
        assert!(super::looks_like_sync_conflict(
            r"C:\Users\a\Documents\report (conflicted copy 2024).docx"
        ));
    }

    #[test]
    fn abnormal_path_shape_rejected() {
        // extended-length / 8.3 shapes cannot enter safe / non-user-data results.
        assert!(super::is_abnormal_path_shape(r"\\?\C:\Program Files\App"));
        assert!(super::is_abnormal_path_shape(r"\\.\C:\Program Files\App"));
        assert!(super::is_abnormal_path_shape(r"C:\PROGRA~1\App"));
        assert!(super::is_abnormal_path_shape(
            r"C:\Users\ExampleUser\DOCUME~1"
        ));
        assert!(super::is_abnormal_path_shape(
            r"C:\Users\ExampleUser\DOCUME~1\file.txt"
        ));
        assert!(!super::is_abnormal_path_shape(r"C:\Program Files\App"));
        assert!(!super::is_abnormal_path_shape(
            r"C:\Users\ExampleUser\Documents"
        ));
        // `~` not followed by digits is not an 8.3 shape.
        assert!(!super::is_abnormal_path_shape(r"C:\foo~bar\baz"));
        // Non-profile NAME~digits segments always abnormal (windows~1 / progra~3 / common~1).
        assert!(super::is_abnormal_path_shape(
            r"C:\WINDOWS~1\System32\evil.dll"
        ));
        assert!(super::is_abnormal_path_shape(r"C:\PROGRA~3\Vendor\App"));
        assert!(super::is_abnormal_path_shape(r"C:\PROGRA~1\Common Files\x"));
        assert!(super::is_abnormal_path_shape(
            r"C:\COMMON~1\Microsoft Shared\x"
        ));
        assert!(super::is_abnormal_path_shape(
            r"C:\Users\ExampleUser\DOCUME~1\App"
        ));
        // Profile short home under Users stays legal.
        assert!(!super::is_abnormal_path_shape(
            r"C:\Users\RUNNER~1\Documents\App"
        ));
        assert!(!super::is_abnormal_path_shape(
            r"C:\Users\RUNNER~1\AppData\Local\Acme"
        ));
        assert!(!super::is_safe_fs(Path::new(
            r"C:\WINDOWS~1\System32\evil.dll"
        )));
        assert!(!super::is_safe_restore_target(Path::new(
            r"C:\WINDOWS~1\System32\evil.dll"
        )));
        assert!(!super::is_safe_restore_target(Path::new(
            r"C:\PROGRA~1\App\bin.exe"
        )));
        assert!(super::is_safe_restore_target(Path::new(
            r"C:\Users\RUNNER~1\Documents\App\file.txt"
        )));
        assert!(!super::is_safe_fs(Path::new(
            r"\\?\C:\Windows\System32\evil"
        )));
        assert!(!super::is_safe_fs(Path::new(r"C:\PROGRA~1\App")));
        // An 8.3 spelling alone does not name a profile library. A resolved
        // known folder may still protect it, independently of the shape gate.
        super::with_test_libraries(vec![], || {
            assert!(!super::is_user_data_path(r"C:\Users\ExampleUser\DOCUME~1"));
        });
        #[cfg(windows)]
        {
            let tmp = crate::test_support::TempDir::new("library-short-name");
            let root = tmp.subdir("Documents");
            let alias = crate::fsutil::short_path_form(&root)
                .unwrap_or_else(|| root.to_string_lossy().into_owned());
            super::with_test_libraries(vec![root.clone()], || {
                assert!(super::is_user_data_path(&alias));
                assert!(!super::is_safe_restore_target(Path::new(&alias)));
                assert!(!super::is_safe_fs_for_delete(Path::new(&alias)));
            });
        }
        assert!(!super::is_safe_fs(Path::new(
            r"C:\Users\ExampleUser\DOCUME~1"
        )));
        assert!(super::is_safe_fs(Path::new(
            r"C:\Users\ExampleUser\Documents"
        )));
        assert!(super::is_user_data_path(
            r"\\?\C:\Users\ExampleUser\Documents"
        ));
    }

    /// adversarial: tampered path_map targeting system prefixes must be refused.
    #[test]
    fn adversarial_restore_target_rejects_system_prefixes() {
        use std::path::Path;
        // Drive-prefixed system roots (the old `\\windows` vs `c:\\windows\\...` miss).
        assert!(!super::is_safe_restore_target(Path::new(
            r"C:\Windows\System32\evil.dll"
        )));
        assert!(!super::is_safe_restore_target(Path::new(
            r"C:\Windows\evil.dll"
        )));
        assert!(!super::is_safe_restore_target(Path::new(r"c:\windows")));
        assert!(!super::is_safe_restore_target(Path::new(
            r"D:\Windows\evil.dll"
        )));
        assert!(!super::is_safe_restore_target(Path::new(
            r"C:\Program Files\App\bin.exe"
        )));
        assert!(!super::is_safe_restore_target(Path::new(
            r"C:\Program Files (x86)\App\bin.exe"
        )));
        assert!(!super::is_safe_restore_target(Path::new(
            r"C:\ProgramData\Microsoft\evil.dll"
        )));
        // Case / slash style must not bypass.
        assert!(!super::is_safe_restore_target(Path::new(
            r"c:/windows/system32/evil.dll"
        )));
        // Ordinary app paths remain legitimate restore destinations.
        assert!(super::is_safe_restore_target(Path::new(
            r"C:\Vendor\Tool\file.txt"
        )));
        assert!(super::is_safe_restore_target(Path::new(
            r"D:\Games\Save\slot.dat"
        )));
    }

    /// R1: library *subpaths* are restorable (path_map originals); roots / Startup / sync-conflict stay blocked.
    #[test]
    fn restore_allows_library_subpaths_not_roots() {
        // Backup of `Documents\<App>` must be able to write back.
        assert!(super::is_safe_restore_target(Path::new(
            r"C:\Users\a\Documents\App\Config\file.txt"
        )));
        assert!(super::is_safe_restore_target(Path::new(
            r"C:\Users\a\Documents\MyGame\saves\slot.dat"
        )));
        assert!(super::is_safe_restore_target(Path::new(
            r"C:\Users\a\Downloads\App\pkg.dat"
        )));
        assert!(super::is_safe_restore_target(Path::new(
            r"C:\Users\a\AppData\Local\Acme\data.bin"
        )));
        // Library roots remain red-lined.
        assert!(!super::is_safe_restore_target(Path::new(
            r"C:\Users\a\Documents"
        )));
        assert!(!super::is_safe_restore_target(Path::new(
            r"C:\Users\a\Downloads"
        )));
        assert!(!super::is_safe_restore_target(Path::new(
            r"C:\Users\a\Documents\"
        )));
        // Startup persistence stays blocked.
        assert!(!super::is_safe_restore_target(Path::new(
            r"C:\Users\a\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup\evil.lnk"
        )));
        // Sync-conflict trees stay blocked.
        assert!(!super::is_safe_restore_target(Path::new(
            r"C:\Users\a\Documents\conflict\save.dat"
        )));
    }

    /// N-risk: non-UTF-8 paths fail closed in delete/restore gates (no lossy compare).
    #[test]
    fn non_utf8_paths_fail_closed() {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStringExt;
        // Invalid UTF-16 unit → not valid UTF-8 on the Rust side.
        let wide: Vec<u16> = vec![
            'C' as u16,
            ':' as u16,
            '\\' as u16,
            0xD800,
            '\\' as u16,
            'x' as u16,
        ];
        let os = OsString::from_wide(&wide);
        let p = std::path::Path::new(&os);
        assert!(!super::is_safe_fs(p));
        assert!(!super::is_safe_fs_for_delete(p));
        assert!(!super::is_safe_restore_target(p));
    }

    /// Library-subpath restore requires an out-of-session seal (see path_seal).
    #[test]
    fn restore_target_shape_allows_library_subpath() {
        // Shape gate alone permits it; restore.rs enforces the seal separately.
        assert!(super::is_safe_restore_target(Path::new(
            r"C:\Users\a\Documents\App\file.txt"
        )));
        assert!(super::is_user_library_path(
            r"C:\Users\a\Documents\App\file.txt"
        ));
    }
    /// restore targets must be absolute drive paths — relative and
    /// UNC shapes were previously accepted by the string gate.
    #[test]
    fn restore_target_refuses_relative_and_unc() {
        assert!(!super::is_safe_restore_target(Path::new(
            r"Windows\evil.dll"
        )));
        assert!(!super::is_safe_restore_target(Path::new(
            r"\\srv\share\evil.dll"
        )));
        assert!(!super::is_safe_restore_target(Path::new(
            r"\srv\share\evil.dll"
        )));
        assert!(super::is_safe_restore_target(Path::new(
            r"C:\Users\a\AppData\Local\App\f.txt"
        )));
    }

    /// `..` / `.` segments must be refused on the raw request, not only after
    /// Win32 trailing-dot stripping (which would empty `..`).
    #[test]
    fn restore_target_refuses_dot_segments() {
        assert!(!super::is_safe_restore_target(Path::new(
            r"C:\a\..\..\Windows\x"
        )));
        assert!(!super::is_safe_restore_target(Path::new(
            r"C:\Users\a\AppData\Local\App\..\..\..\..\Windows\x"
        )));
        assert!(!super::is_safe_restore_target(Path::new(r"C:\a\.\x")));
    }

    /// M3 (SOP §8-1): a firewall rule is deletable only as a named value on
    /// the exact FirewallRules key — never the key itself, never another value
    /// tree under SharedAccess.
    #[test]
    fn firewall_rule_values_are_allowed_only_on_the_exact_key() {
        let key = r"HKLM64\SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules";
        assert!(super::is_safe_to_delete_registry(&format!("{key}|Vendor-Rule-In")).is_ok());
        assert!(super::is_safe_to_delete_registry(key).is_err());
        assert!(super::is_safe_to_delete_registry(&format!("{key}|")).is_err());
        assert!(super::is_safe_to_delete_registry(
            r"HKLM64\SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules2|X"
        )
        .is_err());
    }

    /// M4 (SOP §8-2): MuiCache is deletable only as a FriendlyAppName value —
    /// never as the key itself, and never for other value types.
    #[test]
    fn muicache_allows_only_friendly_app_name_values() {
        let key = r"HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache";
        assert!(super::is_safe_to_delete_registry(&format!(
            r"{key}|C:\Tools\Acme.exe.FriendlyAppName"
        ))
        .is_ok());
        assert!(super::is_safe_to_delete_registry(key).is_err());
        assert!(super::is_safe_to_delete_registry(&format!(
            r"{key}|C:\Tools\Acme.exe.ApplicationCompany"
        ))
        .is_err());
        assert!(super::is_safe_to_delete_registry(&format!("{key}|")).is_err());
    }

    /// M2 (SOP §9.7): the Installer product database is deletable only at the
    /// packed 32-hex leaf; parents, nesting and other shapes stay protected.
    #[test]
    fn installer_product_keys_are_allowed_only_by_exact_shape() {
        let ok = r"HKLM64\SOFTWARE\Classes\Installer\Products\D3EC8021BA300174BA12FE44FC277291";
        assert!(super::is_safe_to_delete_registry(ok).is_ok());
        for bad in [
            r"HKLM64\SOFTWARE\Classes\Installer\Products",
            r"HKLM64\SOFTWARE\Classes\Installer\Products\D3EC8021",
            r"HKLM64\SOFTWARE\Classes\Installer\Products\D3EC8021BA300174BA12FE44FC277291\child",
            r"HKLM64\SOFTWARE\Classes\Installer\Products\ZZZZ8021BA300174BA12FE44FC277291",
            r"HKLM64\SOFTWARE\Classes\Installer\Features\D3EC8021BA300174BA12FE44FC277291",
        ] {
            assert!(
                super::is_safe_to_delete_registry(bad).is_err(),
                "{bad} must stay protected"
            );
        }
    }
    #[test]
    fn wow6432node_cannot_bypass_protected_prefix() {
        for key in [
            r"HKLM\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion",
            r"HKCU\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion",
            r"HKLM\SOFTWARE\WOW6432Node\Microsoft\Cryptography",
        ] {
            assert!(super::is_safe_to_delete_registry(key).is_err(), "{key}");
        }
    }
}
