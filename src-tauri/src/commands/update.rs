//! Update check: GitHub latest release resolved on the Rust side to avoid WebView CORS/CSP issues.

mod channel;
mod nsis;
mod portable;
pub use channel::Channel;
pub(crate) use portable::capture_image;

use nsis::is_nsis_install;

use crate::constants::GITHUB_RELEASES_PAGE;
use std::path::Path;

fn registration_matches(dir: &Path, recorded: &str, command: &str) -> bool {
    let expected = format!(r#""{recorded}\uninstall.exe""#);
    let path = Path::new(recorded);
    if !path.is_absolute()
        || recorded.as_bytes().get(1..3) != Some(br":\")
        || recorded.len() <= 3
        || recorded.contains('"')
        || !expected.eq_ignore_ascii_case(command)
    {
        return false;
    }
    let Ok(id) = crate::fsutil::local_directory_id(dir) else {
        return false;
    };
    if !crate::fsutil::local_directory_id(path).is_ok_and(|other| other == id) {
        return false;
    }
    for name in ["remova.exe", "uninstall.exe", ".remova-install-channel"] {
        let file = path.join(name);
        if !file.is_file() || crate::fsutil::ensure_no_reparse_ancestors(&file).is_err() {
            return false;
        }
    }
    // Match the installer's final-path comparison, including custom install locations.
    path.join("uninstall.exe")
        .canonicalize()
        .ok()
        .and_then(|p| p.to_str().map(str::to_owned))
        .is_some_and(|s| s.eq_ignore_ascii_case(&format!(r"\\?\{recorded}\uninstall.exe")))
}

fn updater_configured(config: &serde_json::Value) -> bool {
    config["requireSignedVersion"] == true
        && config["pubkey"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty())
}

fn environment(config: &serde_json::Value, elevated: Option<bool>) -> Result<(), &'static str> {
    if !updater_configured(config) || elevated.is_none() {
        return Err("environment");
    }
    if elevated == Some(true) {
        return Err("elevated");
    }
    Ok(())
}

/// Shared by discovery, both confirmation checks and the last native handoff.
/// Registration is read afresh, only for eligible current-user installs.
pub fn evaluate_install(
    nsis: bool,
    config: &serde_json::Value,
    elevated: Option<bool>,
    exe: Option<&Path>,
    registration: impl FnOnce() -> (Option<String>, Option<String>),
) -> Result<(), &'static str> {
    if !nsis {
        return Err("type");
    }
    environment(config, elevated)?;
    let exe = exe
        .filter(|p| {
            p.file_name()
                .is_some_and(|s| s.eq_ignore_ascii_case("remova.exe"))
        })
        .ok_or("registration")?;
    let dir = exe.parent().ok_or("registration")?;
    let (Some(path), Some(command)) = registration() else {
        return Err("registration");
    };
    if !registration_matches(dir, &path, &command) || !is_nsis_install(dir) {
        return Err("registration");
    }
    Ok(())
}

// Reserved non-zero statuses distinguish a completed check from a normal app exit.
pub(crate) fn update_channel_exit(config: &tauri::Config) -> i32 {
    match eligibility(config) {
        Ok(Channel::Nsis) => 40,
        Ok(Channel::Msi) => 46,
        Ok(Channel::Portable) => 47,
        Err("type") => match tauri::utils::platform::bundle_type() {
            None => 41,
            Some(tauri::utils::config::BundleType::Msi) => 42,
            _ => 49,
        },
        Err("environment")
            if !config
                .plugins
                .0
                .get("updater")
                .is_some_and(updater_configured) =>
        {
            43
        }
        Err("elevated") => 44,
        Err("registration") => 45,
        _ => 49,
    }
}

