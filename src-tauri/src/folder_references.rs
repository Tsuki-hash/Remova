//! Read-only directory references. Results never authorize cleanup.

use std::path::Path;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::{apps, fsutil, regops, regscan, scan_task};

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Source {
    Installation,
    Shortcut,
    Service,
}

#[derive(Serialize)]
struct Reference {
    source: Source,
    name: String,
    location: String,
    target: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    app_source: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct FolderReferences {
    references: Vec<Reference>,
    incomplete: Vec<Source>,
    omitted: usize,
}

#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum InspectionOutcome {
    Complete(FolderReferences),
    Cancelled { checked: Vec<Source> },
}

// The input may use a local DOS prefix. Never promote UNC, device names
// or parent traversal into a drive path by canonicalizing them.
fn local_spelling(path: &str) -> Option<String> {
    let raw = path.trim().trim_matches('"').trim().replace('/', "\\");
    let local = [r"\\?\", r"\??\", r"\\.\"]
        .into_iter()
        .find_map(|prefix| raw.strip_prefix(prefix))
        .unwrap_or(&raw);
    if local.starts_with(r"\\")
        || local
            .get(..4)
            .is_some_and(|v| v.eq_ignore_ascii_case(r"unc\"))
    {
        return None;
    }
    Some(local.to_string())
}

// Only compare absolute local evidence. Do not rewrite the displayed registration.
fn key(path: &str) -> Option<String> {
    let raw = local_spelling(path)?;
    let (drive, rest) = raw.split_at_checked(3)?;
    if !drive.as_bytes()[0].is_ascii_alphabetic() || &drive.as_bytes()[1..] != b":\\" {
        return None;
    }
    for part in rest.trim_end_matches('\\').split('\\') {
        if part.trim_end() == ".."
            || part.contains([':', '%'])
            || part.chars().any(char::is_control)
        {
            return None;
        }
    }
    let key = fsutil::path_key(Path::new(&raw))?;
    crate::ignore::try_location_key(&key)
}

fn contains(root: &str, value: &str) -> bool {
    value == root
        || value
            .strip_prefix(root)
            .is_some_and(|tail| tail.starts_with('\\'))
}

#[cfg(windows)]
pub(crate) fn pick_folder(owner: isize) -> Result<Option<String>, String> {
    use windows::core::HRESULT;
    use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileOpenDialog, FOS_DONTADDTORECENT, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR,
        FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
    };

    const PICK_FAILED: &str = "folder:picker_unavailable";
    static ACTIVE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _active = ACTIVE.try_lock().map_err(|_| PICK_FAILED)?;
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }

    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|_| PICK_FAILED)?;
        let _apartment = Apartment;
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
            .map_err(|_| PICK_FAILED)?;
        let options = dialog.GetOptions().map_err(|_| PICK_FAILED)?;
        dialog
            .SetOptions(
                options
                    | FOS_PICKFOLDERS
                    | FOS_FORCEFILESYSTEM
                    | FOS_PATHMUSTEXIST
                    | FOS_NOCHANGEDIR
                    | FOS_DONTADDTORECENT,
            )
            .map_err(|_| PICK_FAILED)?;
        match dialog.Show(HWND(owner as *mut std::ffi::c_void)) {
            Ok(()) => {}
            Err(error) if error.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => {
                return Ok(None)
            }
            Err(_) => return Err(PICK_FAILED.into()),
        }
        let item = dialog.GetResult().map_err(|_| PICK_FAILED)?;
        let raw = item
            .GetDisplayName(SIGDN_FILESYSPATH)
            .map_err(|_| PICK_FAILED)?;
        let path = raw.to_string();
        CoTaskMemFree(Some(raw.0.cast()));
        Ok(Some(path.map_err(|_| PICK_FAILED)?))
    }
}

pub(crate) fn inspect_scoped(path: &str, scan_id: u32) -> Result<InspectionOutcome, String> {
    let mut checked = Vec::new();
    match scan_task::run_scoped(scan_id, "folder-references", || inspect(path, &mut checked)) {
        Ok(result) => result.map(InspectionOutcome::Complete),
        Err(error) if error == "scan:cancelled" => Ok(InspectionOutcome::Cancelled { checked }),
        Err(error) => Err(error),
    }
}

/// Window results already show visible owners from the unmerged registration scan.
/// Add only service and shortcut evidence here, without publishing a folder scan.
pub(crate) fn for_window(
    path: &str,
    rules: &crate::ignore::IgnoreList,
) -> Result<FolderReferences, String> {
    let root = key(path).ok_or("folder:unavailable")?;
    if crate::ignore::should_skip_leftover_path(rules, path)
        || !fsutil::local_scan_is_dir(Path::new(path))
    {
        return Err("folder:unavailable".into());
    }
    inspect_sources_scoped(
        &root,
        &mut Vec::new(),
        &[Source::Service, Source::Shortcut],
        Some(rules),
    )
}

