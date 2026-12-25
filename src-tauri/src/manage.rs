//! Startup / service / scheduled-task listing and enable-disable (-2).

use serde::{Deserialize, Serialize};

use crate::safety::{
    allow_manage_reg_write, allow_manage_service_write, is_allowed_startup_approved_key,
};

pub(crate) mod presentation;
pub(crate) mod window_run;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct ManageItem {
    pub name: String,
    pub detail: String,
    pub location: String,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_run: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_user_model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_service: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_action: Option<presentation::TaskAction>,
}

fn manage_row(name: String, detail: String, location: String, enabled: bool) -> ManageItem {
    ManageItem {
        name,
        detail,
        location,
        enabled,
        ..Default::default()
    }
}

fn start_type_label(start: u32) -> &'static str {
    match start {
        2 => "auto",
        3 => "manual",
        4 => "disabled",
        _ => "other",
    }
}

#[cfg(any(windows, test))]
fn query_text(
    mut command: std::process::Command,
    timeout: std::time::Duration,
    cap: usize,
) -> Result<String, String> {
    use crate::bounded_cmd::{run_bounded_bytes, BoundedOutput};
    crate::regops::hide_console(&mut command);
    match run_bounded_bytes(command, timeout, cap) {
        BoundedOutput::Finished {
            success: true,
            stdout,
            truncated: false,
            ..
        } => Ok(decode_console_bytes(&stdout)),
        BoundedOutput::Finished {
            truncated: true, ..
        } => Err("manage:query_truncated".into()),
        BoundedOutput::TimedOut => Err("manage:query_timeout".into()),
        _ => Err("manage:query_failed".into()),
    }
}

/// One `sc query` pass for active service names (lowercase).
#[cfg(windows)]
fn query_running_service_names() -> Result<std::collections::HashSet<String>, String> {
    use std::process::Command;
    let mut set = std::collections::HashSet::new();
    if crate::scan_task::cancelled() {
        return Ok(set);
    }
    let mut cmd = Command::new(crate::regops::sys_tool("sc.exe"));
    cmd.args(["query", "type=", "service"]);
    crate::regops::hide_console(&mut cmd);
    let text = query_text(
        cmd,
        crate::bounded_cmd::PROBE_TIMEOUT,
        crate::bounded_cmd::PROBE_OUTPUT_CAP,
    )?;
    for line in text.lines() {
        if crate::scan_task::cancelled() {
            return Ok(set);
        }
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("SERVICE_NAME:") {
            let name = rest.trim();
            if !name.is_empty() {
                set.insert(name.to_ascii_lowercase());
            }
        }
    }
    Ok(set)
}

#[cfg(not(windows))]
fn query_running_service_names() -> Result<std::collections::HashSet<String>, String> {
    Ok(std::collections::HashSet::new())
}

const RUN_KEYS: &[(&str, &str, &str)] = &[
    (
        "HKLM64",
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run",
        "64",
    ),
    (
        "HKLM64",
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\RunOnce",
        "64",
    ),
    (
        "HKLM32",
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run",
        "32",
    ),
    (
        "HKLM32",
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\RunOnce",
        "32",
    ),
    (
        "HKCU",
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run",
        "64",
    ),
    (
        "HKCU",
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\RunOnce",
        "64",
    ),
    // Policy-driven Run keys (enterprise / some OEM images)
    (
        "HKLM64",
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Explorer\Run",
        "64",
    ),
    (
        "HKCU",
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Explorer\Run",
        "64",
    ),
];

/// Run / RunOnce / Policies-Explorer-Run key paths (shared with installmon).
pub fn run_key_paths() -> Vec<String> {
    RUN_KEYS
        .iter()
        .map(|(alias, sub, _view)| format!(r"{alias}\{sub}"))
        .collect()
}

pub fn list_startup_items() -> Result<Vec<ManageItem>, String> {
    let mut out = Vec::new();
    if !crate::scan_task::checkpoint("registry", 0) {
        return Ok(out);
    }
    for (alias, sub, _view) in RUN_KEYS {
        if crate::scan_task::cancelled() {
            return Ok(out);
        }
        let key = format!(r"{}\{}", alias, sub);
        for (vname, vdata) in crate::regscan::list_values(&key) {
            if !crate::scan_task::checkpoint("registry", out.len()) {
                return Ok(out);
            }
            let display = vname.trim_end_matches(".remova-disabled").to_string();
            // Prefer StartupApproved flag; fall back to legacy rename suffix.
            let enabled = startup_approved_enabled(&key, &display)
                .unwrap_or(!vname.ends_with(".remova-disabled"));
            out.push({
                let mut it = manage_row(
                    display,
                    vdata.chars().take(160).collect(),
                    format!("{key}::{vname}"),
                    enabled,
                );
                it.kind = Some("startup".into());
                it.path = presentation::command_path(&vdata);
                it.display_icon = it.path.clone();
                it
            });
        }
    }
    // Startup folders (user + common) — .lnk / .exe / .bat etc.
    for folder in startup_folder_paths() {
        if !crate::scan_task::checkpoint("files", out.len()) {
            return Ok(out);
        }
        let Ok(rd) = std::fs::read_dir(&folder) else {
            continue;
        };
        for ent in rd.flatten() {
            if !crate::scan_task::checkpoint("files", out.len()) {
                return Ok(out);
            }
            let path = ent.path();
            if !path.is_file() {
                continue;
            }
            let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if fname.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(fname)
                .trim_end_matches(".remova-disabled")
                .to_string();
            // Explorer keys StartupApproved\StartupFolder by the FULL
            // file name (with extension) — the stem never matches.
            let enabled = startup_folder_enabled(fname)
                .unwrap_or(!fname.to_lowercase().contains(".remova-disabled"));
            out.push({
                let mut it = manage_row(
                    stem,
                    path.display().to_string(),
                    format!("FOLDER::{folder}::{fname}"),
                    enabled,
                );
                it.kind = Some("startup".into());
                it.source_id = listed_file_id(&path);
                let (target, icon) = presentation::startup_file(&path);
                it.path = target.or_else(|| Some(path.display().to_string()));
                it.display_icon = icon;
                it
            });
        }
    }
    // UWP / Store packaged startup tasks (Task Manager “Startup apps”).
    if !crate::scan_task::checkpoint("tasks", out.len()) {
        return Ok(out);
    }
    for it in list_packaged_startup() {
        if crate::scan_task::cancelled() {
            return Ok(out);
        }
        out.push(it);
    }
    // Auto-start (Start=2) user-mode services — consumer tools list these as 开机自启.
    if !crate::scan_task::checkpoint("services", out.len()) {
        return Ok(out);
    }
    for svc in list_auto_services()? {
        if crate::scan_task::cancelled() {
            return Ok(out);
        }
        out.push(svc);
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name) && a.location == b.location);
    Ok(out)
}