fn eligibility(config: &tauri::Config) -> Result<Channel, &'static str> {
    use tauri::utils::config::BundleType;
    let bundle = tauri::utils::platform::bundle_type();
    let updater = config
        .plugins
        .0
        .get("updater")
        .unwrap_or(&serde_json::Value::Null);
    let elevated = crate::sysops::is_process_elevated().ok();
    let exe = std::env::current_exe().map_err(|_| "registration")?;
    let channel = match bundle {
        Some(BundleType::Msi) if channel::registered_machine(&exe) => Channel::Msi,
        None if portable::recognized(&exe) => Channel::Portable,
        Some(BundleType::Nsis) => Channel::Nsis,
        _ => return Err("type"),
    };
    if channel != Channel::Nsis {
        environment(updater, elevated)?;
        return Ok(channel);
    }
    evaluate_install(true, updater, elevated, Some(&exe), || {
        (
            crate::regscan::read_string(r"HKCU\Software\remova\Remova", ""),
            crate::regscan::read_string(
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Remova",
                "UninstallString",
            ),
        )
    })
    .map(|()| Channel::Nsis)
}

#[tauri::command]
pub fn online_update_supported(app: tauri::AppHandle) -> bool {
    eligibility(app.config()).is_ok()
}

fn listed(assets: &[serde_json::Value], url: &str) -> bool {
    assets.iter().any(|asset| {
        asset["name"].as_str() == url.rsplit('/').next()
            && asset["browser_download_url"].as_str() == Some(url)
    })
}

fn pick_asset(
    channel: Channel,
    base: &str,
    assets: &[serde_json::Value],
    version: &str,
) -> Option<String> {
    let url = channel.url(base, version);
    (!version.is_empty()
        && version.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && listed(assets, &url))
    .then_some(url)
}

fn update_assets_available(
    channel: Channel,
    base: &str,
    assets: &[serde_json::Value],
    tag: &str,
    setup: &str,
) -> bool {
    let Some(version) = tag.strip_prefix('v') else {
        return false;
    };
    pick_asset(channel, base, assets, version).as_deref() == Some(setup)
        && listed(assets, &format!("{base}/download/{tag}/latest.json"))
        && listed(assets, &format!("{setup}.sig"))
}