fn inspect(path: &str, checked: &mut Vec<Source>) -> Result<FolderReferences, String> {
    let path = path.trim();
    let root = key(path).ok_or("folder:unavailable")?;
    if !fsutil::local_scan_is_dir(Path::new(path)) {
        return Err("folder:unavailable".into());
    }
    inspect_sources(
        &root,
        checked,
        &[Source::Installation, Source::Service, Source::Shortcut],
    )
}

fn inspect_sources(
    root: &str,
    checked: &mut Vec<Source>,
    sources: &[Source],
) -> Result<FolderReferences, String> {
    let rules = crate::ignore::load_checked().ok();
    inspect_sources_scoped(root, checked, sources, rules.as_ref())
}

fn inspect_sources_scoped(
    root: &str,
    checked: &mut Vec<Source>,
    sources: &[Source],
    rules: Option<&crate::ignore::IgnoreList>,
) -> Result<FolderReferences, String> {
    let mut references = Vec::new();
    let mut incomplete = Vec::new();
    let mut omitted = 0;
    const MAX_PER_SOURCE: usize = 100;
    for &source in sources {
        if !scan_task::checkpoint("folder-references", references.len()) {
            return Err("scan:cancelled".into());
        }
        let mut count = 0;
        let mut resolved = rules.is_some();
        let mut add =
            |name: String, location: String, target: String, app_source, publisher: &str| {
                let expanded = regops::expand_env_string(&target);
                let Some(target_key) = key(&expanded) else {
                    if !target.trim().is_empty() && local_spelling(&expanded).is_some() {
                        resolved = false;
                    }
                    return;
                };
                let related = contains(root, &target_key)
                    || matches!(source, Source::Installation) && contains(&target_key, root);
                if !related {
                    return;
                }
                if rules.is_none_or(|list| {
                    crate::ignore::is_app_ignored(list, &name, publisher, &target)
                        || crate::ignore::is_path_ignored(list, &location)
                }) {
                    omitted += 1;
                    return;
                }
                count += 1;
                if count <= MAX_PER_SOURCE {
                    references.push(Reference {
                        source,
                        name,
                        location,
                        target,
                        app_source,
                    });
                }
            };
        let complete = match source {
            Source::Installation => {
                let (registrations, completeness) = apps::scan_install_registrations();
                for app in registrations {
                    if scan_task::cancelled() {
                        return Err("scan:cancelled".into());
                    }
                    let name = if app.name.trim().is_empty() {
                        app.registry_key
                            .rsplit('\\')
                            .next()
                            .unwrap_or_default()
                            .to_owned()
                    } else {
                        app.name
                    };
                    add(
                        name,
                        app.registry_key,
                        app.install_location,
                        Some(app.source),
                        &app.publisher,
                    );
                }
                completeness.status == crate::scan_contract::ScanStatus::Complete
            }
            Source::Service => services(&mut |n, l, t, s| add(n, l, t, s, "")),
            Source::Shortcut => shortcuts(&mut |n, l, t, s| add(n, l, t, s, "")),
        };
        omitted += count.saturating_sub(MAX_PER_SOURCE);
        if complete && resolved {
            checked.push(source);
        } else {
            incomplete.push(source);
        }
    }
    if scan_task::cancelled() {
        return Err("scan:cancelled".into());
    }
    Ok(FolderReferences {
        references,
        incomplete,
        omitted,
    })
}

#[cfg(windows)]
fn services(add: &mut impl FnMut(String, String, String, Option<String>)) -> bool {
    const ROOT: &str = r"HKLM64\SYSTEM\CurrentControlSet\Services";
    let Ok((names, _)) = regscan::snapshot_names(ROOT) else {
        return false;
    };
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut complete = true;
    for name in names {
        if scan_task::cancelled() || Instant::now() >= deadline {
            return false;
        }
        let location = format!(r"{ROOT}\{name}");
        match regops::read_reg_value_bytes(&location, "ImagePath") {
            Ok(Some((data, 1 | 2))) if data.len() % 2 == 0 => {
                let command = fsutil::wstring_from_reg_data(&data);
                if let Some(program) = crate::scanner::reg_scans::service_image_exe(&command)
                    .and_then(|path| path.into_os_string().into_string().ok())
                {
                    let label = regscan::read_string(&location, "DisplayName")
                        .filter(|value| !value.is_empty() && !value.starts_with('@'))
                        .unwrap_or(name);
                    add(label, location, program, None);
                }
            }
            Ok(None) => (),
            _ => complete = false,
        }
    }
    complete
}

