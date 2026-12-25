//! Bind each auxiliary registry object to the data observed during analysis.
//! No handles or cleartext value data are retained while the UI is open.
use super::{CleanupItem, APP_OBJECT_CHANGED};
use crate::regops;

#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) enum Mark {
    Key(u64, Option<String>),
    Value(u32, String),
    Missing,
    Unverified,
}

impl Mark {
    pub(super) fn capture(item: &CleanupItem) -> Self {
        let mark = Self::read(&item.path);
        if let Self::Key(_, Some(target)) = &mark {
            if !item
                .evidence
                .iter()
                .any(|e| e.code == "app_paths" && e.detail == *target)
            {
                return Self::Unverified;
            }
        }
        mark
    }

    fn read(path: &str) -> Self {
        #[cfg(test)]
        if let Some(m) = MOCK.with(|v| v.borrow().clone()) {
            return m;
        }
        if let Some((key, name)) = regops::split_value_path(path) {
            return match regops::read_reg_value_bytes(key, name) {
                Ok(Some((bytes, typ))) => {
                    match crate::path_seal::publication_reader_digest(bytes.as_slice()) {
                        Ok(hash) => Self::Value(typ, hash),
                        Err(_) => Self::Unverified,
                    }
                }
                Ok(None) => Self::Missing,
                Err(_) => Self::Unverified,
            };
        }
        let Some(stamp) = regops::registration_time(path) else {
            return if regops::key_present(path) == Some(false) {
                Self::Missing
            } else {
                Self::Unverified
            };
        };
        let target = if path.to_ascii_lowercase().contains(r"\app paths\") {
            let Some(value) = crate::regscan::read_string_default(path) else {
                return Self::Unverified;
            };
            if regops::registration_time(path) != Some(stamp) {
                return Self::Unverified;
            }
            Some(value)
        } else {
            None
        };
        Self::Key(stamp, target)
    }

    pub(super) fn verify(&self, path: &str) -> Result<bool, String> {
        let now = Self::read(path);
        if now == Self::Missing {
            return Ok(false);
        }
        if now == Self::Unverified || *self != now {
            return Err(APP_OBJECT_CHANGED.into());
        }
        Ok(true)
    }
}

#[cfg(test)]
thread_local! {static MOCK:std::cell::RefCell<Option<Mark>>=const{std::cell::RefCell::new(None)};}

#[test]
fn app_paths_ownership_is_bound_to_the_original_view_value_and_generation() {
    let _guard = super::test_lock();
    for view in ["HKCU", "HKLM32", "HKLM64"] {
        let path =
            format!(r"{view}\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\Editor.exe");
        let mut item = super::tests::cleanup_item(&path);
        item.kind = crate::scanner::ItemKind::Registry;
        let target = r"C:\Editor\Editor.exe".to_string();
        item.evidence = vec![crate::scanner::Evidence {
            code: "app_paths".into(),
            label: String::new(),
            weight: 50,
            detail: target.clone(),
        }];
        let original = Mark::Key(1, Some(target.clone()));
        MOCK.with(|v| v.replace(Some(original.clone())));
        let items = std::slice::from_mut(&mut item);
        let revision = super::remember_for_display("app-paths-test", items);
        let snapshot = super::resolve_app_files("app-paths-test", revision, items).unwrap();
        assert_eq!(snapshot.verify_registry_target(&path), Ok(true));
        for changed in [
            Mark::Key(1, Some(r"D:\Other\Editor.exe".into())),
            Mark::Key(2, Some(target.clone())),
            Mark::Unverified,
        ] {
            MOCK.with(|v| v.replace(Some(changed)));
            assert!(snapshot.verify_registry_target(&path).is_err());
            assert!(snapshot.check_registry(items).is_err());
        }
        MOCK.with(|v| v.replace(Some(Mark::Missing)));
        assert_eq!(snapshot.verify_registry_target(&path), Ok(false));
        MOCK.with(|v| v.replace(None));
    }
}

#[test]
fn monitor_authorization_expires_when_a_key_or_run_value_is_replaced() {
    let _guard = super::test_lock();
    let scope = super::AllowScope::Monitor;
    for (path, old, new) in [
        (
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run|Tray",
            Mark::Value(1, "first".into()),
            Mark::Value(1, "replacement".into()),
        ),
        (
            r"HKLM64\Software\Microsoft\Windows\CurrentVersion\Uninstall\Tray",
            Mark::Key(1, None),
            Mark::Key(2, None),
        ),
    ] {
        let mut item = super::tests::cleanup_item(path);
        item.kind = crate::scanner::ItemKind::Registry;
        let mut items = vec![item];
        MOCK.with(|v| v.replace(Some(old)));
        let revision = super::remember(scope, &mut items);
        let (_, snapshot) = super::resolve_scoped_snapshot(scope, revision, &items).unwrap();
        assert_eq!(snapshot.verify_registry_target(path), Ok(true));
        for changed in [new, Mark::Unverified, Mark::Missing] {
            MOCK.with(|v| v.replace(Some(changed)));
            assert!(super::resolve_scoped_items(scope, revision, &items).is_err());
            assert!(snapshot.check_registry(&items).is_err());
            assert_ne!(snapshot.verify_registry_target(path), Ok(true));
        }
    }
    MOCK.with(|v| v.replace(None));
}

#[test]
fn initial_capture_keeps_only_verified_monitor_objects() {
    for root in ["HKCU", "HKLM32", "HKLM64"] {
        for suffix in [r"Run|Example", r"Uninstall\Example"] {
            let path = format!(r"{root}\Software\Microsoft\Windows\CurrentVersion\{suffix}");
            let mut item = super::tests::cleanup_item(&path);
            item.kind = crate::scanner::ItemKind::Registry;
            for mark in [Mark::Missing, Mark::Unverified] {
                MOCK.with(|v| v.replace(Some(mark)));
                assert!(super::scope_items(std::slice::from_ref(&item)).is_empty());
            }
            MOCK.with(|v| v.replace(Some(Mark::Key(3, None))));
            assert_eq!(super::scope_items(&[item]).len(), 1);
            MOCK.with(|v| v.replace(None));
        }
    }
}