pub fn discover_release(
    base: &str,
    v: &serde_json::Value,
    eligibility: Result<Channel, &'static str>,
) -> Option<LatestReleaseInfo> {
    let raw_tag = v["tag_name"].as_str()?.trim();
    let tag = raw_tag.strip_prefix('v').unwrap_or(raw_tag);
    if tag.is_empty() {
        return None;
    }
    let assets = v["assets"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let download_url = eligibility
        .ok()
        .and_then(|channel| pick_asset(channel, base, assets, tag));
    let ready = download_url.as_deref().is_some_and(|url| {
        eligibility.is_ok_and(|c| update_assets_available(c, base, assets, raw_tag, url))
    });
    Some(LatestReleaseInfo {
        channel: eligibility.ok(),
        version: tag.to_string(),
        url: v["html_url"].as_str().unwrap_or(base).to_string(),
        download_url,
        update_assets_available: ready,
        manual_reason: eligibility.err().or((!ready).then_some("assets")),
    })
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct LatestReleaseInfo {
    pub channel: Option<Channel>,
    pub version: String,
    pub url: String,
    pub download_url: Option<String>,
    pub update_assets_available: bool,
    pub manual_reason: Option<&'static str>,
}

/// Extract the release tag from a `…/releases/tag/<tag>` redirect target.
fn tag_from_release_location(location: &str) -> Option<String> {
    const MARKER: &str = "/releases/tag/";
    let start = location.find(MARKER)? + MARKER.len();
    let rest = &location[start..];
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    let tag = rest[..end].trim_end_matches('/');
    if tag.is_empty() {
        None
    } else {
        Some(tag.to_string())
    }
}

/// Build the release info the redirect fallback can prove: version + page.
/// The asset list is not available without the API, so no download URL is
/// invented; callers fall back to the release page.
fn release_info_from_tag(raw_tag: &str) -> Option<LatestReleaseInfo> {
    let tag = raw_tag.trim().strip_prefix('v').unwrap_or(raw_tag.trim());
    if tag.is_empty() {
        return None;
    }
    Some(LatestReleaseInfo {
        channel: None,
        version: tag.to_string(),
        url: crate::constants::GITHUB_RELEASES_PAGE.to_string(),
        download_url: None,
        update_assets_available: false,
        manual_reason: Some("rate_limited"),
    })
}

/// No-API fallback: `releases/latest` redirects to the tag even when the
/// unauthenticated API quota is exhausted.
fn fallback_latest_release() -> Option<LatestReleaseInfo> {
    let agent = ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(8))
        .redirects(0)
        .build();
    let resp = agent
        .get(crate::constants::GITHUB_LATEST_RELEASE_PAGE)
        .set("User-Agent", "Remova")
        .call()
        .ok()?;
    let location = resp.header("Location")?;
    let raw_tag = tag_from_release_location(location)?;
    release_info_from_tag(&raw_tag)
}

/// Fetch GitHub latest release from the Rust side (avoids WebView CORS / CSP issues).
#[tauri::command]
pub async fn check_github_latest(
    app: tauri::AppHandle,
) -> Result<Option<LatestReleaseInfo>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let agent = ureq::AgentBuilder::new()
            .timeout(std::time::Duration::from_secs(8))
            .build();
        let resp = match agent
            .get(crate::constants::GITHUB_LATEST_RELEASE_API)
            .set("Accept", "application/vnd.github+json")
            .set("User-Agent", "Remova")
            .call()
        {
            Ok(resp) => resp,
            // 404 = the repository has no published release yet — a normal
            // state, not a failure; the frontend reports it as info.
            Err(ureq::Error::Status(404, _)) => return Ok(None),
            // Unauthenticated API quota exhausted (403) or secondary limit (429):
            // the HTML redirect needs no API quota and still yields the tag.
            Err(ureq::Error::Status(code, _)) if code == 403 || code == 429 => {
                return fallback_latest_release()
                    .map(Some)
                    .ok_or_else(|| "update:rate_limited".to_string());
            }
            // Timeouts, DNS/TLS resets and other transport errors.
            Err(_) => return Err("update:network".to_string()),
        };
        let body = resp
            .into_string()
            .map_err(|_| "update:read_body_failed".to_string())?;
        let v: serde_json::Value =
            serde_json::from_str(&body).map_err(|_| "update:parse_failed".to_string())?;
        Ok(discover_release(
            GITHUB_RELEASES_PAGE,
            &v,
            eligibility(app.config()),
        ))
    })
    .await
    .map_err(|_| "update:task_failed".to_string())?
}

pub mod handoff;

#[cfg(all(test, windows))]
mod installed_channel;

#[cfg(test)]
mod tests {
    use super::*;
    use nsis::INSTALL_CHANNEL;

    fn asset(name: &str, link: &str) -> serde_json::Value {
        serde_json::json!({ "name": name, "browser_download_url": link })
    }

    #[test]
    fn in_app_update_requires_the_same_releases_manifest_and_setup_signature() {
        let base = format!("{}/download/v1.5.3", crate::constants::GITHUB_RELEASES_PAGE);
        let setup = format!("{base}/Remova_1.5.3_x64-setup.exe");
        let assets = [
            asset("Remova_1.5.3_x64-setup.exe", &setup),
            asset("latest.json", &format!("{base}/latest.json")),
            asset("Remova_1.5.3_x64-setup.exe.sig", &format!("{setup}.sig")),
        ];
        assert!(!update_assets_available(
            Channel::Nsis,
            GITHUB_RELEASES_PAGE,
            &assets[..2],
            "v1.5.3",
            &setup
        ));
        assert!(!update_assets_available(
            Channel::Nsis,
            GITHUB_RELEASES_PAGE,
            &assets,
            "v1.5.4",
            &setup
        ));
        assert!(update_assets_available(
            Channel::Nsis,
            GITHUB_RELEASES_PAGE,
            &assets,
            "v1.5.3",
            &setup
        ));
    }