#[cfg(windows)]
fn shortcuts(add: &mut impl FnMut(String, String, String, Option<String>)) -> bool {
    use windows::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    };
    use windows::Win32::UI::Shell::{
        FOLDERID_CommonStartMenu, FOLDERID_Desktop, FOLDERID_PublicDesktop, FOLDERID_StartMenu,
    };
    let mut complete = true;
    let mut dirs = Vec::new();
    for id in [
        FOLDERID_Desktop,
        FOLDERID_StartMenu,
        FOLDERID_PublicDesktop,
        FOLDERID_CommonStartMenu,
    ] {
        if let Some(path) = crate::sysops::known_folder(&id) {
            dirs.push((path, 0));
        } else {
            complete = false;
        }
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut remaining = 4096usize;
    let mut seen = std::collections::HashSet::new();
    while let Some((dir, depth)) = dirs.pop() {
        if scan_task::cancelled() || Instant::now() >= deadline || remaining == 0 {
            return false;
        }
        let Ok((entries, capped)) = fsutil::read_local_directory_entries(&dir, deadline) else {
            complete = false;
            continue;
        };
        complete &= !capped;
        for (name, attrs) in entries {
            if scan_task::cancelled() || Instant::now() >= deadline || remaining == 0 {
                return false;
            }
            remaining -= 1;
            let path = dir.join(name);
            if attrs & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
                complete = false;
            } else if attrs & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
                if depth < 8 {
                    dirs.push((path, depth + 1));
                } else {
                    complete = false;
                }
            } else if path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
            {
                let Some(location) = path.to_str() else {
                    complete = false;
                    continue;
                };
                if !seen.insert(fsutil::path_key(&path)) {
                    continue;
                }
                if let Some(target) = crate::manage::presentation::shortcut_target(&path) {
                    let label = path
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    add(label, location.to_owned(), target, None);
                } else {
                    complete = false;
                }
            }
        }
    }
    complete
}

#[cfg(not(windows))]
fn services(_add: &mut impl FnMut(String, String, String, Option<String>)) -> bool {
    false
}