/// User-mode services with Start=2 (auto), including Microsoft ones (consumers expect them).
fn list_auto_services() -> Result<Vec<ManageItem>, String> {
    if crate::scan_task::cancelled() {
        return Ok(Vec::new());
    }
    // Real running state — a hardcoded `true` showed stopped auto-start
    // services as running with a Stop button.
    let running_services = query_running_service_names()?;
    let mut out = Vec::new();
    let keys = [
        ("HKLM64", r"SYSTEM\CurrentControlSet\Services"),
        ("HKLM32", r"SYSTEM\CurrentControlSet\Services"),
    ];
    let mut seen = std::collections::HashSet::new();
    for (alias, sub) in keys {
        if crate::scan_task::cancelled() {
            return Ok(out);
        }
        let root = format!(r"{alias}\{sub}");
        for svc in crate::regscan::list_subkeys(&root) {
            if !crate::scan_task::checkpoint("services", out.len()) {
                return Ok(out);
            }
            if svc.contains('\\') {
                continue;
            }
            if crate::safety::is_critical_service(&svc) {
                continue;
            }
            if !seen.insert(svc.to_lowercase()) {
                continue;
            }
            let path = format!(r"{root}\{svc}");
            let svc_type = crate::regscan::read_dword(&path, "Type").unwrap_or(0);
            if svc_type & 0xF0 == 0 {
                continue;
            }
            let start = crate::regscan::read_dword(&path, "Start").unwrap_or(3);
            if start != 2 {
                continue;
            }
            out.push({
                let mut it = manage_row(svc.clone(), String::new(), format!("SVC::{svc}"), true);
                presentation::fill_service(&mut it, &path, svc_type);
                it.kind = Some("startup".into());
                it.running = Some(running_services.contains(&svc.to_ascii_lowercase()));
                it.start_type = Some("auto".into());
                it
            });
        }
    }
    Ok(out)
}

/// Enumerate StartupApproved PackagedStartup values (UWP/Store apps).
/// Value name is typically `PackageFamilyName!AppId`; binary flag same layout as Run.
fn list_packaged_startup() -> Vec<ManageItem> {
    list_packaged_startup_with(
        |key| crate::regscan::snapshot_names(key).map(|(_, names)| names),
        crate::regscan::read_binary,
        resolve_packaged_display_name,
    )
}

fn list_packaged_startup_with(
    names: impl FnOnce(&str) -> Result<Vec<String>, String>,
    mut read_binary: impl FnMut(&str, &str) -> Option<Vec<u8>>,
    mut display_name: impl FnMut(&str) -> Option<String>,
) -> Vec<ManageItem> {
    let mut out = Vec::new();
    if crate::scan_task::cancelled() {
        return out;
    }
    let sa =
        r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\PackagedStartup";
    for vname in names(sa).unwrap_or_default() {
        if !crate::scan_task::checkpoint("tasks", out.len()) {
            return out;
        }
        if vname.is_empty() {
            continue;
        }
        let enabled = read_binary(sa, &vname)
            .map(|b| !(!b.is_empty() && b[0] == 0x03))
            .unwrap_or(true);
        // Resolve display name from SystemAppData when possible.
        let display = display_name(&vname).unwrap_or_else(|| vname.clone());
        out.push({
            let mut it = manage_row(
                display,
                format!("Store · {vname}"),
                format!("PACKAGED::{sa}::{vname}"),
                enabled,
            );
            it.kind = Some("startup".into());
            it.app_user_model_id = vname.contains('!').then_some(vname);
            it
        });
    }
    out
}

/// `PackageFamilyName!AppId` → friendly display from AppModel registry.
fn resolve_packaged_display_name(value_name: &str) -> Option<String> {
    let (pfn, app_id) = value_name.split_once('!')?;
    let root = format!(
        r"HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData\{pfn}"
    );
    // AppId may be a GUID path under SystemAppData\{pfn}\{AppId}
    let key = format!(r"{root}\{app_id}");
    if let Some(d) = presentation::read_label(&key, "DisplayName") {
        return Some(d);
    }
    // Some images store DisplayName on the package root.
    if let Some(d) = presentation::read_label(&root, "DisplayName") {
        return Some(d);
    }
    None
}

/// Serialize manage write-side mutations (services / startup / tasks).
static MANAGE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn ensure_writable() -> Result<(), String> {
    use crate::executor::reboot;
    if reboot::gate_status() != reboot::GateStatus::Clear {
        return Err(reboot::PENDING_MESSAGE.into());
    }
    Ok(())
}

fn lock_manage() -> std::sync::MutexGuard<'static, ()> {
    MANAGE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn startup_folder_paths() -> Vec<String> {
    let mut dirs = Vec::new();
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::{FOLDERID_CommonStartup, FOLDERID_Startup};
        if let Some(startup) = crate::sysops::known_folder(&FOLDERID_Startup) {
            dirs.push(startup.to_string_lossy().into_owned());
        }
        if let Some(common) = crate::sysops::known_folder(&FOLDERID_CommonStartup) {
            dirs.push(common.to_string_lossy().into_owned());
        }
    }
    #[cfg(not(windows))]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            dirs.push(format!(
                r"{appdata}\Microsoft\Windows\Start Menu\Programs\Startup"
            ));
        }
        if let Ok(pd) = std::env::var("ProgramData") {
            dirs.push(format!(
                r"{pd}\Microsoft\Windows\Start Menu\Programs\Startup"
            ));
        }
    }
    dirs
}

const STARTUP_FOLDER_APPROVED_KEY: &str =
    r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder";

/// Task Manager stores flags under the full filename, including its extension.
fn startup_folder_enabled(file_name: &str) -> Option<bool> {
    startup_folder_enabled_at(STARTUP_FOLDER_APPROVED_KEY, file_name)
}

fn startup_folder_enabled_at(key: &str, file_name: &str) -> Option<bool> {
    crate::regscan::read_binary(key, file_name).map(|bytes| bytes.first() != Some(&0x03))
}

/// Read Explorer StartupApproved\Run binary for a value name. None if missing.
fn startup_approved_enabled(run_key: &str, value_name: &str) -> Option<bool> {
    let low = run_key.to_uppercase().replace('/', "\\");
    let sa_key = if low.contains("\\RUNONCE") {
        return None;
    } else if low.contains(r"\POLICIES\EXPLORER\RUN") {
        // Policy Run entries ignore the flag entirely — a stale dead value
        // planted before the no-op fix would otherwise show them "disabled"
        // forever, with no way to clear it. There is no flag to read.
        return None;
    } else if low.contains("HKLM32") {
        r"HKLM32\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"
    } else if low.starts_with("HKLM") {
        r"HKLM64\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"
    } else {
        r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"
    };
    crate::regscan::read_binary(sa_key, value_name).map(|b| {
        // 0x03 in first byte = disabled; anything else (incl. missing/0x02) = enabled
        !(!b.is_empty() && b[0] == 0x03)
    })
}

