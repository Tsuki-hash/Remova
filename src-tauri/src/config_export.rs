//! Pre-uninstall export. The grant for the vendor and the grant to save
//! shortcuts have distinct lifetimes and can never be redeemed together.
use crate::{
    apps::{self, InstalledApp},
    executor::{self, dispatch},
    fsutil, inventory,
    protection::{same_registration, vendor},
    safe_copy::{self, Destination, Operation},
    sysops,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};
use windows::Win32::UI::Shell::{FOLDERID_Profile, FOLDERID_RoamingAppData};

#[cfg(test)]
mod tests;

const UNSUPPORTED: &str = "config:unsupported";
const ABSENT: &str = "config:missing";
const AMBIGUOUS: &str = "config:shared";
const STALE: &str = "config:stale";
const READ: &str = "config:read";
const MAX_CONFIG: u64 = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Editor {
    Code,
    Notepad,
}
fn editor(app: &InstalledApp) -> Option<Editor> {
    if !matches!(app.source.as_str(), "HKCU" | "HKLM32" | "HKLM64") || app.version.is_empty() {
        return None;
    }
    match (app.name.as_str(), app.publisher.as_str()) {
        (
            "Microsoft Visual Studio Code" | "Microsoft Visual Studio Code (User)",
            "Microsoft Corporation",
        ) => Some(Editor::Code),
        (
            "Notepad++"
            | "Notepad++ (64-bit x64)"
            | "Notepad++ (32-bit x86)"
            | "Notepad++ (ARM 64-bit)",
            "Notepad++ Team",
        ) => Some(Editor::Notepad),
        _ => None,
    }
}
pub(crate) fn is_code(app: &InstalledApp) -> bool {
    editor(app) == Some(Editor::Code)
}
pub(crate) fn supports(app: &InstalledApp) -> bool {
    editor(app).is_some()
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Selection {
    install: PathBuf,
    image: (u64, [u8; 16]),
    file: PathBuf,
    file_id: (u64, [u8; 16]),
    modified: std::time::SystemTime,
    len: u64,
    name: &'static str,
    profile: PathBuf,
}

fn resolve(app: &InstalledApp, rows: &[InstalledApp], roaming: &Path) -> Result<Selection, String> {
    let kind = editor(app).ok_or(UNSUPPORTED)?;
    let (image, marker, profile, name, redirect) = match kind {
        Editor::Code => (
            "Code.exe",
            "data",
            "Code/User",
            "keybindings.json",
            "profiles",
        ),
        Editor::Notepad => (
            "notepad++.exe",
            "doLocalConf.xml",
            "Notepad++",
            "shortcuts.xml",
            "cloud",
        ),
    };
    if rows.iter().filter(|x| same_registration(x, app)).count() != 1
        || rows.iter().any(|other| {
            !same_registration(other, app)
                && !inventory::duplicate_views(other, app)
                && (other.name.eq_ignore_ascii_case(&app.name)
                    || editor(other) == Some(kind)
                    || other
                        .display_icon
                        .to_lowercase()
                        .ends_with(&format!("\\{}", image.to_lowercase())))
        })
    {
        return Err(AMBIGUOUS.into());
    }
    let install = if !app.install_location.trim().is_empty() {
        PathBuf::from(app.install_location.trim_matches('"'))
    } else if kind == Editor::Notepad {
        // Notepad++ registers DisplayIcon and a quoted uninstaller but can
        // omit InstallLocation. Both must resolve to the same installation.
        let icon = Path::new(app.display_icon.trim_matches('"'));
        let parent = icon.parent().ok_or(UNSUPPORTED)?;
        if !icon
            .file_name()
            .and_then(|v| v.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case(image))
            || !app
                .uninstall_string
                .trim()
                .trim_matches('"')
                .eq_ignore_ascii_case(parent.join("uninstall.exe").to_str().ok_or(UNSUPPORTED)?)
        {
            return Err(UNSUPPORTED.into());
        }
        parent.to_path_buf()
    } else {
        return Err(UNSUPPORTED.into());
    };
    let exe = fsutil::open_local_regular_file(&install.join(image)).map_err(|_| READ)?;
    if fsutil::local_scan_exists(&install.join(marker)).map_err(|_| READ)? {
        return Err(UNSUPPORTED.into());
    }
    let profile = roaming.join(profile);
    let profiles = profile.join(redirect);
    if fsutil::local_scan_exists(&profiles).map_err(|_| READ)? {
        let extras = fsutil::read_local_entry_names(&profiles, 1).map_err(|_| READ)?;
        if !extras.is_empty() {
            return Err(AMBIGUOUS.into());
        }
    }
    let file = profile.join(name);
    let (_parents, leaf) = fsutil::open_local_scan_leaf(&file, 0x80, 1).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            ABSENT
        } else {
            READ
        }
    })?;
    let meta = fsutil::pin_metadata(&leaf).map_err(|_| READ)?;
    if !meta.is_file()
        || fsutil::is_reparse_metadata(&meta)
        || leaf.file_link_count().map_err(|_| READ)? != 1
        || meta.len() > MAX_CONFIG
        || crate::migrate::source_encrypted(&meta)
    {
        return Err(UNSUPPORTED.into());
    }
    Ok(Selection {
        install,
        profile,
        file,
        name,
        len: meta.len(),
        modified: meta.modified().map_err(|_| READ)?,
        image: fsutil::object_identity(&exe).map_err(|_| READ)?,
        file_id: fsutil::object_identity(&leaf).map_err(|_| READ)?,
    })
}

