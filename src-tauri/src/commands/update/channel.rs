//! The running binary selects its own distribution. A webview or a remote
//! manifest can never select another installation for a native handoff.
use super::*;
use crate::fsutil;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Nsis,
    Msi,
    Portable,
}

impl Channel {
    pub(super) fn target(self) -> &'static str {
        match self {
            Self::Nsis => "windows-x86_64-nsis",
            Self::Msi => "windows-x86_64-msi",
            Self::Portable => "windows-x86_64-portable",
        }
    }
    pub(super) fn from_target(s: &str) -> Option<Self> {
        [Self::Nsis, Self::Msi, Self::Portable]
            .into_iter()
            .find(|c| c.target() == s)
    }
    pub(super) fn filename(self, version: &str) -> String {
        let suffix = match self {
            Self::Nsis => "x64-setup.exe",
            Self::Msi => "x64_zh-CN.msi",
            Self::Portable => "x64-portable.zip",
        };
        format!("Remova_{version}_{suffix}")
    }
    pub(super) fn url(self, base: &str, version: &str) -> String {
        format!("{base}/download/v{version}/{}", self.filename(version))
    }
}

pub(super) fn machine_matches(exe: &Path, dir: &str, product_dir: &str, installed: &str) -> bool {
    let Some(parent) = exe.parent() else {
        return false;
    };
    let Ok(id) = fsutil::local_directory_id(parent) else {
        return false;
    };
    installed == env!("CARGO_PKG_VERSION")
        && [dir, product_dir].into_iter().all(|p| {
            p.as_bytes().get(1..3) == Some(br":\")
                && p.trim_end_matches('\\').len() > 2
                && fsutil::local_directory_id(Path::new(p)).is_ok_and(|other| other == id)
        })
        && exe
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("remova.exe"))
        && fsutil::open_local_scan_leaf(exe, 0x81, 1)
            .is_ok_and(|(_, file)| file.file_link_count().ok() == Some(1))
}

pub(super) fn registered_machine(exe: &Path) -> bool {
    use windows::core::{w, PWSTR};
    use windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
    use windows::Win32::System::ApplicationInstallationAndServicing::MsiEnumRelatedProductsW;
    let code = w!("{AC8D7886-974F-5F69-9E26-3D9A91851DAB}");
    let mut product = [0u16; 39];
    let mut extra = [0u16; 39];
    unsafe {
        if MsiEnumRelatedProductsW(code, 0, 0, PWSTR(product.as_mut_ptr())) != ERROR_SUCCESS.0
            || MsiEnumRelatedProductsW(code, 0, 1, PWSTR(extra.as_mut_ptr()))
                != ERROR_NO_MORE_ITEMS.0
        {
            return false;
        }
    }
    let product = String::from_utf16_lossy(&product[..38]);
    let key = format!(r"HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall\{product}");
    let read = crate::regscan::read_string;
    match (
        read(r"HKLM\Software\remova\Remova\MSI", "InstallDir"),
        read(&key, "InstallLocation"),
        read(&key, "DisplayVersion"),
    ) {
        (Some(dir), Some(product_dir), Some(version)) => {
            machine_matches(exe, &dir, &product_dir, &version)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn machine_directory_registration_and_version_must_agree() {
        let dir = crate::test_support::TempDir::new("machine-channel");
        let exe = dir.join("Remova.exe");
        std::fs::write(&exe, b"fixture").unwrap();
        let copy = dir.subdir("copy");
        let p = dir.to_str().unwrap();
        let v = env!("CARGO_PKG_VERSION");
        assert!(machine_matches(&exe, &format!(r"{p}\"), p, v));
        assert!(!machine_matches(&exe, p, p, "0.0.1"));
        assert!(!machine_matches(&exe, p, copy.to_str().unwrap(), v));
        assert!(!machine_matches(&exe, copy.to_str().unwrap(), p, v));
        let duplicate = copy.join("Remova.exe");
        std::fs::copy(&exe, &duplicate).unwrap();
        assert!(!machine_matches(&duplicate, p, p, v));
        std::fs::hard_link(&exe, dir.join("second.exe")).unwrap();
        assert!(!machine_matches(&exe, p, p, v));
    }

    #[test]
    fn three_channels_require_a_matching_detached_signature_and_manifest() {
        let base = GITHUB_RELEASES_PAGE;
        for channel in [Channel::Nsis, Channel::Msi, Channel::Portable] {
            let mut index = serde_json::json!({"tag_name":"v1.6.4", "assets":[]});
            let lookup =
                |index: &serde_json::Value| discover_release(base, index, Ok(channel)).unwrap();
            for name in [
                channel.filename("1.6.4"),
                "latest.json".into(),
                format!("{}.sig", channel.filename("1.6.4")),
            ] {
                assert!(!lookup(&index).update_assets_available);
                index["assets"].as_array_mut().unwrap().push(serde_json::json!({"name":name,"browser_download_url":format!("{base}/download/v1.6.4/{name}")}));
            }
            let result = lookup(&index);
            assert_eq!(result.channel, Some(channel));
            assert!(result.update_assets_available);
            assert_eq!(result.download_url, Some(channel.url(base, "1.6.4")));
            index["assets"][2]["browser_download_url"] =
                serde_json::json!("https://example.invalid/other.sig");
            assert!(!lookup(&index).update_assets_available);
        }
    }
}