pub fn list_services() -> Result<Vec<ManageItem>, String> {
    let mut out = Vec::new();
    if !crate::scan_task::checkpoint("services", 0) {
        return Ok(out);
    }
    let running_names = query_running_service_names()?;
    let keys = [
        ("HKLM64", r"SYSTEM\CurrentControlSet\Services"),
        ("HKLM32", r"SYSTEM\CurrentControlSet\Services"),
    ];
    let mut seen = std::collections::HashSet::new();
    for (alias, sub) in keys {
        if crate::scan_task::cancelled() {
            return Ok(out);
        }
        let root = format!(r"{alias}\{sub}");
        for svc in crate::regscan::list_subkeys(&root) {
            if !crate::scan_task::checkpoint("services", out.len()) {
                return Ok(out);
            }
            if svc.contains('\\') {
                continue;
            }
            if crate::safety::is_critical_service(&svc) {
                continue;
            }
            let path = format!(r"{root}\{svc}");
            if !seen.insert(svc.to_lowercase()) {
                continue;
            }
            // Skip kernel / filesystem drivers (Type bit0/bit1). Keep Win32 process services (0x10/0x20).
            let svc_type = crate::regscan::read_dword(&path, "Type").unwrap_or(0);
            if svc_type & 0xF0 == 0 {
                continue;
            }
            let start = crate::regscan::read_dword(&path, "Start").unwrap_or(3);
            // 2=auto, 3=manual, 4=disabled
            let enabled = start != 4;
            let start_label = start_type_label(start);
            let running = running_names.contains(&svc.to_lowercase());
            out.push({
                let mut it = manage_row(svc.clone(), String::new(), path.clone(), enabled);
                presentation::fill_service(&mut it, &path, svc_type);
                it.kind = Some("service".into());
                it.running = Some(running);
                it.start_type = Some(start_label.to_string());
                it
            });
        }
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    Ok(out)
}

/// schtasks /v status text is locale-dependent; a short deny-list
/// misreports disabled tasks as enabled on unlisted locales (ja/pt/ru/…).
/// Invert: enabled only on known Ready/Running markers (substring match absorbs
/// suffix variants); anything we cannot prove is active — including
/// untranslated statuses — shows as disabled, the honest display default.
fn task_status_enabled(status: &str) -> bool {
    const ENABLED_MARKERS: &[&str] = &[
        "ready",
        "running",
        "就绪",
        "正在运行",
        "bereit",
        "wird ausgeführt",
        "prête",
        "en cours",
        "lista",
        "ejecutándose",
        "em execução",
        "準備完了",
        "実行中",
        "준비",
        "실행 중",
        "готово",
        "выполняется",
    ];
    let low = status.to_lowercase();
    ENABLED_MARKERS.iter().any(|m| low.contains(m))
}

/// Parse `schtasks /query /fo CSV /v` rows.
/// Verbose CSV column order is stable across locales:
/// 0=HostName, 1=TaskName, 2=NextRunTime, 3=Status, 8=TaskToRun, 10=Comment.
pub fn list_scheduled_tasks() -> Result<Vec<ManageItem>, String> {
    if !crate::scan_task::checkpoint("tasks", 0) {
        return Ok(Vec::new());
    }
    #[cfg(not(windows))]
    {
        Ok(Vec::new())
    }
    #[cfg(windows)]
    {
        use std::process::Command;
        let mut cmd = Command::new(crate::regops::sys_tool("schtasks.exe"));
        cmd.args(["/query", "/fo", "CSV", "/v"]);
        crate::regops::hide_console(&mut cmd);
        let text = query_text(
            cmd,
            crate::bounded_cmd::PROBE_TIMEOUT,
            crate::bounded_cmd::PROBE_OUTPUT_CAP,
        )?;
        if crate::scan_task::cancelled() {
            return Ok(Vec::new());
        }
        // schtasks on zh-CN often emits OEM code page, not UTF-8.
        let mut items = Vec::new();
        let mut lines = text.lines();
        // Skip header; positional columns are locale-stable in /fo CSV /v:
        // 0=HostName, 1=TaskName, 2=NextRunTime, 3=Status, 8=TaskToRun, 10=Comment
        let _ = lines.next();
        let records = task_csv_records(lines);
        const IDX_TASK: usize = 1;
        const IDX_STATUS: usize = 3;
        const IDX_RUN: usize = 8;
        const IDX_COMMENT: usize = 10;
        for line in records {
            if !crate::scan_task::checkpoint("tasks", items.len()) {
                return Ok(items);
            }
            let cols = split_csv_line(&line);
            let Some(name) = cols.get(IDX_TASK).cloned() else {
                continue;
            };
            if !name.starts_with('\\') || name.ends_with('\\') {
                continue;
            }
            let lower = name.to_lowercase();
            // protect the whole `\Microsoft\` tree, not only `\Microsoft\Windows\`.
            if lower.starts_with("\\microsoft\\") {
                continue;
            }
            let status = cols.get(IDX_STATUS).cloned().unwrap_or_default();
            let run = cols.get(IDX_RUN).map(String::as_str).unwrap_or_default();
            let comment = cols
                .get(IDX_COMMENT)
                .map(String::as_str)
                .unwrap_or_default();
            let next_run = cols.get(2).cloned().unwrap_or_default();
            let last_run = cols.get(5).cloned().unwrap_or_default();
            let enabled = task_status_enabled(&status);
            let location = name.clone();
            items.push({
                let mut it = manage_row(name, String::new(), location, enabled);
                presentation::fill_task(&mut it, run, comment);
                it.kind = Some("task".into());
                it.next_run = Some(next_run).filter(|s| !s.is_empty() && s != "N/A");
                it.last_run = Some(last_run).filter(|s| !s.is_empty() && s != "N/A");
                it
            });
        }
        items.sort_by_key(|a| a.name.to_lowercase());
        items.dedup_by(|later, first| {
            if !later.name.eq_ignore_ascii_case(&first.name) {
                return false;
            }
            // Verbose CSV repeats a task row for each registered action.
            presentation::mark_multiple_task_actions(first);
            true
        });
        items.truncate(crate::constants::MANAGE_TASK_LIST_CAP);
        // arm write-side allow-list from this listing.
        remember_scheduled_task_names(items.iter().map(|it| it.name.clone()));
        Ok(items)
    }
}

#[cfg(windows)]
fn task_csv_records(mut lines: std::str::Lines<'_>) -> impl Iterator<Item = String> + '_ {
    std::iter::from_fn(move || {
        let mut record = lines.next()?.to_owned();
        let mut quoted = record.bytes().filter(|byte| *byte == b'"').count() % 2 != 0;
        // Task comments can contain line breaks. Escaped quote pairs leave parity unchanged.
        while quoted {
            let next = lines.next()?;
            record.push('\n');
            record.push_str(next);
            quoted ^= next.bytes().filter(|byte| *byte == b'"').count() % 2 != 0;
        }
        Some(record)
    })
}

/// Decode console output that may be UTF-8 or OEM code page (schtasks on zh-CN).
fn decode_console_bytes(bytes: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::ERROR_INVALID_PARAMETER;
        use windows::Win32::Globalization::{MultiByteToWideChar, CP_OEMCP};
        let len = bytes.len() as i32;
        if len <= 0 {
            return String::new();
        }
        let n = unsafe {
            MultiByteToWideChar(
                CP_OEMCP,
                windows::Win32::Globalization::MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0),
                bytes,
                None,
            )
        };
        if n <= 0 {
            let _ = ERROR_INVALID_PARAMETER;
            return String::from_utf8_lossy(bytes).into_owned();
        }
        let mut wide = vec![0u16; n as usize];
        let written = unsafe {
            MultiByteToWideChar(
                CP_OEMCP,
                windows::Win32::Globalization::MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0),
                bytes,
                Some(&mut wide),
            )
        };
        if written <= 0 {
            return String::from_utf8_lossy(bytes).into_owned();
        }
        String::from_utf16_lossy(&wide[..written as usize])
    }
    #[cfg(not(windows))]
    {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

fn split_csv_line(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_q = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                if in_q && chars.peek() == Some(&'"') {
                    cur.push('"');
                    chars.next();
                } else {
                    in_q = !in_q;
                }
            }
            ',' if !in_q => {
                out.push(std::mem::take(&mut cur));
            }
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out
}