    #[test]
    fn update_selection_is_independent_of_attachment_order() {
        let base = format!("{}/download/v1.5.3", crate::constants::GITHUB_RELEASES_PAGE);
        let name = "Remova_1.5.3_x64-setup.exe";
        let setup = format!("{base}/{name}");
        let alias = "Remova_1.5.3_x86_64-setup.exe";
        let mut assets = vec![
            asset(alias, &format!("{base}/{alias}")),
            asset(name, &format!("{base}/{alias}")),
            asset(name, &setup),
        ];
        for _ in 0..assets.len() {
            assert_eq!(
                pick_asset(Channel::Nsis, GITHUB_RELEASES_PAGE, &assets, "1.5.3").as_deref(),
                Some(setup.as_str())
            );
            assets.rotate_left(1);
        }
        assert!(pick_asset(Channel::Nsis, GITHUB_RELEASES_PAGE, &assets[..2], "1.5.3").is_none());
    }

    #[test]
    fn channel_must_match_installer_bytes_exactly() {
        let dir = temp_nsis_dir("exact");
        std::fs::write(dir.join("uninstall.exe"), nsis_uninstaller(84_992)).unwrap();
        let path = dir.join(".remova-install-channel");
        for bad in [
            String::new(),
            format!("{INSTALL_CHANNEL}\n"),
            format!("{INSTALL_CHANNEL}\r\n"),
            format!(" {INSTALL_CHANNEL}"),
            INSTALL_CHANNEL.to_uppercase(),
            format!("{INSTALL_CHANNEL}\0"),
            format!("{INSTALL_CHANNEL}{}", " ".repeat(65536)),
        ] {
            std::fs::write(&path, &bad).unwrap();
            assert!(
                !is_nsis_install(&dir),
                "invalid marker length {}",
                bad.len()
            );
            std::fs::write(&path, INSTALL_CHANNEL).unwrap();
            assert!(is_nsis_install(&dir));
        }
    }

    #[test]
    fn fallback_parses_tag_from_redirect_locations() {
        assert_eq!(
            tag_from_release_location("https://github.com/Tsuki-hash/Remova/releases/tag/v1.4.0")
                .as_deref(),
            Some("v1.4.0")
        );
        assert_eq!(
            tag_from_release_location("/Tsuki-hash/Remova/releases/tag/v1.4.0/").as_deref(),
            Some("v1.4.0")
        );
        assert_eq!(
            tag_from_release_location("https://github.com/x/y/releases/tag/v1.4.0?x=1").as_deref(),
            Some("v1.4.0")
        );
        assert_eq!(
            tag_from_release_location("https://github.com/x/y/releases"),
            None
        );
    }

    #[test]
    fn fallback_release_info_strips_exactly_one_v() {
        let info = release_info_from_tag("v1.4.0").expect("tag");
        assert_eq!(info.version, "1.4.0");
        assert_eq!(info.url, crate::constants::GITHUB_RELEASES_PAGE);
        assert!(info.download_url.is_none());
        assert_eq!(info.manual_reason, Some("rate_limited"));
        assert_eq!(release_info_from_tag("").map(|i| i.version), None);
        // Only one leading `v` is stripped, matching the API path.
        assert_eq!(
            release_info_from_tag("vv1.4.0").map(|i| i.version),
            Some("v1.4.0".to_string())
        );
    }

    #[test]
    fn pick_setup_asset_anchors_arch_and_version() {
        let assets = vec![
            asset("Remova-setup.exe", "https://x/1"), // no arch/version
            asset("Remova_1.2.0_x64-setup.exe", "https://x/2"), // wrong version
            asset("Remova_1.3.0_arm64-setup.exe", "https://x/3"), // wrong arch
            // version must match as a whole token, not a substring
            asset("Remova_11.3.0_x64-setup.exe", "https://x/6"),
            asset("Remova_1.3.0_x64-setup.exe", "https://github.com/Tsuki-hash/Remova/releases/download/v1.3.0/Remova_1.3.0_x64-setup.exe"),
            asset("Remova_1.3.0.msi", "https://x/5"), // not the NSIS exe
        ];
        assert_eq!(
            pick_asset(Channel::Nsis, GITHUB_RELEASES_PAGE, &assets, "1.3.0").as_deref(),
            Some("https://github.com/Tsuki-hash/Remova/releases/download/v1.3.0/Remova_1.3.0_x64-setup.exe")
        );
        // Unanchored candidates never win by themselves.
        let loose = vec![asset("Remova-setup.exe", "https://x/1")];
        assert_eq!(
            pick_asset(Channel::Nsis, GITHUB_RELEASES_PAGE, &loose, "1.3.0"),
            None
        );
        // Empty version must never match anything.
        assert_eq!(
            pick_asset(Channel::Nsis, GITHUB_RELEASES_PAGE, &assets, ""),
            None
        );
    }

