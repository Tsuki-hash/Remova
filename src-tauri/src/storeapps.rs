//! Enumerate Microsoft Store / MSIX packages via WinRT PackageManager.

use crate::apps::InstalledApp;

#[cfg(windows)]
pub(crate) struct WinRt(bool);

#[cfg(windows)]
impl WinRt {
    pub(crate) fn init() -> Option<Self> {
        use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
        use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

        let init = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        if init
            .as_ref()
            .is_err_and(|err| err.code() != RPC_E_CHANGED_MODE)
        {
            return None;
        }
        Some(Self(init.is_ok()))
    }
}

#[cfg(windows)]
impl Drop for WinRt {
    fn drop(&mut self) {
        if self.0 {
            unsafe { windows::Win32::System::WinRT::RoUninitialize() };
        }
    }
}

/// Query the current user's family so a concurrent package update is not
/// mistaken for disappearance of the app. Resource and framework packages
/// can remain without a runnable app in that family.
#[cfg(windows)]
pub(crate) fn package_family_present(full_name: &str) -> Option<bool> {
    use windows::core::HSTRING;
    use windows::Management::Deployment::PackageManager;

    let mut parts = full_name.split('_');
    let name = parts.next().filter(|name| !name.is_empty())?;
    let publisher = parts.nth(3).filter(|publisher| !publisher.is_empty())?;
    if parts.next().is_some() {
        return None;
    }
    let _winrt = WinRt::init()?;
    let pm = PackageManager::new().ok()?;
    let family = HSTRING::from(format!("{name}_{publisher}"));
    let cursor = pm
        .FindPackagesByUserSecurityIdPackageFamilyName(&HSTRING::new(), &family)
        .and_then(|packages| packages.First())
        .ok()?;
    while cursor.HasCurrent().ok()? {
        let package = cursor.Current().ok()?;
        if !package.IsResourcePackage().ok()? && !package.IsFramework().ok()? {
            return Some(true);
        }
        cursor.MoveNext().ok()?;
    }
    Some(false)
}

/// Critical / framework package name prefixes that must never be offered for uninstall.
const BLOCKED_PREFIXES: &[&str] = &[
    "Microsoft.Windows.",
    "Microsoft.VCLibs.",
    "Microsoft.NET.",
    "Microsoft.UI.Xaml.",
    "Microsoft.Services.Store.Engagement",
    "Microsoft.WindowsStore",
    "Microsoft.DesktopAppInstaller",
    "Microsoft.WinAppRuntime",
    "Microsoft.WindowsAppRuntime",
    "MicrosoftCorporationII.WinAppRuntime",
    "Windows.",
];

fn is_blocked_package(name: &str) -> bool {
    let n = name.trim();
    if n.is_empty() {
        return true;
    }
    if BLOCKED_PREFIXES.iter().any(|p| n.starts_with(p)) {
        return true;
    }
    // System apps often use GUID-like package names.
    if n.len() == 36 && n.chars().filter(|c| *c == '-').count() == 4 {
        return true;
    }
    if n.starts_with("Microsoft.WinAppRuntime") || n.contains("WinAppRuntime") {
        return true;
    }
    false
}

fn is_system_install_path(path: &str) -> bool {
    let p = path.replace('/', "\\").to_lowercase();
    p.contains("\\windows\\systemapps\\") || p.contains("\\windows\\immersivecontrolpanel")
}

pub fn scan_store_apps() -> Vec<InstalledApp> {
    scan_store_apps_with_completeness().0
}

#[cfg(windows)]
pub(crate) fn scan_store_apps_with_completeness() -> (Vec<InstalledApp>, bool) {
    scan_with_dates(|_, _| {})
}

pub(crate) fn registration_stamp(app: &InstalledApp) -> Option<u64> {
    let mut matches = Vec::new();
    let (_, complete) = scan_with_dates(|row, time| {
        if crate::protection::same_registration(row, app) {
            matches.push(time);
        }
    });
    unique_install_time(&matches, complete)
}

fn unique_install_time(matches: &[Option<i64>], complete: bool) -> Option<u64> {
    match matches {
        [Some(time)] if complete && *time > 0 => Some(*time as u64),
        _ => None,
    }
}