/// Enable/disable a Run startup value via Explorer `StartupApproved\Run` binary flag.
/// Falls back to renaming a legacy `.remova-disabled` value if present.
/// Windows reads every value under Run at logon; only StartupApproved actually blocks it.
/// Binary layout (12 bytes): byte0 = 0x02 enabled / 0x03 disabled.
#[cfg(test)]
pub fn set_startup_enabled(location: &str, enabled: bool) -> Result<(), String> {
    set_startup_checked(location, enabled, None)
}

pub fn set_startup_checked(
    location: &str,
    enabled: bool,
    source_id: Option<&str>,
) -> Result<(), String> {
    ensure_writable()?;
    if let Some(svc) = location.strip_prefix("SVC::") {
        allow_manage_service_write(svc)?;
        // Align with set_service_start_disabled — never auto-start (2); manual=3 / disabled=4.
        let start: u32 = if enabled { 3 } else { 4 };
        let _guard = lock_manage();
        ensure_writable()?;
        return crate::regops::write_service_start(svc, start);
    }
    if let Some(rest) = location.strip_prefix("PACKAGED::") {
        let Some((sa_key, vname)) = rest.rsplit_once("::") else {
            return Err(crate::error::manage_err("bad_name", "packaged location").to_ipc());
        };
        if vname.trim().is_empty() || vname.contains('\\') || vname.contains('/') {
            return Err(crate::error::manage_err("bad_name", "packaged value").to_ipc());
        }
        allow_manage_reg_write(sa_key, true)?;
        let mut buf = [0u8; 12];
        buf[0] = if enabled { 0x02 } else { 0x03 };
        let _guard = lock_manage();
        ensure_writable()?;
        return crate::regops::write_reg_binary(sa_key, vname, &buf);
    }
    if let Some(rest) = location.strip_prefix("FOLDER::") {
        let Some((dir, fname)) = rest.rsplit_once("::") else {
            return Err(crate::error::manage_err("bad_name", "startup folder location").to_ipc());
        };
        // only allow write when dir is one of the known Startup folders.
        let dir_norm = dir.replace('/', "\\");
        let dir_ok = startup_folder_paths()
            .iter()
            .any(|a| dir_norm.eq_ignore_ascii_case(&a.replace('/', "\\")));
        if !dir_ok {
            return Err(crate::error::manage_err("protected_registry", dir).to_ipc());
        }
        // the approved-flag value name is the full file name —
        // writing the stem created a value Explorer never reads (disable was a
        // silent no-op) and the display stem stays list-side only.
        if fname.trim().is_empty() || fname.contains('\\') || fname.contains('/') {
            return Err(crate::error::manage_err("bad_name", fname).to_ipc());
        }
        let _guard = lock_manage();
        ensure_writable()?;
        return update_folder_entry(
            std::path::Path::new(&dir_norm),
            fname,
            enabled,
            source_id,
            write_startup_folder_approved,
        );
    }
    let Some((key, vname)) = location.rsplit_once("::") else {
        return Err(crate::error::manage_err("bad_name", "startup location").to_ipc());
    };
    if vname.trim().is_empty() {
        return Err(crate::error::manage_err("bad_name", "startup value").to_ipc());
    }
    // RunOnce values always execute at next logon and have no StartupApproved
    // companion to flag them off — a disable must fail loudly instead of
    // reporting success and letting the entry run anyway.
    if !enabled && key.to_uppercase().replace('/', "\\").ends_with("\\RUNONCE") {
        return Err(crate::error::manage_err(
            "runonce_no_disable",
            "RunOnce entries always run at next logon; delete the entry instead",
        )
        .to_ipc());
    }
    // Policy Explorer\Run values execute at logon regardless of any
    // StartupApproved flag — Explorer never consults the flag for policy
    // keys, so a disable here would be a silent no-op. Fail loudly.
    if !enabled
        && key
            .to_uppercase()
            .replace('/', "\\")
            .contains(r"\POLICIES\EXPLORER\RUN")
    {
        return Err(crate::error::manage_err(
            "policy_run_no_disable",
            "Policy Run entries ignore the disable flag; remove the policy entry instead",
        )
        .to_ipc());
    }
    allow_manage_reg_write(key, false)?;
    let base = vname.trim_end_matches(".remova-disabled");
    let cur_disabled = vname.ends_with(".remova-disabled");
    let _guard = lock_manage();
    ensure_writable()?;
    if cur_disabled {
        crate::regops::rename_reg_value(key, vname, base)?;
    }
    write_startup_approved(key, base, enabled)
}

fn pinned_file_id(pin: &crate::fsutil::DirPin) -> Option<String> {
    use std::os::windows::fs::MetadataExt;
    let (volume, id) = pin.file_identity().ok()?;
    let meta = crate::fsutil::clone_pinned_regular_file(pin)
        .ok()?
        .metadata()
        .ok()?;
    Some(format!(
        "{volume:x}-{id:x}-{:x}-{:x}-{:x}",
        meta.creation_time(),
        meta.last_write_time(),
        meta.file_size()
    ))
}

fn listed_file_id(path: &std::path::Path) -> Option<String> {
    let pins = crate::fsutil::pin_local_scan_path(path).ok()?;
    pinned_file_id(pins.last()?)
}

/// `file_name` must be the FULL startup-folder file name incl. extension —
/// Explorer reads `StartupApproved\StartupFolder` values by that name
/// (a stem-named value is invisible to it).
fn update_folder_entry(
    dir: &std::path::Path,
    name: &str,
    enabled: bool,
    source_id: Option<&str>,
    approve: impl FnOnce(&str, bool) -> Result<(), String>,
) -> Result<(), String> {
    let Some(base) = name.strip_suffix(".remova-disabled").filter(|_| enabled) else {
        // Keep the entry and its parents pinned until Explorer's approval
        // has been written. A filename alone may now refer to another file.
        let changed = || crate::error::manage_err("startup_changed", name).to_ipc();
        let pins = crate::fsutil::pin_local_scan_path(&dir.join(name)).map_err(|_| changed())?;
        if source_id.is_none() || pins.last().and_then(pinned_file_id).as_deref() != source_id {
            return Err(changed());
        }
        return approve(name, enabled);
    };
    if base.trim().is_empty() || base.ends_with(['.', ' ']) || base.contains(['/', '\\', ':', '\0'])
    {
        return Err(crate::error::manage_err("bad_name", name).to_ipc());
    }
    let failed = |err: std::io::Error| {
        crate::error::manage_err("write_failed", format!("{name}: {err}")).to_ipc()
    };
    let pins = crate::fsutil::pin_local_scan_path(dir).map_err(failed)?;
    let parent = pins
        .last()
        .ok_or_else(|| failed(std::io::Error::other("missing startup folder")))?;
    let file = crate::fsutil::pin_file_for_rename(parent, name).map_err(failed)?;
    if source_id.is_none() || pinned_file_id(&file).as_deref() != source_id {
        return Err(crate::error::manage_err("startup_changed", name).to_ipc());
    }
    let target = dir.join(base);
    crate::migrate::finishing::rename_to_sibling(&file, &dir.join(name), &target).map_err(
        |error| {
            // The atomic rename decides the outcome. This read is only
            // for the message and never authorizes a second attempt.
            if std::fs::symlink_metadata(&target).is_ok() {
                crate::error::manage_err("startup_conflict", base).to_ipc()
            } else {
                failed(error)
            }
        },
    )?;
    approve(base, true)
}