#[derive(Clone, PartialEq, Eq)]
struct Binding {
    selected: Selection,
    stamp: u64,
    sid: String,
    rules: String,
}

fn live(app: &InstalledApp) -> Result<Binding, String> {
    let sid = safe_copy::interactive_account()?;
    let stamp = apps::registration_stamp(app).ok_or(STALE)?;
    let (ignore, rules) = inventory::visibility()?;
    crate::ignore::require_visible_app(&ignore, app)?;
    let (rows, state) = apps::scan_install_registrations();
    if state.status != crate::scan_contract::ScanStatus::Complete || !state.failed_roots.is_empty()
    {
        return Err(READ.into());
    }
    let roaming = sysops::lookup_known_folder(&FOLDERID_RoamingAppData).ok_or(READ)?;
    let profile = sysops::lookup_known_folder(&FOLDERID_Profile).ok_or(READ)?;
    if !roaming.starts_with(&profile) {
        return Err(AMBIGUOUS.into());
    }
    let selected = resolve(app, &rows, &roaming)?;
    if crate::ignore::should_skip_leftover_path(&ignore, selected.file.to_str().ok_or(READ)?)
        || apps::registration_stamp(app) != Some(stamp)
    {
        return Err(STALE.into());
    }
    Ok(Binding {
        selected,
        stamp,
        sid,
        rules,
    })
}

struct Pause {
    id: String,
    app: InstalledApp,
    binding: Binding,
    since: Instant,
    claimed: bool,
}
static PAUSE: Mutex<Option<Pause>> = Mutex::new(None);
static EPOCH: AtomicU64 = AtomicU64::new(0);

pub(crate) fn paused() -> bool {
    let Ok(mut slot) = PAUSE.lock() else {
        return true;
    };
    if slot
        .as_ref()
        .is_some_and(|p| p.since.elapsed() >= Duration::from_secs(300))
    {
        *slot = None;
    }
    slot.is_some()
}
pub(crate) fn revision() -> Result<u64, String> {
    let epoch = EPOCH.load(Ordering::Acquire);
    if paused() {
        return Err(STALE.into());
    }
    Ok(epoch)
}

#[derive(serde::Serialize)]
pub(crate) struct Preview {
    id: String,
    name: &'static str,
    bytes: u64,
}