    /// A fixture directory that removes itself on drop, including on panic.
    pub(super) fn temp_nsis_dir(tag: &str) -> crate::test_support::TempDir {
        crate::test_support::TempDir::new(&format!("upd_{tag}"))
    }

    pub(super) fn nsis_uninstaller(firstheader: usize) -> Vec<u8> {
        const PE: usize = 216;
        const OPTIONAL: usize = PE + 24;
        const SECTION: usize = OPTIONAL + 224;
        const SIZE_OF_HEADERS: usize = 1024;
        const NSIS_DATA_LEN: usize = 27_628;
        let mut bytes = vec![0; firstheader + NSIS_DATA_LEN];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[0x3c..0x40].copy_from_slice(&(PE as u32).to_le_bytes());
        bytes[PE..PE + 4].copy_from_slice(b"PE\0\0");
        bytes[PE + 4..PE + 6].copy_from_slice(&0x014cu16.to_le_bytes());
        bytes[PE + 6..PE + 8].copy_from_slice(&1u16.to_le_bytes());
        bytes[PE + 20..PE + 22].copy_from_slice(&224u16.to_le_bytes());
        bytes[PE + 22..PE + 24].copy_from_slice(&0x010fu16.to_le_bytes());
        bytes[OPTIONAL..OPTIONAL + 2].copy_from_slice(&0x010bu16.to_le_bytes());
        bytes[OPTIONAL + 60..OPTIONAL + 64]
            .copy_from_slice(&(SIZE_OF_HEADERS as u32).to_le_bytes());
        bytes[SECTION + 16..SECTION + 20]
            .copy_from_slice(&((firstheader - SIZE_OF_HEADERS) as u32).to_le_bytes());
        bytes[SECTION + 20..SECTION + 24].copy_from_slice(&(SIZE_OF_HEADERS as u32).to_le_bytes());
        bytes[firstheader..firstheader + 4].copy_from_slice(&1u32.to_le_bytes());
        bytes[firstheader + 4..firstheader + 8].copy_from_slice(&0xdeadbeefu32.to_le_bytes());
        bytes[firstheader + 8..firstheader + 20].copy_from_slice(b"NullsoftInst");
        // The decoded NSIS header can be larger than the stored compressed data.
        bytes[firstheader + 20..firstheader + 24].copy_from_slice(&32_298i32.to_le_bytes());
        bytes[firstheader + 24..firstheader + 28]
            .copy_from_slice(&(NSIS_DATA_LEN as i32).to_le_bytes());
        bytes
    }

    #[test]
    fn is_nsis_install_requires_uninstaller_and_channel_marker() {
        let dir = temp_nsis_dir("nsis");
        let marker = dir.join(".remova-install-channel");
        let uninstaller = dir.join("uninstall.exe");
        std::fs::write(&marker, INSTALL_CHANNEL).unwrap();
        assert!(!is_nsis_install(&dir));
        std::fs::write(&uninstaller, b"MZ....NullsoftInst....").unwrap();
        assert!(!is_nsis_install(&dir));
        std::fs::write(&uninstaller, nsis_uninstaller(84_992)).unwrap();
        std::fs::remove_file(&marker).unwrap();
        assert!(!is_nsis_install(&dir));
        std::fs::write(&marker, "some-other-channel").unwrap();
        assert!(!is_nsis_install(&dir));
        std::fs::write(&marker, format!("{INSTALL_CHANNEL}\n")).unwrap();
        assert!(!is_nsis_install(&dir));
        std::fs::write(&marker, INSTALL_CHANNEL).unwrap();
        assert!(is_nsis_install(&dir));
    }

