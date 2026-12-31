use super::nsis::INSTALL_CHANNEL;
use super::tests::{nsis_uninstaller, temp_nsis_dir};
use super::update_channel_exit;
use crate::fsutil::to_wide;
use std::path::Path;
use std::{env, fs, process::Command};
use windows::core::PCWSTR;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::*;

const CHILD: &str = "REMOVA_CHANNEL_TEST_HIVE";

// The parent writes only below a newly created volatile test key.
// The child maps its own HKCU reads there before calling the production
// gate. No real product registration is created or changed.
struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}
fn create(parent: HKEY, name: &str) -> Key {
    let mut key = HKEY::default();
    let mut disposition = REG_CREATE_KEY_DISPOSITION::default();
    assert_eq!(
        unsafe {
            RegCreateKeyExW(
                parent,
                PCWSTR(to_wide(name).as_ptr()),
                0,
                PCWSTR::null(),
                REG_OPTION_VOLATILE,
                KEY_ALL_ACCESS,
                None,
                &mut key,
                Some(&mut disposition),
            )
        },
        ERROR_SUCCESS
    );
    let key = Key(key);
    assert_eq!(disposition, REG_CREATED_NEW_KEY);
    key
}
struct Root {
    key: Key,
    name: String,
}
impl Drop for Root {
    fn drop(&mut self) {
        unsafe {
            let _ = RegDeleteTreeW(self.key.0, PCWSTR::null());
            let _ = RegDeleteKeyW(HKEY_CURRENT_USER, PCWSTR(to_wide(&self.name).as_ptr()));
        }
    }
}
impl Root {
    fn write(&self, path: &str, name: &str, value: &str) {
        let key = create(self.key.0, path);
        let bytes: Vec<_> = to_wide(value)
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(
            unsafe {
                RegSetValueExW(
                    key.0,
                    PCWSTR(to_wide(name).as_ptr()),
                    0,
                    REG_SZ,
                    Some(&bytes),
                )
            },
            ERROR_SUCCESS
        );
    }
}

#[test]
fn compiled_channel_reads_installed_layout_and_registration() {
    if let Ok(root) = env::var(CHILD) {
        let mut key = HKEY::default();
        assert_eq!(
            unsafe {
                RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(to_wide(&root).as_ptr()),
                    0,
                    KEY_READ,
                    &mut key,
                )
            },
            ERROR_SUCCESS
        );
        let key = Key(key);
        assert_eq!(
            unsafe { RegOverridePredefKey(HKEY_CURRENT_USER, key.0) },
            ERROR_SUCCESS
        );
        let mut config = tauri::Config::default();
        assert_eq!(update_channel_exit(&config), 43);
        config.plugins.0.insert(
            "updater".into(),
            serde_json::json!({"pubkey":"fixture","requireSignedVersion":true}),
        );
        let result = update_channel_exit(&config);
        assert_eq!(
            unsafe { RegOverridePredefKey(HKEY_CURRENT_USER, HKEY::default()) },
            ERROR_SUCCESS
        );
        println!("channel-result={result}");
        return;
    }
    let tmp = temp_nsis_dir("runtime-channel");
    let name = format!(
        "Software\\{}",
        tmp.path().file_name().unwrap().to_string_lossy()
    );
    let root = Root {
        key: create(HKEY_CURRENT_USER, &name),
        name,
    };
    let prepare =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/prepare-application-signing.mjs");
    let output = Command::new("node")
        .arg(prepare)
        .arg(env::current_exe().unwrap())
        .arg(tmp.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let dir = crate::fsutil::long_path_form(&tmp.join("nsis")).unwrap();
    let location = Path::new(&dir);
    let marker = location.join(".remova-install-channel");
    let probe = |expected: i32| {
        let child = Command::new(location.join("remova.exe"))
            .env(CHILD, &root.name)
            .args([
                "--exact",
                std::thread::current().name().unwrap(),
                "--nocapture",
            ])
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&child.stdout);
        assert!(
            child.status.success() && log.contains(&format!("channel-result={expected}")),
            "{log} {}",
            String::from_utf8_lossy(&child.stderr)
        );
        println!("verified installed channel status {expected}");
    };
    fs::write(location.join("uninstall.exe"), nsis_uninstaller(84_992)).unwrap();
    fs::write(&marker, INSTALL_CHANNEL).unwrap();
    let elevated = crate::sysops::is_process_elevated().unwrap();
    probe(if elevated { 44 } else { 45 });
    root.write(r"Software\remova\Remova", "", &dir);
    root.write(
        r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Remova",
        "UninstallString",
        &format!(r#""{dir}\uninstall.exe""#),
    );
    probe(if elevated { 44 } else { 40 });
    fs::write(&marker, format!("{INSTALL_CHANNEL}\n")).unwrap();
    probe(if elevated { 44 } else { 45 });
    fs::write(&marker, INSTALL_CHANNEL).unwrap();
    probe(if elevated { 44 } else { 40 });
}