#[tauri::command]
pub(crate) async fn preview_config_export(
    app: InstalledApp,
    vendor_review: Option<String>,
    batch_stamp: Option<String>,
) -> Result<Preview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        // Both uninstall paths already hold this lock until dispatch has been
        // recorded. A losing export must never promise a pre-uninstall copy.
        let _lock = executor::CLEANUP_LOCK.try_lock().map_err(|_| "copy:busy")?;
        if paused()
            || dispatch::waiting()
            || executor::reboot::any_pending()
            || executor::uninstall_review::has_review(&app)
        {
            return Err(STALE.into());
        }
        let current = apps::trusted_app(&app)
            .filter(|a| same_registration(a, &app))
            .ok_or(STALE)?;
        let stamp = apps::registration_stamp(&current).ok_or(STALE)?;
        match (vendor_review.as_deref(), batch_stamp.as_deref()) {
            (Some(id), None) => {
                if vendor::validate(&current, Some(id), true)? != stamp {
                    return Err(STALE.into());
                }
            }
            (None, Some(id)) => dispatch::check_handoff(&current, Some(id), true)?,
            _ => return Err(STALE.into()),
        }
        // Even if the configuration is missing or unreadable the user
        // has left the old confirmation. Never restore either grant.
        dispatch::revoke_handoffs()?;
        EPOCH.fetch_add(1, Ordering::AcqRel);
        vendor::retire_review()?;
        let binding = live(&current)?;
        if binding.stamp != stamp {
            return Err(STALE.into());
        }
        let id = inventory::token()?;
        let preview = Preview {
            id: id.clone(),
            name: binding.selected.name,
            bytes: binding.selected.len,
        };
        *PAUSE.lock().map_err(|_| STALE)? = Some(Pause {
            id,
            app: current,
            binding,
            since: Instant::now(),
            claimed: false,
        });
        EPOCH.fetch_add(1, Ordering::AcqRel);
        vendor::retire_review()?;
        Ok(preview)
    })
    .await
    .map_err(|_| STALE)?
}

#[tauri::command]
pub(crate) fn close_config_export(preview_id: String) {
    if let Ok(mut slot) = PAUSE.lock() {
        if slot.as_ref().is_some_and(|p| p.id == preview_id) {
            *slot = None;
        }
    }
}

#[tauri::command]
pub(crate) async fn export_config(
    window: tauri::WebviewWindow,
    preview_id: String,
    selected: String,
    operation_id: String,
) -> Result<safe_copy::Report, String> {
    let owner = window.hwnd().map_err(|_| READ)?.0 as isize;
    let operation = Operation::begin("config", &operation_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let (app, binding) = {
            let mut slot = PAUSE.lock().map_err(|_| STALE)?;
            let p = slot
                .as_mut()
                .filter(|p| {
                    p.id == preview_id
                        && !p.claimed
                        && p.binding.selected.name == selected
                        && p.since.elapsed() < Duration::from_secs(300)
                })
                .ok_or(STALE)?;
            p.claimed = true;
            (p.app.clone(), p.binding.clone())
        };
        let dest = Destination::pick(owner, &binding.sid)?;
        operation.locked(|| {
            let check = || {
                if executor::reboot::any_pending()
                    || live(&app)? != binding
                    || !PAUSE.lock().map_err(|_| STALE)?.as_ref().is_some_and(|p| {
                        p.id == preview_id && p.since.elapsed() < Duration::from_secs(300)
                    })
                {
                    return Err(STALE.into());
                }
                Ok(())
            };
            check()?;
            let info = &binding.selected;
            let src = safe_copy::Source::inspect(info.file.clone(), selected, None)?;
            if !src.matches(info.file_id, info.len) {
                return Err(STALE.into());
            }
            Ok(safe_copy::save(
                &dest,
                &[src],
                &[info.install.clone(), info.profile.clone()],
                check,
                || operation.stopped(),
            ))
        })
    })
    .await
    .map_err(|_| "copy:unknown")?
}
