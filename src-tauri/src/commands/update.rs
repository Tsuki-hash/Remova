//! Update check: GitHub latest release resolved on the Rust side to avoid WebView CORS/CSP issues.

use std::io::Read;

const INSTALL_CHANNEL: &str = "nsis-current-user-v1";

const NSIS_FIRSTHEADER_MAGIC: &[u8] = b"NullsoftInst";

/// Misidentification guard for the in-app updater: an NSIS install carries a
/// real NSIS uninstaller (firstheader magic near the file head) plus our
/// channel marker. This is NOT the trust boundary — updater payloads are
/// signature-verified fail-closed — it only keeps portable/dev/elevated
/// layouts from enabling the NSIS updater flow.
fn is_nsis_install(dir: &std::path::Path) -> bool {
    let uninstaller = dir.join("uninstall.exe");
    if !uninstaller.is_file() {
        return false;
    }
    let Ok(mut f) = std::fs::File::open(&uninstaller) else {
        return false;
    };
    let mut head = vec![0u8; 65_536];
    let n = f.read(&mut head).unwrap_or(0);
    head.truncate(n);
    if !head
        .windows(NSIS_FIRSTHEADER_MAGIC.len())
        .any(|w| w == NSIS_FIRSTHEADER_MAGIC)
    {
        return false;
    }
    std::fs::read_to_string(dir.join(".remova-install-channel"))
        .is_ok_and(|s| s.trim() == INSTALL_CHANNEL)
}

/// Pure core of `online_update_supported` (fail-closed on every input).
fn update_support_decision(
    pubkey: Option<&str>,
    elevated: bool,
    exe_dir: Option<&std::path::Path>,
) -> bool {
    let configured = pubkey.is_some_and(|s| !s.trim().is_empty());
    configured && !elevated && exe_dir.map(is_nsis_install).unwrap_or(false)
}

/// Never run an NSIS updater for MSI, portable, development, or elevated launches.
#[tauri::command]
pub fn online_update_supported(app: tauri::AppHandle) -> bool {
    if !matches!(
        tauri::utils::platform::bundle_type(),
        Some(tauri::utils::config::BundleType::Nsis)
    ) {
        return false;
    }
    let Some(config) = app.config().plugins.0.get("updater") else {
        return false;
    };
    if config["requireSignedVersion"] != true {
        return false;
    }
    let pubkey = config["pubkey"].as_str();
    let elevated = crate::is_elevated().unwrap_or(true);
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));
    update_support_decision(pubkey, elevated, exe_dir.as_deref())
}

/// Pick the NSIS setup asset for this build: the download must be anchored to
/// this architecture and release version, never just "any setup.exe".
fn pick_setup_asset(assets: &[serde_json::Value], version: &str) -> Option<String> {
    if version.is_empty() {
        return None;
    }
    let version_low = version.to_lowercase();
    for a in assets {
        let name = a
            .get("name")
            .and_then(|n| n.as_str())
            .unwrap_or("")
            .to_lowercase();
        let link = a
            .get("browser_download_url")
            .and_then(|n| n.as_str())
            .unwrap_or("");
        if link.is_empty() || !name.ends_with(".exe") || !name.contains("setup") {
            continue;
        }
        let arch_ok = name.contains("x86_64") || name.contains("x64");
        // Whole-token version match: a substring check would anchor 1.3.0 to
        // a Remova_11.3.0 asset.
        let version_ok = name
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '.'))
            .any(|t| t == version_low);
        if arch_ok && version_ok {
            return Some(link.to_string());
        }
    }
    None
}