fn write_startup_folder_approved(file_name: &str, enabled: bool) -> Result<(), String> {
    let mut buf = [0u8; 12];
    buf[0] = if enabled { 0x02 } else { 0x03 };
    ensure_writable()?;
    crate::regops::write_reg_binary(
        r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder",
        file_name,
        &buf,
    )
}

/// Map a Run-family key to its StartupApproved companion. `None` = the family
/// has no live companion (RunOnce always runs; Policies\Explorer\Run ignores
/// the flag) — enable must be a no-op and disable is rejected upstream.
fn startup_approved_key_for(run_key: &str) -> Option<&'static str> {
    let low = run_key.to_uppercase().replace('/', "\\");
    if low.contains("\\RUNONCE") || low.contains(r"\POLICIES\EXPLORER\RUN") {
        return None;
    }
    Some(if low.contains("HKLM32") {
        r"HKLM32\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"
    } else if low.starts_with("HKLM") {
        r"HKLM64\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"
    } else {
        r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"
    })
}

fn write_startup_approved(run_key: &str, value_name: &str, enabled: bool) -> Result<(), String> {
    // Map Run key → matching StartupApproved hive/view.
    // HKCU\...\Run → HKCU\...\Explorer\StartupApproved\Run
    // HKLM64/32\...\Run → same hive Explorer\StartupApproved\Run (Run32 for 32-bit view)
    let Some(sa_key) = startup_approved_key_for(run_key) else {
        // RunOnce / Policies\Explorer\Run have no live companion: nothing to
        // write for an enable (disables are rejected before reaching here).
        return Ok(());
    };
    if !is_allowed_startup_approved_key(sa_key) {
        return Err(crate::error::manage_err("protected_registry", sa_key).to_ipc());
    }
    allow_manage_reg_write(sa_key, true)?;

    let mut buf = [0u8; 12];
    buf[0] = if enabled { 0x02 } else { 0x03 };
    ensure_writable()?;
    crate::regops::write_reg_binary(sa_key, value_name, &buf)
}

/// Set service Start=4 (disabled) or 3 (manual) — not auto to avoid surprise.
pub fn set_service_start_disabled(name: &str, disable: bool) -> Result<(), String> {
    allow_manage_service_write(name)?;
    let start: u32 = if disable { 4 } else { 3 };
    let _guard = lock_manage();
    ensure_writable()?;
    crate::regops::write_service_start(name, start)
}

/// Stop/start the service process — distinct from start-type enable/disable.
pub fn set_service_running(name: &str, run: bool) -> Result<(), String> {
    allow_manage_service_write(name)?;
    let _guard = lock_manage();
    ensure_writable()?;
    crate::regops::sc_set_service_running(name, run)
}

/// Tasks seen in the latest `list_scheduled_tasks`.
static TASK_TRUST: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> =
    std::sync::OnceLock::new();

fn task_trust() -> &'static std::sync::Mutex<std::collections::HashSet<String>> {
    TASK_TRUST.get_or_init(|| std::sync::Mutex::new(std::collections::HashSet::new()))
}

fn normalize_task_key(name: &str) -> String {
    name.replace('/', "\\")
        .trim()
        .trim_matches('"')
        .to_lowercase()
}

fn remember_scheduled_task_names(names: impl Iterator<Item = String>) {
    crate::scan_task::publish(|| {
        if let Ok(mut g) = task_trust().lock() {
            *g = names.map(|n| normalize_task_key(&n)).collect();
        }
    });
}

fn is_trusted_task(name: &str) -> bool {
    let k = normalize_task_key(name);
    #[cfg(test)]
    if let Some(trusted) =
        tests::TASK_NAMES.with(|names| names.borrow().as_ref().map(|names| names.contains(&k)))
    {
        return trusted;
    }
    task_trust().lock().map(|g| g.contains(&k)).unwrap_or(false)
}