#[cfg(not(windows))]
fn shortcuts(_add: &mut impl FnMut(String, String, String, Option<String>)) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cancelled_reservation_reports_no_checked_sources() {
        let scan = scan_task::begin().unwrap();
        assert!(scan_task::cancel(scan).unwrap());
        let result = inspect_scoped("", scan).unwrap();
        assert_eq!(
            serde_json::to_value(result).unwrap(),
            serde_json::json!({ "checked": [] })
        );
    }

    #[test]
    fn installation_references_include_distinct_roots_and_unnamed_registrations() {
        use crate::scan_contract::{ScanCompleteness, ScanStatus};
        let guid = "{11111111-1111-1111-1111-111111111111}";
        let primary = apps::InstalledApp {
            name: "Editor".into(),
            version: "1".into(),
            publisher: "Vendor".into(),
            install_location: r"C:\Primary".into(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            source: "HKLM64".into(),
            registry_key: format!(r"HKLM64\Uninstall\{guid}"),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        };
        let alternate = apps::InstalledApp {
            install_location: r"D:\Apps\Alternate".into(),
            source: "HKLM32".into(),
            registry_key: format!(r"HKLM32\Uninstall\{guid}"),
            ..primary.clone()
        };
        let unnamed = apps::InstalledApp {
            name: "  ".into(),
            install_location: r"D:\Apps\Component".into(),
            source: "HKCU".into(),
            registry_key: r"HKCU\Uninstall\Component".into(),
            ..primary.clone()
        };
        let expected = serde_json::json!([
            { "source": "installation", "name": "Editor", "app_source": "HKLM32",
              "location": alternate.registry_key, "target": alternate.install_location },
            { "source": "installation", "name": "Component", "app_source": "HKCU",
              "location": unnamed.registry_key, "target": unnamed.install_location }
        ]);
        for status in [ScanStatus::Complete, ScanStatus::Partial] {
            let rows = vec![primary.clone(), alternate.clone(), unnamed.clone()];
            let _fixture = apps::inventory_test_support::use_source(move || {
                (
                    rows.clone(),
                    ScanCompleteness {
                        status,
                        ..ScanCompleteness::complete()
                    },
                )
            });
            // The same product code at two different roots is ambiguous.
            // Neither installation may mask the other's ownership.
            let owners = apps::scan_install_owners();
            assert_eq!(owners.apps.len(), 2);
            assert!(owners
                .apps
                .iter()
                .any(|a| a.registry_key == primary.registry_key));
            assert!(owners
                .apps
                .iter()
                .any(|a| a.registry_key == alternate.registry_key));
            let mut checked = Vec::new();
            let result = inspect_sources_scoped(
                &key(r"d:\apps").unwrap(),
                &mut checked,
                &[Source::Installation],
                Some(&crate::ignore::IgnoreList::default()),
            )
            .unwrap();
            let result = serde_json::to_value(result).unwrap();
            assert_eq!(result["references"], expected);
            assert_eq!(result["omitted"], 0);
            if status == ScanStatus::Complete {
                assert_eq!(result["incomplete"], serde_json::json!([]));
                assert!(matches!(checked.as_slice(), [Source::Installation]));
            } else {
                assert_eq!(result["incomplete"], serde_json::json!(["installation"]));
                assert!(checked.is_empty());
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn registration_references_resolve_aliases_and_hide_private_rows() {
        let _guard = crate::test_support::EnvLock::new();
        let root = crate::test_support::TempDir::new("reference-alias");
        let dir = root.join("Alias Installation Fixture");
        std::fs::create_dir(&dir).unwrap();
        let _env = crate::test_support::EnvVar::set("REMOVA_REFERENCE_ROOT", root.as_os_str());
        let full = dir.display().to_string();
        let short = fsutil::short_path_form(&dir).unwrap_or_else(|| full.clone());
        let var = r#""%REMOVA_REFERENCE_ROOT%\Alias Installation Fixture""#.to_string();
        let file = root.join("rules.json");
        let read = |query: &str, location: &str| {
            let app = apps::InstalledApp {
                name: "Private App".into(),
                version: "1".into(),
                publisher: "Private Company".into(),
                install_location: location.into(),
                uninstall_string: "fixture.exe".into(),
                quiet_uninstall_string: String::new(),
                source: "HKCU".into(),
                registry_key: r"HKCU\PrivateKey".into(),
                estimated_size_kb: 0,
                install_date: String::new(),
                display_icon: String::new(),
            };
            let _inventory = apps::inventory_test_support::use_source(move || {
                (
                    vec![app.clone()],
                    crate::scan_contract::ScanCompleteness::complete(),
                )
            });
            inspect_sources(&key(query).unwrap(), &mut vec![], &[Source::Installation]).unwrap()
        };
        crate::ignore::with_test_ignore_path(file.clone(), || {
            crate::ignore::save(&Default::default()).unwrap();
            if short != full {
                assert_eq!(
                    fsutil::local_directory_id(&dir).unwrap(),
                    fsutil::local_directory_id(Path::new(&short)).unwrap()
                );
                eprintln!("Directory reference fixture has a verified alias");
            }
            let dotted = format!(r"{}\.\Alias Installation Fixture", root.display());
            let prefixed = format!(r"\\?\{full}");
            for (query, loc) in [
                (&full, &full),
                (&full, &var),
                (&short, &full),
                (&full, &short),
                (&full, &dotted),
                (&full, &prefixed),
            ] {
                let result = read(query, loc);
                assert_eq!(result.references.len(), 1, "{loc}");
                assert_eq!(&result.references[0].target, loc);
                assert!(result.incomplete.is_empty());
            }
            for invalid in [format!(r"{full}\..\other"), format!(r"{full}:stream")] {
                let result = read(&full, &invalid);
                assert!(result.references.is_empty());
                assert!(!result.incomplete.is_empty());
            }
            let external = read(&full, r"\\server\outside\share");
            assert!(external.references.is_empty() && external.incomplete.is_empty());
            assert!(read(&full, &format!("{full}Other")).references.is_empty());
            assert!(!read(&full, r"%REMOVA_MISSING_REFERENCE_VAR%\Unverified")
                .incomplete
                .is_empty());
            for mode in ["name", "path", "publisher", "unreadable"] {
                let mut rules = crate::ignore::IgnoreList::default();
                match mode {
                    "name" => rules.names.push("Private App".into()),
                    "path" => rules.paths.push(full.clone()),
                    "publisher" => rules.publishers.push("Private Company".into()),
                    _ => (),
                }
                crate::ignore::save(&rules).unwrap();
                if mode == "unreadable" {
                    std::fs::write(&file, b"{").unwrap();
                }
                let result = read(&full, &var);
                assert!(result.references.is_empty());
                assert_eq!(result.omitted, 1);
                assert!(!serde_json::to_string(&result).unwrap().contains("Private"));
            }
        });
    }

    #[test]
    fn references_require_an_absolute_local_path_and_a_directory_boundary() {
        let root = key(r"D:\Apps\Editor").unwrap();
        assert!(contains(
            &root,
            &key(r"d:/APPS/editor/updater.exe").unwrap()
        ));
        assert!(!contains(
            &root,
            &key(r"D:\Apps\Editor2\updater.exe").unwrap()
        ));
        for path in [
            r"\\server\share\Editor",
            r"D:\Apps\..\Editor",
            r"D:Editor",
            r"D:\Editor:stream",
            "目录\\编辑器",
        ] {
            assert!(key(path).is_none(), "{path}");
        }
    }
}