fn update_assets_available(assets: &[serde_json::Value], tag: &str, setup: &str) -> bool {
    let prefix = format!("{}/download/{tag}/", crate::constants::GITHUB_RELEASES_PAGE);
    let Some(name) = setup.strip_prefix(&prefix).filter(|name| {
        !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    }) else {
        return false;
    };
    let has_asset = |name: &str| {
        let url = format!("{prefix}{name}");
        assets.iter().any(|asset| {
            asset["name"].as_str() == Some(name)
                && asset["browser_download_url"].as_str() == Some(url.as_str())
        })
    };
    has_asset(name) && has_asset("latest.json") && has_asset(&format!("{name}.sig"))
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct LatestReleaseInfo {
    pub version: String,
    pub url: String,
    pub download_url: Option<String>,
    pub update_assets_available: bool,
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
        version: tag.to_string(),
        url: crate::constants::GITHUB_RELEASES_PAGE.to_string(),
        download_url: None,
        update_assets_available: false,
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
pub async fn check_github_latest() -> Result<Option<LatestReleaseInfo>, String> {
    tauri::async_runtime::spawn_blocking(|| {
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
        let raw_tag = v
            .get("tag_name")
            .and_then(|t| t.as_str())
            .unwrap_or("")
            .trim();
        // Strip exactly one leading `v` — matching the FE semver rule.
        let tag = raw_tag.strip_prefix('v').unwrap_or(raw_tag).to_string();
        if tag.is_empty() {
            return Ok(None);
        }
        let url = v
            .get("html_url")
            .and_then(|t| t.as_str())
            .unwrap_or(crate::constants::GITHUB_RELEASES_PAGE)
            .to_string();
        let mut download_url = None;
        let mut has_signed_assets = false;
        // MSI and portable users choose the matching package on the release page.
        let nsis = matches!(
            tauri::utils::platform::bundle_type(),
            Some(tauri::utils::config::BundleType::Nsis)
        ) && std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(is_nsis_install))
            .unwrap_or(false);
        if let Some(assets) = v.get("assets").and_then(|a| a.as_array()).filter(|_| nsis) {
            download_url = pick_setup_asset(assets, &tag);
            has_signed_assets = download_url
                .as_deref()
                .is_some_and(|setup| update_assets_available(assets, raw_tag, setup));
        }
        Ok(Some(LatestReleaseInfo {
            version: tag,
            url,
            download_url,
            update_assets_available: has_signed_assets,
        }))
    })
    .await
    .map_err(|_| "update:task_failed".to_string())?
}

pub mod handoff;

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(!update_assets_available(&assets[..2], "v1.5.3", &setup));
        assert!(!update_assets_available(&assets, "v1.5.4", &setup));
        assert!(update_assets_available(&assets, "v1.5.3", &setup));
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
            asset("Remova_1.3.0_x64-setup.exe", "https://x/4"),
            asset("Remova_1.3.0.msi", "https://x/5"), // not the NSIS exe
        ];
        assert_eq!(
            pick_setup_asset(&assets, "1.3.0").as_deref(),
            Some("https://x/4")
        );
        // Unanchored candidates never win by themselves.
        let loose = vec![asset("Remova-setup.exe", "https://x/1")];
        assert_eq!(pick_setup_asset(&loose, "1.3.0"), None);
        // Empty version must never match anything.
        assert_eq!(pick_setup_asset(&assets, ""), None);
    }

    /// A fixture directory that removes itself on drop, including on panic.
    fn temp_nsis_dir(tag: &str) -> crate::test_support::TempDir {
        crate::test_support::TempDir::new(&format!("upd_{tag}"))
    }

    #[test]
    fn is_nsis_install_requires_uninstaller_magic_and_channel_marker() {
        let dir = temp_nsis_dir("nsis");
        // No uninstaller at all.
        assert!(!is_nsis_install(&dir));
        // Uninstaller without the NSIS firstheader magic.
        std::fs::write(dir.join("uninstall.exe"), b"MZ fake binary").unwrap();
        assert!(!is_nsis_install(&dir));
        // Magic but wrong channel marker.
        let mut stub = b"MZ".to_vec();
        stub.extend_from_slice(b"....NullsoftInst....");
        std::fs::write(dir.join("uninstall.exe"), &stub).unwrap();
        std::fs::write(dir.join(".remova-install-channel"), "some-other-channel").unwrap();
        assert!(!is_nsis_install(&dir));
        // Magic + exact channel marker.
        std::fs::write(
            dir.join(".remova-install-channel"),
            format!("{INSTALL_CHANNEL}\n"),
        )
        .unwrap();
        assert!(is_nsis_install(&dir));
    }

    #[test]
    fn update_support_decision_fails_closed() {
        let dir = temp_nsis_dir("gate");
        let mut stub = b"MZ".to_vec();
        stub.extend_from_slice(b"....NullsoftInst....");
        std::fs::write(dir.join("uninstall.exe"), &stub).unwrap();
        std::fs::write(dir.join(".remova-install-channel"), INSTALL_CHANNEL).unwrap();
        // Missing pubkey.
        assert!(!update_support_decision(None, false, Some(&dir)));
        assert!(!update_support_decision(Some("  "), false, Some(&dir)));
        // Elevated launch.
        assert!(!update_support_decision(Some("key"), true, Some(&dir)));
        // Unknown exe location.
        assert!(!update_support_decision(Some("key"), false, None));
        // All conditions met.
        assert!(update_support_decision(Some("key"), false, Some(&dir)));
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
