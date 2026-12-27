//! Bind live cleanup targets to their authenticated registry backups.

use super::*;
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, ERROR_KEY_DELETED, HANDLE, WAIT_TIMEOUT};
use windows::Win32::System::Registry::{
    RegNotifyChangeKeyValue, RegQueryInfoKeyW, KEY_NOTIFY, KEY_QUERY_VALUE,
    REG_NOTIFY_CHANGE_ATTRIBUTES, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME,
    REG_NOTIFY_CHANGE_SECURITY, REG_NOTIFY_THREAD_AGNOSTIC,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

struct OpenKey(HKEY);

struct Location {
    root: HKEY,
    sub: String,
    view: REG_SAM_FLAGS,
}

impl Location {
    fn open(&self, rights: REG_SAM_FLAGS) -> Result<Option<OpenKey>, String> {
        if self.sub.is_empty() || self.sub.ends_with('\\') {
            return Err("registry key leaf must not be empty".into());
        }
        let wide = to_wide_name(&self.sub)?;
        let mut key = HKEY::default();
        let status = unsafe {
            RegOpenKeyExW(
                self.root,
                PCWSTR(wide.as_ptr()),
                0,
                rights | self.view,
                &mut key,
            )
        };
        match status {
            ERROR_SUCCESS => Ok(Some(OpenKey(key))),
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(None),
            _ => Err(format!("cannot open registry source (Win32 {})", status.0)),
        }
    }
}

/// A fresh view of the uninstall key, including replacement with identical
/// display fields. Do not hold registry handles across UI confirmation.
pub(crate) fn registration_time(path: &str) -> Option<u64> {
    let (root, sub, view) = parse(path)?;
    let key = Location { root, sub, view }.open(KEY_QUERY_VALUE).ok()??;
    let mut written = windows::Win32::Foundation::FILETIME::default();
    let status = unsafe {
        RegQueryInfoKeyW(
            key.0,
            PWSTR::null(),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            Some(&mut written),
        )
    };
    (status == ERROR_SUCCESS)
        .then_some((u64::from(written.dwHighDateTime) << 32) | u64::from(written.dwLowDateTime))
}

impl OpenKey {
    fn exists(&self) -> Result<bool, String> {
        let status = unsafe {
            RegQueryInfoKeyW(
                self.0,
                PWSTR::null(),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            )
        };
        match status {
            ERROR_SUCCESS => Ok(true),
            ERROR_KEY_DELETED => Ok(false),
            _ => Err(format!("cannot check registry source (Win32 {})", status.0)),
        }
    }
}

impl Drop for OpenKey {
    fn drop(&mut self) {
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

struct ChangeEvent(HANDLE);

impl ChangeEvent {
    fn watch(key: HKEY) -> Result<Self, String> {
        Self::arm(key, false)
    }

    fn new() -> Result<Self, String> {
        unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
            .map(Self)
            .map_err(|error| error.to_string())
    }

    fn arm(key: HKEY, missing: bool) -> Result<Self, String> {
        let event = Self::new()?;
        let filter = if missing {
            REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_SECURITY | REG_NOTIFY_THREAD_AGNOSTIC
        } else {
            REG_NOTIFY_CHANGE_NAME
                | REG_NOTIFY_CHANGE_LAST_SET
                | REG_NOTIFY_CHANGE_ATTRIBUTES
                | REG_NOTIFY_CHANGE_SECURITY
                | REG_NOTIFY_THREAD_AGNOSTIC
        };
        unsafe { RegNotifyChangeKeyValue(key, !missing, filter, event.0, true) }
            .ok()
            .map_err(|error| error.to_string())?;
        Ok(event)
    }

    fn unchanged(&self) -> bool {
        // The event is one-shot. A change anywhere in the subtree permanently
        // invalidates this receipt, including changes reverted before cleanup.
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_TIMEOUT }
    }
}

impl Drop for ChangeEvent {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Arm before reading the inventory. Every handle stays open until the
/// operation finishes or a change invalidates this generation.
pub(crate) struct InstallationWatch(
    Vec<WatchedRoot>,
    #[cfg(test)] Option<std::rc::Rc<ChangeEvent>>,
);

#[cfg(test)]
thread_local! {
    static TEST_LIBRARY_EVENTS: std::cell::RefCell<Vec<std::rc::Weak<ChangeEvent>>> = const { std::cell::RefCell::new(Vec::new()) };
}

struct WatchedRoot {
    key: OpenKey,
    event: std::cell::RefCell<ChangeEvent>,
    missing: Option<Location>,
}

impl WatchedRoot {
    fn unchanged(&self) -> bool {
        let mut event = self.event.borrow_mut();
        if event.unchanged() {
            return true;
        }
        let Some(child) = self.missing.as_ref() else {
            return false;
        };
        // A new sibling is unrelated. Subscribe before probing the missing
        // child, and refuse to reuse the generation if this read raced.
        let Ok(next) = ChangeEvent::arm(self.key.0, true) else {
            return false;
        };
        if !matches!(child.open(KEY_NOTIFY), Ok(None)) || !next.unchanged() {
            return false;
        }
        *event = next;
        true
    }
}

impl InstallationWatch {
    pub(crate) fn start() -> Option<Self> {
        let sources = [
            r"HKLM64\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            r"HKLM32\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            r"HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages",
            r"HKLM64\SOFTWARE\Microsoft\Windows\CurrentVersion\Appx\AppxAllUserStore",
        ];
        Self::from_locations(
            sources
                .into_iter()
                .map(|source| {
                    let (root, sub, view) = parse(source)?;
                    Some(Location { root, sub, view })
                })
                .collect::<Option<Vec<_>>>()?,
        )
    }
    #[cfg(test)]
    fn fixture_event() -> Option<Self> {
        let event = std::rc::Rc::new(ChangeEvent::new().ok()?);
        TEST_LIBRARY_EVENTS.with_borrow_mut(|events| {
            events.retain(|e| e.strong_count() != 0);
            events.push(std::rc::Rc::downgrade(&event));
        });
        Some(Self(Vec::new(), Some(event)))
    }

    #[cfg(test)]
    pub(crate) fn notify_test_libraries() {
        TEST_LIBRARY_EVENTS.with_borrow_mut(|events| {
            for event in events.drain(..).filter_map(|w| w.upgrade()) {
                // Drive the same one-shot event read as a registry notification.
                unsafe { windows::Win32::System::Threading::SetEvent(event.0) }.unwrap();
            }
        });
    }

    pub(crate) fn library_settings() -> Option<Self> {
        #[cfg(test)]
        if crate::safety::test_library_paths().is_some() {
            return Self::fixture_event();
        }
        let sources = [
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders",
            r"HKLM64\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders",
            r"HKLM64\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders",
            r"HKCU\Environment",
        ];
        Self::from_locations(
            sources
                .into_iter()
                .map(|source| {
                    let (root, sub, view) = parse(source)?;
                    Some(Location { root, sub, view })
                })
                .collect::<Option<Vec<_>>>()?,
        )
    }

    pub(crate) fn services() -> Option<Self> {
        let (root, sub, view) = parse(r"HKLM64\SYSTEM\CurrentControlSet\Services")?;
        Self::from_locations(vec![Location { root, sub, view }])
    }

    fn from_locations(locations: Vec<Location>) -> Option<Self> {
        let mut watched = Vec::new();
        for mut location in locations {
            let mut missing = None;
            loop {
                match location.open(KEY_NOTIFY) {
                    Ok(Some(key)) => {
                        let event = ChangeEvent::arm(key.0, missing.is_some()).ok()?;
                        // Close the walk/subscribe gap. A new direct child
                        // invalidates the negative observation immediately.
                        let missing = if let Some(child) = missing {
                            let probe = Location {
                                root: location.root,
                                sub: child,
                                view: location.view,
                            };
                            if probe.open(KEY_NOTIFY).ok()?.is_some() {
                                return None;
                            }
                            Some(probe)
                        } else {
                            None
                        };
                        watched.push(WatchedRoot {
                            key,
                            event: event.into(),
                            missing,
                        });
                        break;
                    }
                    Ok(None) => {
                        missing = Some(location.sub.clone());
                        location.sub.truncate(location.sub.rfind('\\')?);
                    }
                    Err(_) => return None,
                }
            }
        }
        Some(Self(
            watched,
            #[cfg(test)]
            None,
        ))
    }

    pub(crate) fn unchanged(&self) -> bool {
        #[cfg(test)]
        if self.1.as_ref().is_some_and(|event| !event.unchanged()) {
            return false;
        }
        self.0.iter().all(WatchedRoot::unchanged)
    }
}

enum Baseline {
    Tree(ChangeEvent),
    Value {
        name: String,
        raw_digest: String,
        export_digest: String,
        typ: u32,
    },
}

pub(crate) struct RegistrySource {
    key: OpenKey,
    location: Location,
    baseline: Baseline,
}

impl RegistrySource {
    pub(crate) fn capture(target: &str) -> Result<Option<Self>, String> {
        let (path, name) = if target.contains('|') {
            let (path, name) = split_value_path(target).ok_or("invalid registry value path")?;
            validate_value_export(path, name)?;
            (path, Some(name))
        } else {
            (target, None)
        };
        let (root, sub, view) = parse(path).ok_or("invalid registry path")?;
        Self::capture_at(Location { root, sub, view }, path, name)
    }

    fn capture_at(
        location: Location,
        path: &str,
        name: Option<&str>,
    ) -> Result<Option<Self>, String> {
        let rights = KEY_QUERY_VALUE
            | if name.is_some() {
                KEY_SET_VALUE
            } else {
                KEY_NOTIFY
            };
        let Some(key) = location.open(rights)? else {
            return Ok(None);
        };
        let baseline = if let Some(name) = name {
            let Some((bytes, typ)) = read_open_reg_value(key.0, name)? else {
                return Ok(None);
            };
            let export = encode_reg_value(path, name, &bytes, typ)?;
            Baseline::Value {
                name: name.into(),
                raw_digest: crate::path_seal::publication_reader_digest(bytes.as_slice())?,
                export_digest: crate::path_seal::publication_reader_digest(export.as_slice())?,
                typ,
            }
        } else {
            Baseline::Tree(ChangeEvent::watch(key.0)?)
        };
        Ok(Some(Self {
            key,
            location,
            baseline,
        }))
    }

    pub(crate) fn matches_backup(&self, digest: &str) -> bool {
        match &self.baseline {
            Baseline::Tree(event) => event.unchanged(),
            Baseline::Value { export_digest, .. } => export_digest == digest,
        }
    }

    /// Read the exact value from the retained key and reject changes since capture.
    pub(crate) fn verified_value(&self) -> Result<Option<(Vec<u8>, u32)>, String> {
        let Baseline::Value {
            name,
            raw_digest,
            typ,
            ..
        } = &self.baseline
        else {
            return Err("expected a registry value".into());
        };
        if !self.key.exists()? {
            return if self.location.open(KEY_QUERY_VALUE)?.is_none() {
                Ok(None)
            } else {
                Err("registry key was replaced".into())
            };
        }
        let Some((current, kind)) = read_open_reg_value(self.key.0, name)? else {
            return Ok(None);
        };
        if kind != *typ
            || crate::path_seal::publication_reader_digest(current.as_slice())? != *raw_digest
        {
            return Err("registry value changed".into());
        }
        Ok(Some((current, kind)))
    }

    /// true means the live source can still be removed, false means it is gone.
    pub(crate) fn verify(&self) -> Result<bool, String> {
        let Baseline::Tree(event) = &self.baseline else {
            return Ok(self.verified_value()?.is_some());
        };
        if !self.key.exists()? {
            return if self.location.open(KEY_QUERY_VALUE)?.is_none() {
                Ok(false)
            } else {
                Err("registry key was replaced".into())
            };
        }
        if event.unchanged() {
            Ok(true)
        } else {
            Err("registry key or subtree changed".into())
        }
    }

    pub(crate) fn delete_value(&self, target: &str) -> Option<Result<bool, String>> {
        let Baseline::Value { name, .. } = &self.baseline else {
            return None;
        };
        Some((|| {
            crate::safety::is_safe_to_delete_registry(target)
                .map_err(|error| format!("registry delete blocked: {error}"))?;
            let wide = to_wide_name(name)?;
            if !self.verify()? {
                return Ok(false);
            }
            let status = unsafe { RegDeleteValueW(self.key.0, PCWSTR(wide.as_ptr())) };
            match status {
                ERROR_SUCCESS => Ok(true),
                ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND | ERROR_KEY_DELETED => Ok(false),
                _ => Err(format!("registry delete failed (Win32 {})", status.0)),
            }
        })())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;
    use windows::Win32::System::Registry::{
        RegCreateKeyExW, RegDeleteTreeW, RegLoadAppKeyW, RegSetValueExW, KEY_ALL_ACCESS,
        REG_BINARY, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_PROCESS_APPKEY, REG_VALUE_TYPE,
    };

    fn app_hive(directory: &TempDir) -> OpenKey {
        let path = directory.path().join("fixture.hive");
        let wide = to_wide_name(path.to_str().unwrap()).unwrap();
        let mut key = HKEY::default();
        let status = unsafe {
            RegLoadAppKeyW(
                PCWSTR(wide.as_ptr()),
                &mut key,
                KEY_ALL_ACCESS.0,
                REG_PROCESS_APPKEY,
                0,
            )
        };
        assert_eq!(status, ERROR_SUCCESS);
        OpenKey(key)
    }

    fn create(root: HKEY, sub: &str) -> OpenKey {
        let wide = to_wide_name(sub).unwrap();
        let mut key = HKEY::default();
        let status = unsafe {
            RegCreateKeyExW(
                root,
                PCWSTR(wide.as_ptr()),
                0,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_ALL_ACCESS,
                None,
                &mut key,
                None,
            )
        };
        assert_eq!(status, ERROR_SUCCESS);
        OpenKey(key)
    }

    fn write(key: HKEY, name: &str, typ: REG_VALUE_TYPE, data: &[u8]) {
        let wide = to_wide_name(name).unwrap();
        assert_eq!(
            unsafe { RegSetValueExW(key, PCWSTR(wide.as_ptr()), 0, typ, Some(data)) },
            ERROR_SUCCESS
        );
    }

    #[test]
    fn missing_installation_root_ignores_sibling_writes_but_sees_creation() {
        let temp = TempDir::new("watch-missing");
        let hive = app_hive(&temp);
        let sibling = create(hive.0, r"Parent\Sibling");
        let watch = InstallationWatch::from_locations(vec![Location {
            root: hive.0,
            sub: r"Parent\Uninstall".into(),
            view: REG_SAM_FLAGS(0),
        }])
        .unwrap();
        for value in 0..7u32 {
            write(sibling.0, "value", REG_DWORD, &value.to_le_bytes());
            let _other = create(hive.0, &format!(r"Parent\Another{value}"));
            assert!(watch.unchanged());
        }
        let _key = create(hive.0, r"Parent\Uninstall\App");
        assert!(!watch.unchanged());
    }

    #[test]
    fn observed_inventory_aliases_veto_the_same_ownership_after_refresh() {
        use windows::Win32::System::Registry::{REG_EXPAND_SZ, REG_SZ};
        let _lock = crate::test_support::EnvLock::new();
        let temp = TempDir::new("private-registration");
        let _value = crate::test_support::EnvVar::set("REMOVA_TEST_PRIVATE_LOCATION", temp.path());
        let hive = app_hive(&temp);
        let root = temp.subdir("Editor");
        let child = temp.subdir("Editor/Companion");
        let other = temp.subdir("Independent");
        let raw = r"%REMOVA_TEST_PRIVATE_LOCATION%\Editor\Companion";
        for alias in ["HKLM32", "HKLM64", "HKCU"] {
            let sub = format!(r"{alias}\Software\Uninstall");
            let product = create(hive.0, &format!(r"{sub}\Fixture"));
            let set = |ty, text: &str| {
                let bytes: Vec<_> = crate::fsutil::to_wide(text)
                    .into_iter()
                    .flat_map(u16::to_le_bytes)
                    .collect();
                write(product.0, "InstallLocation", ty, &bytes);
            };
            for (ty, text) in [
                (REG_SZ, child.to_str().unwrap()),
                (REG_EXPAND_SZ, child.to_str().unwrap()),
                (REG_EXPAND_SZ, raw),
            ] {
                set(REG_SZ, other.to_str().unwrap());
                let watch = InstallationWatch::from_locations(vec![Location {
                    root: hive.0,
                    sub: sub.clone(),
                    view: REG_SAM_FLAGS(0),
                }])
                .unwrap();
                assert!(watch.unchanged());
                set(ty, text);
                assert!(!watch.unchanged());
                let mut rows = Vec::new();
                crate::apps::collect_uninstall(hive.0, &sub, REG_SAM_FLAGS(0), alias, &mut rows)
                    .unwrap();
                assert_eq!(rows.len(), 1);
                let index = crate::protection::Owners::from_rows(&rows, None, true);
                assert!(index.verify(root.to_str().unwrap()).is_err());
                assert!(index.verify(other.to_str().unwrap()).is_ok());
                let _fixture = crate::apps::inventory_test_support::use_source(move || {
                    (
                        rows.clone(),
                        crate::scan_contract::ScanCompleteness::complete(),
                    )
                });
                let orphan = crate::orphans::CleanupOwnership::read();
                assert!(orphan.verify(&root).is_err());
                assert!(orphan.verify(&other).is_ok());
            }
        }
    }

    #[test]
    fn backed_registry_checks_subtree_changes_and_same_name_recreation() {
        let temp = TempDir::new("registry-tree-receipt");
        let hive = app_hive(&temp);
        let root = create(hive.0, "Software\\Vendor");
        let capture = || {
            RegistrySource::capture_at(
                Location {
                    root: hive.0,
                    sub: "Software\\Vendor".into(),
                    view: REG_SAM_FLAGS(0),
                },
                "HKCU\\Software\\Vendor",
                None,
            )
            .unwrap()
            .unwrap()
        };
        let receipt = capture();
        assert!(receipt.matches_backup("authenticated tree export"));
        assert_eq!(receipt.verify(), Ok(true));
        drop(create(root.0, "LateChild"));
        assert!(receipt.verify().unwrap_err().contains("subtree changed"));
        let receipt = capture();
        let child = create(root.0, "LateChild");
        write(child.0, "setting", REG_BINARY, b"new");
        assert!(receipt.verify().unwrap_err().contains("subtree changed"));
        let receipt = capture();
        let wide = to_wide_name("Software\\Vendor").unwrap();
        assert_eq!(
            unsafe { RegDeleteTreeW(hive.0, PCWSTR(wide.as_ptr())) },
            ERROR_SUCCESS
        );
        assert_eq!(receipt.verify(), Ok(false));
        drop(create(hive.0, "Software\\Vendor"));
        assert!(receipt.verify().unwrap_err().contains("replaced"));
    }

    #[test]
    fn backed_registry_value_checks_raw_type_and_bytes_without_freezing_siblings() {
        let temp = TempDir::new("registry-value-receipt");
        let hive = app_hive(&temp);
        let root = create(hive.0, "Software\\Vendor");
        let name = "Setting";
        let path = r"HKCU\Software\Vendor";
        let safe_target = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run|Setting";
        let data = [0, 1, 2, 3];
        write(root.0, name, REG_BINARY, &data);
        let receipt = RegistrySource::capture_at(
            Location {
                root: hive.0,
                sub: "Software\\Vendor".into(),
                view: REG_SAM_FLAGS(0),
            },
            path,
            Some(name),
        )
        .unwrap()
        .unwrap();
        let export = encode_reg_value(path, name, &data, REG_BINARY.0).unwrap();
        assert!(receipt.matches_backup(
            &crate::path_seal::publication_reader_digest(export.as_slice()).unwrap()
        ));
        assert!(!receipt.matches_backup("different export"));
        write(root.0, "Other", REG_BINARY, b"updated");
        assert_eq!(receipt.verify(), Ok(true));
        write(root.0, name, REG_DWORD, &data);
        assert!(receipt.verify().unwrap_err().contains("value changed"));
        write(root.0, name, REG_BINARY, b"changed");
        assert!(receipt.verify().unwrap_err().contains("value changed"));
        assert!(receipt.delete_value(safe_target).unwrap().is_err());
        assert_eq!(
            read_open_reg_value(root.0, name).unwrap().unwrap().0,
            b"changed"
        );
        let wide = to_wide_name(name).unwrap();
        assert_eq!(
            unsafe { RegDeleteValueW(root.0, PCWSTR(wide.as_ptr())) },
            ERROR_SUCCESS
        );
        assert_eq!(receipt.verify(), Ok(false));
        write(root.0, name, REG_BINARY, &data);
        assert_eq!(receipt.verify(), Ok(true));
        assert_eq!(receipt.delete_value(safe_target), Some(Ok(true)));
        assert_eq!(receipt.verify(), Ok(false));
        assert!(read_open_reg_value(root.0, "Other").unwrap().is_some());
        let key_name = to_wide_name("Software\\Vendor").unwrap();
        assert_eq!(
            unsafe { RegDeleteTreeW(hive.0, PCWSTR(key_name.as_ptr())) },
            ERROR_SUCCESS
        );
        let replacement = create(hive.0, "Software\\Vendor");
        write(replacement.0, name, REG_BINARY, &data);
        assert!(receipt
            .delete_value(safe_target)
            .unwrap()
            .unwrap_err()
            .contains("replaced"));
        assert_eq!(
            read_open_reg_value(replacement.0, name).unwrap().unwrap().0,
            data
        );
    }
}