fn scan_with_dates(
    mut observe: impl FnMut(&InstalledApp, Option<i64>),
) -> (Vec<InstalledApp>, bool) {
    use windows::Management::Deployment::PackageManager;
    if crate::scan_task::cancelled() {
        return (Vec::new(), false);
    }

    let Some(_winrt) = WinRt::init() else {
        return (Vec::new(), false);
    };

    let mut out = Vec::new();
    let Ok(pm) = PackageManager::new() else {
        return (out, false);
    };
    // Empty user SID = current user (FindPackages() for all users needs admin).
    let Ok(cursor) = pm
        .FindPackagesByUserSecurityId(&windows::core::HSTRING::new())
        .and_then(|packages| packages.First())
    else {
        return (out, false);
    };
    let Ok(mut has_current) = cursor.HasCurrent() else {
        return (out, false);
    };
    let mut complete = true;
    while has_current && !crate::scan_task::cancelled() {
        let current = cursor.Current();
        match cursor.MoveNext() {
            Ok(has_next) => has_current = has_next,
            Err(_) => {
                complete = false;
                has_current = false;
            }
        }
        let Ok(pkg) = current else {
            complete = false;
            continue;
        };
        let Ok(id) = pkg.Id() else {
            complete = false;
            continue;
        };
        let Ok(name_h) = id.Name() else {
            complete = false;
            continue;
        };
        let name = name_h.to_string();
        if is_blocked_package(&name) {
            continue;
        }
        // Skip resource / framework packages when API exposes it
        if pkg.IsFramework().unwrap_or(false) {
            continue;
        }
        if pkg.IsResourcePackage().unwrap_or(false) {
            continue;
        }
        // Skip non-stable / bundle noise when possible
        let full = id.FullName().map(|s| s.to_string()).unwrap_or_default();
        if full.is_empty() {
            complete = false;
            continue;
        }
        let publisher = id.Publisher().map(|s| s.to_string()).unwrap_or_default();
        let version = id
            .Version()
            .map(|v| format!("{}.{}.{}.{}", v.Major, v.Minor, v.Build, v.Revision))
            .unwrap_or_default();
        let install_location = store_install_location(
            pkg.InstalledLocation().and_then(|loc| loc.Path()),
            &mut complete,
        );
        if is_system_install_path(&install_location) {
            continue;
        }
        let installed = pkg.InstalledDate().ok().map(|dt| dt.UniversalTime);
        let install_date = installed.and_then(|time| {
            let unix_100ns = time as i128 - 116_444_736_000_000_000i128;
            if unix_100ns <= 0 {
                return None;
            }
            let secs = (unix_100ns / 10_000_000) as i64;
            let days = secs.div_euclid(86_400);
            Some(civil_from_days(days))
        });

        let uninstall_string = format!("remova-store:{full}");

        // Prefer AppxManifest DisplayName over package identity name (often a publisher hash).
        let display = read_manifest_display_name(&install_location)
            .filter(|s| {
                let t = s.trim();
                !t.is_empty()
                    && !t.starts_with("ms-resource:")
                    && !(t.len() >= 16
                        && t.chars()
                            .all(|c| c.is_ascii_hexdigit() || c == '.' || c == '_'))
            })
            .unwrap_or_else(|| name.clone());

        let row = InstalledApp {
            name: display,
            version,
            publisher,
            install_location,
            uninstall_string: uninstall_string.clone(),
            quiet_uninstall_string: uninstall_string,
            source: "Store".into(),
            registry_key: format!("Store\\{full}"),
            estimated_size_kb: 0,
            install_date: install_date.unwrap_or_default(),
            display_icon: String::new(),
        };
        observe(&row, installed);
        out.push(row);
    }
    (out, complete && !crate::scan_task::cancelled())
}

#[cfg(windows)]
fn store_install_location(
    location: windows::core::Result<windows::core::HSTRING>,
    complete: &mut bool,
) -> String {
    match location {
        Ok(path) => path.to_string(),
        Err(_) => {
            *complete = false;
            String::new()
        }
    }
}