    #[test]
    fn recognizes_packaged_nsis_uninstallers_across_stub_sizes() {
        let dir = temp_nsis_dir("nsis_overlay");
        std::fs::write(dir.join(".remova-install-channel"), INSTALL_CHANNEL).unwrap();
        // 84,992 is the PE stub size of the published 1.6.1 and 1.6.2 uninstallers.
        for offset in [65_024, 65_536, 84_992, 256 * 1024] {
            let mut bytes = nsis_uninstaller(offset);
            bytes.extend_from_slice(b"trailing data");
            std::fs::write(dir.join("uninstall.exe"), bytes).unwrap();
            assert!(is_nsis_install(&dir), "NSIS header at {offset} bytes");
        }

        // A PE32+ stub can also leave padding between the last section and the firstheader.
        let mut bytes = nsis_uninstaller(84_992);
        const OPTIONAL: usize = 216 + 24;
        const SECTION: usize = OPTIONAL + 240;
        bytes.copy_within(OPTIONAL + 224..OPTIONAL + 224 + 40, SECTION);
        bytes[216 + 20..216 + 22].copy_from_slice(&240u16.to_le_bytes());
        bytes[OPTIONAL..OPTIONAL + 2].copy_from_slice(&0x020bu16.to_le_bytes());
        bytes[SECTION + 16..SECTION + 20].copy_from_slice(&(84_992u32 - 1024 - 48).to_le_bytes());
        std::fs::write(dir.join("uninstall.exe"), bytes).unwrap();
        assert!(is_nsis_install(&dir));
    }

    #[test]
    fn rejects_invalid_nsis_headers_and_rechecks_the_current_file() {
        const OVERLAY: usize = 84_992;
        let dir = temp_nsis_dir("invalid_nsis");
        let uninstaller = dir.join("uninstall.exe");
        std::fs::write(dir.join(".remova-install-channel"), INSTALL_CHANNEL).unwrap();
        let valid = nsis_uninstaller(OVERLAY);

        for (offset, replacement) in [
            (216, 0),                 // Missing PE signature.
            (216 + 6, 97),            // Too many PE sections.
            (216 + 24 + 224 + 21, 0), // Section points into the PE headers.
            (OVERLAY, 0),             // An installer, not an uninstaller.
            (OVERLAY, 0x81),          // Unknown firstheader flags.
            (OVERLAY + 4, 0),         // Wrong firstheader signature.
            (OVERLAY + 23, 0x80),     // Negative decoded header length.
            (OVERLAY + 27, 0x7f),     // Declared payload runs beyond EOF.
        ] {
            std::fs::write(&uninstaller, &valid).unwrap();
            assert!(is_nsis_install(&dir));
            let mut invalid = valid.clone();
            invalid[offset] = replacement;
            std::fs::write(&uninstaller, invalid).unwrap();
            assert!(!is_nsis_install(&dir), "corrupt byte at {offset}");
        }

        std::fs::write(&uninstaller, &valid[..OVERLAY + 27]).unwrap();
        assert!(!is_nsis_install(&dir));
        let mut embedded = valid[..OVERLAY].to_vec();
        embedded[4096..4124].copy_from_slice(&valid[OVERLAY..OVERLAY + 28]);
        std::fs::write(&uninstaller, embedded).unwrap();
        assert!(!is_nsis_install(&dir));
    }