pub fn set_task_enabled(task_name: &str, enabled: bool) -> Result<(), String> {
    if task_name.trim().is_empty() {
        return Err(crate::error::manage_err("bad_name", "task").to_ipc());
    }
    // scoped allow-list — only tasks from the latest manage listing may be toggled.
    if !is_trusted_task(task_name) {
        return Err(crate::error::manage_err("task_not_listed", task_name).to_ipc());
    }
    let _guard = lock_manage();
    ensure_writable()?;
    // / mirror list-side filter — never disable `\Microsoft\` system tasks.
    let low = task_name.replace('/', "\\").to_lowercase();
    if low.starts_with("\\microsoft\\") || low.starts_with("microsoft\\") {
        return Err(crate::error::manage_err("protected_task", task_name).to_ipc());
    }
    #[cfg(not(windows))]
    {
        let _ = (task_name, enabled);
        Err("not windows".into())
    }
    #[cfg(windows)]
    {
        use std::process::Command;
        let action = if enabled { "/enable" } else { "/disable" };
        let mut cmd = Command::new(crate::regops::sys_tool("schtasks.exe"));
        // No manual quotes: std::process::Command already quotes args containing spaces.
        // Manual quotes make schtasks look for a name with literal quote chars.
        cmd.args(["/change", "/tn", task_name, action]);
        crate::regops::hide_console(&mut cmd);
        let st = crate::regops::mutation_command_output(&mut cmd).map_err(|e| e.to_string())?;
        if st.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&st.stderr).trim().to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::listed_file_id;
    /// Fixture bodies are static text written into a temp directory. `%~dp0`
    /// resolves to the directory the batch file lives in, so no path is ever
    /// interpolated into a command line. Windows PowerShell 5.1 cold start on a
    /// hosted runner can outlast a fixture's own deadline, which made these
    /// assertions fail for reasons unrelated to `query_text`.
    #[cfg(windows)]
    const OEM_BATCH: &str = "@echo off\r\ntype \"%~dp0oem.bin\"\r\n";
    #[cfg(windows)]
    const FAIL_BATCH: &str = "@echo off\r\nexit 7\r\n";
    #[cfg(windows)]
    const LARGE_BATCH: &str = "@echo off\r\ntype \"%~dp0large.bin\"\r\n";
    /// Announces a real start, then stays alive for roughly 13 seconds using
    /// only `cmd` builtins. No external program is spawned, so killing the
    /// child leaves no orphan holding the output pipes.
    #[cfg(windows)]
    const SLOW_BATCH: &str = "@echo off\r\ncopy /y nul \"%~dp0started.txt\" >nul\r\nfor /L %%i in (1,1,20000000) do @rem\r\n";

    /// A `cmd.exe` launcher for a fixture batch, addressed by absolute path so
    /// the child's working directory can never select another file.
    #[cfg(windows)]
    fn batch_command(batch: &std::path::Path) -> std::process::Command {
        let mut command = std::process::Command::new("cmd.exe");
        command.arg("/c").arg(batch);
        command
    }

    #[cfg(windows)]
    fn fixture_batch(dir: &std::path::Path, name: &str, body: &str) -> std::process::Command {
        let batch = dir.join(name);
        std::fs::write(&batch, body).expect("write fixture batch");
        batch_command(&batch)
    }

    #[cfg(windows)]
    #[test]
    fn queries_preserve_oem_output_and_report_bounded_outcomes() {
        use std::time::Duration;
        let dir = crate::test_support::TempDir::new("manage-query");
        let bytes = [0xd6u8, 0xd0, 0xce, 0xc4];
        std::fs::write(dir.join("oem.bin"), bytes).expect("write OEM bytes");
        std::fs::write(dir.join("large.bin"), vec![b'x'; 2000]).expect("write oversized output");

        let text = super::query_text(
            fixture_batch(&dir, "oem.bat", OEM_BATCH),
            Duration::from_secs(10),
            100,
        )
        .unwrap();
        assert_eq!(text, super::decode_console_bytes(&bytes));
        assert_eq!(
            super::query_text(
                fixture_batch(&dir, "fail.bat", FAIL_BATCH),
                Duration::from_secs(10),
                100
            ),
            Err("manage:query_failed".into())
        );
        assert_eq!(
            super::query_text(
                fixture_batch(&dir, "large.bat", LARGE_BATCH),
                Duration::from_secs(10),
                16
            ),
            Err("manage:query_truncated".into())
        );
        assert_eq!(
            super::query_text(
                fixture_batch(&dir, "slow.bat", SLOW_BATCH),
                Duration::from_millis(200),
                100
            ),
            Err("manage:query_timeout".into())
        );
    }

    #[cfg(windows)]
    #[test]
    fn cancelled_management_queries_release_their_scan_slots() {
        use std::time::{Duration, Instant};
        let dir = crate::test_support::TempDir::new("manage-cancel");
        let batch = dir.join("slow.bat");
        std::fs::write(&batch, SLOW_BATCH).expect("write fixture batch");
        let marker = dir.join("started.txt");
        for _ in 0..8 {
            let _ = std::fs::remove_file(&marker);
            let id = crate::scan_task::begin().unwrap();
            let (started, waiting) = std::sync::mpsc::channel();
            let query = batch_command(&batch);
            let worker = std::thread::spawn(move || {
                crate::scan_task::run_scoped(id, "manage-tasks", || {
                    started.send(()).unwrap();
                    super::query_text(query, Duration::from_secs(20), 100)
                })
            });
            waiting.recv().unwrap();
            // Cancel only once the child process itself is running, so the
            // measurement below is cancellation propagation and not start-up.
            let started_by = Instant::now() + Duration::from_secs(20);
            while !marker.exists() {
                assert!(
                    Instant::now() < started_by,
                    "the fixture child never announced itself"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            let before = Instant::now();
            crate::scan_task::cancel(id).unwrap();
            assert_eq!(worker.join().unwrap(), Err("scan:cancelled".into()));
            assert!(before.elapsed() < Duration::from_millis(500));
        }
        let next = crate::scan_task::begin().unwrap();
        assert!(crate::scan_task::run(next, || ()).is_ok());
    }

    thread_local! {
        pub(super) static TASK_NAMES: std::cell::RefCell<Option<std::collections::HashSet<String>>> = const { std::cell::RefCell::new(None) };
    }
    #[test]
    fn cancelled_management_scan_skips_all_sources() {
        let id = crate::scan_task::begin().unwrap();
        let result = crate::scan_task::run(id, || {
            crate::scan_task::cancel(id).unwrap();
            assert!(super::list_startup_items().unwrap().is_empty());
            assert!(super::list_services().unwrap().is_empty());
            assert!(super::list_scheduled_tasks().unwrap().is_empty());
            assert!(super::list_packaged_startup_with(
                |_| panic!("read names after cancellation"),
                |_, _| panic!("read value after cancellation"),
                |_| panic!("read display name after cancellation"),
            )
            .is_empty());
        });
        assert_eq!(result, Err("scan:cancelled".into()));
    }
    #[test]
    fn packaged_startup_enumerates_binary_enabled_and_disabled_values() {
        let rows = super::list_packaged_startup_with(
            |key| {
                assert!(key.ends_with("PackagedStartup"));
                Ok(vec!["Vendor!Enabled".into(), "Vendor!Disabled".into()])
            },
            |_, name| {
                Some(vec![
                    if name.ends_with("Disabled") { 3 } else { 2 },
                    0,
                    0,
                    0,
                ])
            },
            |_| None,
        );
        assert_eq!(rows.len(), 2);
        assert!(rows[0].enabled);
        assert!(!rows[1].enabled);
        assert!(rows
            .iter()
            .all(|row| row.location.starts_with("PACKAGED::")));
    }
    #[test]
    fn csv_split_quotes() {
        let cols = super::split_csv_line(r#""C:\a","say ""hi""","x""#);
        assert_eq!(cols[0], r"C:\a");
        assert_eq!(cols[1], r#"say "hi""#);
        assert_eq!(cols[2], "x");
    }

    #[cfg(windows)]
    #[test]
    fn task_csv_keeps_multiline_comments_in_their_own_record() {
        let csv = "\"PC\",\"\\Vendor\\First\",\"line one\r\nline \"\"two\"\"\"\r\n\"PC\",\"\\Vendor\\Second\",\"Next\"";
        let rows: Vec<_> = super::task_csv_records(csv.lines())
            .map(|line| super::split_csv_line(&line))
            .collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0][2], "line one\nline \"two\"");
        assert_eq!(rows[1][1], r"\Vendor\Second");
    }

    #[test]
    fn set_task_requires_listed_name() {
        // even non-Microsoft names are refused unless listed this session.
        assert!(super::set_task_enabled(r"\Vendor\MyTask", true).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn list_services_skips_critical() {
        let svcs = super::list_services().unwrap();
        for s in &svcs {
            assert!(!crate::safety::is_critical_service(&s.name));
        }
    }

    #[test]
    fn packaged_location_whitelist() {
        let good = format!(
            "PACKAGED::{}::PackageFamily!App",
            r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\PackagedStartup"
        );
        // Good key is allowed to reach write_reg_binary — may fail later on missing value; policy check is first.
        // Bad key must fail at policy gate before any registry write.
        let bad = r"PACKAGED::HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Run::Evil";
        assert!(super::set_startup_enabled(bad, false).is_err());
        let bad2 =
            r"PACKAGED::HKCU\Software\Microsoft\Windows\CurrentVersion\App Paths\evil.exe::x";
        assert!(super::set_startup_enabled(bad2, false).is_err());
        let (key, value) = good
            .strip_prefix("PACKAGED::")
            .unwrap()
            .rsplit_once("::")
            .unwrap();
        assert_eq!(value, "PackageFamily!App");
        assert!(crate::safety::allow_manage_reg_write(key, true).is_ok());
        assert!(crate::safety::allow_reg_value_write(key, Some(value)).is_ok());
    }

    #[test]
    fn run_location_rejects_non_run_keys() {
        let loc = r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders::Startup";
        assert!(super::set_startup_enabled(loc, false).is_err());
        let loc2 = r"HKLM\SOFTWARE\EvilCorp\Config::payload";
        assert!(super::set_startup_enabled(loc2, true).is_err());
    }

    /// RunOnce has no disable mechanism — rejecting must be loud.
    #[test]
    fn runonce_disable_rejected() {
        let loc = r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\RunOnce::Leftover";
        let err = super::set_startup_enabled(loc, false).unwrap_err();
        assert!(err.contains("runonce_no_disable"), "got {err}");
        let loc2 = r"HKLM64\SOFTWARE\Microsoft\Windows\CurrentVersion\RunOnce::Setup";
        assert!(super::set_startup_enabled(loc2, false).is_err());
    }

    /// Policy Explorer\Run values ignore StartupApproved flags — a disable
    /// would be a silent no-op, so it must be rejected loudly.
    #[test]
    fn policy_run_disable_rejected() {
        let loc = r"HKLM64\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Explorer\Run::Forced";
        let err = super::set_startup_enabled(loc, false).unwrap_err();
        assert!(err.contains("policy_run_no_disable"), "got {err}");
        let loc2 = r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Explorer\Run::Forced";
        assert!(super::set_startup_enabled(loc2, false).is_err());
    }

    /// Enabling a policy Run entry is a no-op — policy entries always run and
    /// must not get a dead StartupApproved value written for them.
    #[test]
    fn policy_run_enable_is_a_noop() {
        let loc = r"HKLM64\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Explorer\Run::Forced";
        assert!(super::set_startup_enabled(loc, true).is_ok());
        let loc2 = r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Explorer\Run::Forced";
        assert!(super::set_startup_enabled(loc2, true).is_ok());
    }

    /// The mapping itself refuses companions for RunOnce / policy Run keys —
    /// pinned on the pure helper so the red state never touches the registry
    /// (the old inline branch wrote a live value when the branch was removed).
    #[test]
    fn startup_approved_mapping_skips_companionless_families() {
        assert!(super::startup_approved_key_for(
            r"HKLM64\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Explorer\Run"
        )
        .is_none());
        assert!(super::startup_approved_key_for(
            r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\RunOnce"
        )
        .is_none());
        assert_eq!(
            super::startup_approved_key_for(r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Run"),
            Some(r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run")
        );
    }

    #[test]
    fn system_scheduled_task_write_rejected() {
        let spy = crate::test_support::native_commands::Spy::new();
        let names = [
            r"\Microsoft\Windows\Defrag\ScheduledDefrag",
            r"Microsoft\Windows\Update",
            r"\Microsoft\Office\Office Automatic Updates",
            r"\Microsoft\EdgeUpdate\UpdateTask",
            "/Microsoft/OneDrive/Update",
        ];
        // Exercise the system-tree gate, not the earlier not-listed gate.
        // Only this test thread sees trusted system names. Never publish them
        // into the process-wide list another management test could consume.
        struct TrustGuard(Option<std::collections::HashSet<String>>);
        impl Drop for TrustGuard {
            fn drop(&mut self) {
                TASK_NAMES.with(|names| names.replace(self.0.take()));
            }
        }
        let _trust = TrustGuard(TASK_NAMES.with(|slot| {
            slot.replace(Some(
                names
                    .iter()
                    .map(|name| super::normalize_task_key(name))
                    .collect(),
            ))
        }));
        for name in names {
            let result = super::set_task_enabled(name, false);
            assert!(
                spy.calls().is_empty(),
                "system task reached native commands: {name}"
            );
            let err = result.unwrap_err();
            assert!(
                err.contains("protected_task"),
                "wrong gate for {name}: {err}"
            );
        }
        assert!(
            spy.calls().is_empty(),
            "system tasks reached native commands"
        );
    }

    #[test]
    fn approval_requires_the_listed_file_through_the_write() {
        for name in ["Example.cmd", "Example.lnk"] {
            for enabled in [true, false] {
                let tmp = crate::test_support::TempDir::new("startup-approval");
                let source = tmp.join(name);
                std::fs::write(&source, b"first").unwrap();
                let id = listed_file_id(&source).unwrap();
                let mut calls = 0;
                super::update_folder_entry(tmp.path(), name, enabled, Some(&id), |actual, on| {
                    assert_eq!((actual, on), (name, enabled));
                    assert!(std::fs::rename(&source, tmp.join("moved")).is_err());
                    calls += 1;
                    Ok(())
                })
                .unwrap();
                assert_eq!(calls, 1);
                std::fs::rename(&source, tmp.join("moved")).unwrap();
                for token in [Some(id.as_str()), None] {
                    assert!(super::update_folder_entry(
                        tmp.path(),
                        name,
                        enabled,
                        token,
                        |_, _| panic!()
                    )
                    .is_err());
                    std::fs::write(&source, b"replacement").unwrap();
                    assert!(super::update_folder_entry(
                        tmp.path(),
                        name,
                        enabled,
                        token,
                        |_, _| panic!()
                    )
                    .is_err());
                }
            }
        }
    }

    #[test]
    fn legacy_startup_restore_never_replaces_a_new_file() {
        use super::update_folder_entry;
        let tmp = crate::test_support::TempDir::new("startup-recovery");
        for name in ["Sample.lnk", "Sample.cmd"] {
            let legacy = format!("{name}.remova-disabled");
            let source = tmp.join(&legacy);
            let target = tmp.join(name);
            let restore = || {
                update_folder_entry(
                    tmp.path(),
                    &legacy,
                    true,
                    listed_file_id(&source).as_deref(),
                    |_, _| panic!("unexpected approval"),
                )
            };
            assert!(restore().is_err());
            std::fs::write(&source, b"original").unwrap();
            for other in [name.to_string(), name.to_uppercase()] {
                std::fs::write(tmp.join(&other), b"new").unwrap();
                assert!(restore().unwrap_err().contains("startup_conflict"));
                assert_eq!(std::fs::read(&source).unwrap(), b"original");
                assert_eq!(std::fs::read(&target).unwrap(), b"new");
                std::fs::remove_file(&target).unwrap();
            }
            {
                let _locked = crate::fsutil::pin_target_readonly(&source).unwrap();
                assert!(restore().is_err());
            }
            let calls = std::cell::Cell::new(0);
            let listed = listed_file_id(&source).unwrap();
            let other = tmp.join("replacement");
            std::fs::rename(&source, &other).unwrap();
            std::fs::write(&source, b"replaced").unwrap();
            for token in [None, Some(listed.as_str())] {
                assert!(
                    update_folder_entry(tmp.path(), &legacy, true, token, |_, _| panic!(
                        "wrong source approved"
                    ))
                    .unwrap_err()
                    .contains("startup_changed")
                );
                assert_eq!(std::fs::read(&source).unwrap(), b"replaced");
                assert!(!target.exists());
            }
            std::fs::remove_file(&source).unwrap();
            std::fs::rename(&other, &source).unwrap();
            update_folder_entry(tmp.path(), &legacy, true, Some(&listed), |actual, on| {
                assert!(on && actual == name);
                calls.set(calls.get() + 1);
                Ok(())
            })
            .unwrap();
            assert_eq!(calls.get(), 1);
            assert!(!source.exists());
            assert_eq!(std::fs::read(&target).unwrap(), b"original");
            assert!(restore().is_err());
        }
    }

    #[test]
    fn folder_startup_location_rejects_unknown_dir() {
        // FOLDER:: must not accept arbitrary directories.
        let loc = r"FOLDER::C:\Temp\NotStartup::evil.exe";
        let err = super::set_startup_enabled(loc, false).unwrap_err();
        assert!(
            err.contains("protected_registry") || err.contains("bad startup"),
            "got {err}"
        );
        let bad = r"FOLDER::missing-separators";
        assert!(super::set_startup_enabled(bad, false).is_err());
    }

    #[test]
    fn critical_services_rejected_by_manage() {
        let spy = crate::test_support::registry_mutations::Spy::new();
        for name in [
            "WinDefend",
            "windefend",
            "Appinfo",
            "DcomLaunch",
            "Power",
            "ProfSvc",
        ] {
            let result = super::set_service_start_disabled(name, true);
            assert!(
                spy.calls().is_empty(),
                "critical service reached registry transport: {name}"
            );
            assert!(
                result.unwrap_err().contains("protected"),
                "expected {name} to be protected"
            );
            let result = super::set_startup_enabled(&format!("SVC::{name}"), false);
            assert!(
                spy.calls().is_empty(),
                "critical startup service reached registry transport: {name}"
            );
            assert!(
                result.unwrap_err().contains("protected"),
                "expected SVC::{name} to be protected"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn list_startup_runs() {
        let items = super::list_startup_items().unwrap();
        for i in &items {
            assert!(i.location.contains("::"));
        }
        // Machine typically has more than one Run value or startup-folder entry.
        // Empty list is still valid on a locked-down VM, so only assert shape.
        assert!(items.len() < 10_000);
    }

    #[test]
    fn startup_folder_paths_nonempty_on_windows() {
        #[cfg(windows)]
        {
            assert!(!super::startup_folder_paths().is_empty());
        }
    }

    #[test]
    fn schtasks_verbose_csv_uses_taskname_column_not_hostname() {
        // HostName is col 0; TaskName is col 1 — regression for laptop-name-as-task bug.
        let header = r#""HostName","TaskName","Next Run Time","Status","Logon Mode","Last Run Time","Last Result","Author","Task To Run","Start In","Comment","Scheduled Task State""#;
        let row = r#""MYLAPTOP","\Vendor\Cleanup","N/A","Ready","Interactive only","N/A","0","Vendor","C:\tools\cleanup.exe","C:\","Cleanup temp","Enabled""#;
        let cols = super::split_csv_line(row);
        assert_eq!(cols.first().map(String::as_str), Some("MYLAPTOP"));
        assert_eq!(cols.get(1).map(String::as_str), Some(r"\Vendor\Cleanup"));
        assert_eq!(cols.get(3).map(String::as_str), Some("Ready"));
        assert_eq!(
            cols.get(8).map(String::as_str),
            Some(r"C:\tools\cleanup.exe")
        );
        let _ = header;
    }

    /// unknown/localized-off statuses must not display as enabled.
    #[test]
    fn task_status_inverted_to_enabled_markers() {
        // Known-active statuses across the common locales.
        assert!(super::task_status_enabled("Ready"));
        assert!(super::task_status_enabled("Running"));
        assert!(super::task_status_enabled("就绪"));
        assert!(super::task_status_enabled("正在运行"));
        assert!(super::task_status_enabled("Bereit"));
        // Disabled / unknown / empty → false, even on locales the table lacks.
        assert!(!super::task_status_enabled("Disabled"));
        assert!(!super::task_status_enabled("已禁用"));
        assert!(!super::task_status_enabled("無効")); // ja — not in any old deny-list
        assert!(!super::task_status_enabled("Desabilitada")); // pt
        assert!(!super::task_status_enabled(""));
        assert!(!super::task_status_enabled("Queued"));
    }

    /// installmon shares this list — cover 32-bit Run, RunOnce, Policies.
    #[test]
    fn run_key_paths_covers_all_views() {
        let keys = super::run_key_paths();
        assert!(keys
            .iter()
            .any(|k| k.contains("HKLM32") && k.ends_with(r"\Run")));
        assert!(keys.iter().any(|k| k.ends_with(r"\RunOnce")));
        assert!(keys.iter().any(|k| k.contains(r"Policies\Explorer\Run")));
        assert_eq!(keys.len(), super::RUN_KEYS.len());
    }

    #[cfg(windows)]
    #[test]
    fn startup_folder_approved_fixture_matches_complete_filenames() {
        use std::process::Command;

        struct Fixture(String);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = Command::new(crate::regops::sys_tool("reg.exe"))
                    .args(["delete", &self.0, "/f"])
                    .output();
            }
        }

        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let fixture = Fixture(format!(
            r"HKCU\Software\RemovaTest-{}-{nonce}",
            std::process::id()
        ));
        for (name, data) in [
            ("Disabled Tool.lnk", "03000000"),
            ("Enabled Tool.lnk", "02000000"),
        ] {
            let status = Command::new(crate::regops::sys_tool("reg.exe"))
                .args([
                    "add",
                    &fixture.0,
                    "/v",
                    name,
                    "/t",
                    "REG_BINARY",
                    "/d",
                    data,
                    "/f",
                ])
                .output()
                .unwrap();
            assert!(
                status.status.success(),
                "{}",
                String::from_utf8_lossy(&status.stderr)
            );
        }
        let (_, mut names) = crate::regscan::snapshot_names(&fixture.0).unwrap();
        names.sort();
        assert_eq!(names, ["Disabled Tool.lnk", "Enabled Tool.lnk"]);
        assert_eq!(
            super::startup_folder_enabled_at(&fixture.0, "Disabled Tool.lnk"),
            Some(false)
        );
        assert_eq!(
            super::startup_folder_enabled_at(&fixture.0, "Enabled Tool.lnk"),
            Some(true)
        );
        assert_eq!(
            super::startup_folder_enabled_at(&fixture.0, "Disabled Tool"),
            None
        );
    }

    /// Optional observation of flags written by Explorer on this machine.
    #[cfg(windows)]
    #[test]
    #[ignore = "read-only observation: run with --ignored --nocapture"]
    fn observe_startup_folder_approved_values() {
        let (_, names) = match crate::regscan::snapshot_names(super::STARTUP_FOLDER_APPROVED_KEY) {
            Ok(values) => values,
            Err(error) => {
                eprintln!("not observed: StartupFolder could not be read ({error:?})");
                return;
            }
        };
        if names.is_empty() {
            eprintln!("not observed: no StartupFolder samples");
            return;
        }
        for name in &names {
            assert!(name.contains('.'), "expected a filename with extension");
            assert!(
                super::startup_folder_enabled(name).is_some(),
                "flag must be binary"
            );
        }
        eprintln!("observed {} StartupFolder flags", names.len());
    }
}