/// Crude AppxManifest DisplayName extract (avoids full XML dep).
fn read_manifest_display_name(install_location: &str) -> Option<String> {
    if install_location.trim().is_empty() {
        return None;
    }
    let path = std::path::Path::new(install_location).join("AppxManifest.xml");
    let text = std::fs::read_to_string(path).ok()?;
    // case-insensitive find on the same byte length — never index `text` with
    // indices from `to_lowercase()` (Unicode fold can change length and panic).
    let lower = text.to_ascii_lowercase();
    let start = lower.find("<displayname>")? + "<displayname>".len();
    let end = start + lower[start..].find("</displayname>")?;
    let raw = text[start..end].trim();
    if raw.is_empty() {
        return None;
    }
    // Unescape minimal entities
    Some(
        raw.replace("&amp;", "&")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\""),
    )
}

#[cfg(not(windows))]
pub(crate) fn scan_store_apps_with_completeness() -> (Vec<InstalledApp>, bool) {
    (Vec::new(), true)
}

/// Convert days since Unix epoch to `YYYY-MM-DD`.
fn civil_from_days(days: i64) -> String {
    // Howard Hinnant's civil_from_days
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    #[test]
    fn blocked_prefixes() {
        assert!(super::is_blocked_package("Microsoft.WindowsStore"));
        assert!(super::is_blocked_package(
            "Microsoft.Windows.ShellExperienceHost"
        ));
        assert!(super::is_blocked_package("Microsoft.VCLibs.140.00"));
        assert!(super::is_blocked_package(
            "1527c705-839a-4832-9118-54d4Bd6a0c89"
        ));
        assert!(!super::is_blocked_package("Microsoft.WindowsCalculator"));
        assert!(!super::is_blocked_package("SpotifyAB.SpotifyMusic"));
        assert!(super::is_system_install_path(
            r"C:\Windows\SystemApps\Microsoft.Foo_cw5n1h2txyewy"
        ));
        assert!(!super::is_system_install_path(
            r"C:\Program Files\WindowsApps\SpotifyAB.SpotifyMusic_1.2.3.0_x64__ydafd2b3q0z0t"
        ));
    }

    #[test]
    fn civil_date() {
        // 1970-01-01 → 0
        assert_eq!(super::civil_from_days(0), "1970-01-01");
        // 2026-09-11 ≈ 20677 days (approximate: 2026-01-01 is 20454)
        let s = super::civil_from_days(20677);
        assert!(s.starts_with("2026-"), "got {s}");
    }

    #[test]
    fn manifest_display_name() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("remova_manifest_{}_{nonce}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let xml = dir.join("AppxManifest.xml");
        std::fs::write(
            &xml,
            r#"<?xml version="1.0"?><Package><Properties><DisplayName>计算器</DisplayName></Properties></Package>"#,
        )
        .unwrap();
        let name = super::read_manifest_display_name(&dir.to_string_lossy());
        assert_eq!(name.as_deref(), Some("计算器"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn store_location_read_error_marks_inventory_incomplete() {
        use windows::core::HSTRING;
        use windows::Win32::Foundation::E_ACCESSDENIED;

        let mut complete = true;
        assert!(super::store_install_location(Ok(HSTRING::new()), &mut complete).is_empty());
        assert!(complete, "a successful empty path is an optional location");

        let location = r"D:\Packages\Example";
        assert_eq!(
            super::store_install_location(Ok(HSTRING::from(location)), &mut complete),
            location
        );
        assert!(complete);
        let denied = Err(windows::core::Error::from(E_ACCESSDENIED));
        assert!(super::store_install_location(denied, &mut complete).is_empty());
        assert!(!complete);
    }

    #[cfg(windows)]
    #[test]
    fn scan_store_runs() {
        let apps = super::scan_store_apps();
        for a in &apps {
            assert_eq!(a.source, "Store");
            assert!(!a.registry_key.is_empty());
            assert!(!super::is_system_install_path(&a.install_location));
            assert!(!super::is_blocked_package(&a.name));
        }
    }
}

#[test]
fn package_time_requires_one_complete_precise_observation() {
    let day = 133_700_000_000_000_000_i64;
    for stamp in [day, day + 1, day + 864_000_000_000] {
        assert_eq!(
            unique_install_time(&[Some(stamp)], true),
            Some(stamp as u64)
        );
    }
    assert_eq!(unique_install_time(&[Some(day)], false), None);
    for bad in [
        vec![],
        vec![None],
        vec![Some(0)],
        vec![Some(-1)],
        vec![Some(day), Some(day)],
    ] {
        assert_eq!(unique_install_time(&bad, true), None);
    }
}