    #[cfg(windows)]
    #[test]
    fn registered_copy_only() {
        let tmp = temp_nsis_dir("registration");
        let registered = tmp.subdir("custom path");
        let copy = tmp.subdir("copy");
        // TEMP may be an 8.3 alias. Setup validates its stored long spelling
        // against the final path of the uninstaller, independently of TEMP.
        let registered =
            std::path::PathBuf::from(crate::fsutil::long_path_form(&registered).unwrap());
        let copy = std::path::PathBuf::from(crate::fsutil::long_path_form(&copy).unwrap());
        for dir in [&registered, &copy] {
            std::fs::write(dir.join("uninstall.exe"), nsis_uninstaller(84_992)).unwrap();
            std::fs::write(dir.join("remova.exe"), "fixture").unwrap();
            std::fs::write(dir.join(".remova-install-channel"), INSTALL_CHANNEL).unwrap();
        }
        let config = serde_json::json!({"pubkey":"key","requireSignedVersion":true});
        let check = |dir: &Path, record: Option<&Path>| {
            evaluate_install(
                true,
                &config,
                Some(false),
                Some(&dir.join("remova.exe")),
                || {
                    (
                        record.map(|p| p.display().to_string()),
                        record.map(|p| format!(r#""{}\uninstall.exe""#, p.display())),
                    )
                },
            )
            .is_ok()
        };
        assert!(check(&registered, Some(&registered)));
        if let Some(alias) = crate::fsutil::short_path_form(&registered) {
            if !alias.eq_ignore_ascii_case(&registered.to_string_lossy()) {
                assert!(!check(&registered, Some(Path::new(&alias))));
            }
        }
        assert!(!check(&copy, Some(&registered)));
        assert!(!check(&registered, None));
        assert!(!check(&registered, Some(&copy)));
        assert!(check(&copy, Some(&copy)));
        let command = format!(r#""{}\uninstall.exe""#, registered.display());
        for bad in [
            None,
            Some(format!("{command} /unexpected")),
            Some(command.replace("custom path", "copy")),
        ] {
            assert_eq!(
                evaluate_install(
                    true,
                    &config,
                    Some(false),
                    Some(&registered.join("remova.exe")),
                    || (Some(registered.display().to_string()), bad)
                ),
                Err("registration")
            );
        }
        std::fs::write(
            registered.join(".remova-install-channel"),
            format!("{INSTALL_CHANNEL}\n"),
        )
        .unwrap();
        assert!(!check(&registered, Some(&registered)));
        std::fs::write(registered.join(".remova-install-channel"), INSTALL_CHANNEL).unwrap();
        assert!(check(&registered, Some(&registered)));
        std::fs::remove_file(registered.join("remova.exe")).unwrap();
        assert!(!check(&registered, Some(&registered)));
    }

    #[test]
    fn update_support_decision_fails_closed() {
        for (bundle, key, signed, elevated, reason) in [
            (false, "key", true, Some(false), "type"),
            (true, "", true, Some(false), "environment"),
            (true, "  ", true, Some(false), "environment"),
            (true, "key", false, Some(false), "environment"),
            (true, "key", true, None, "environment"),
            (true, "key", true, Some(true), "elevated"),
            (true, "key", true, Some(false), "registration"),
        ] {
            let config = serde_json::json!({"pubkey":key,"requireSignedVersion":signed});
            let result = evaluate_install(bundle, &config, elevated, None, || {
                panic!("unexpected registry access")
            });
            assert_eq!(result, Err(reason));
            let release = discover_release(
                GITHUB_RELEASES_PAGE,
                &serde_json::json!({"tag_name":"v1.6.2"}),
                result.map(|()| Channel::Nsis),
            )
            .unwrap();
            assert_eq!(release.manual_reason, Some(reason));
            assert!(!release.update_assets_available && release.download_url.is_none());
        }
    }
}

#[test]
fn the_webview_has_no_unchecked_install_or_download_command() {
    let acl: serde_json::Value =
        serde_json::from_str(include_str!("../../capabilities/default.json")).unwrap();
    let permissions = acl["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| p.as_str())
        .filter(|p| p.starts_with("updater:"))
        .collect::<Vec<_>>();
    assert_eq!(permissions, ["updater:allow-check"]);
    let config: serde_json::Value =
        serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
    assert_eq!(config["plugins"]["updater"]["requireSignedVersion"], true);
}
