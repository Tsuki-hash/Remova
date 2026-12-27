//! Personal libraries can live outside a profile and have arbitrary names.
//! Resolve their settings without enumerating library contents. All values
//! here only restrict access. They never grant permission for an operation.
use crate::protection::{tree::UNKNOWN, ProtectedRoots};
use crate::regops::InstallationWatch;
use std::path::PathBuf;
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_OneDrive,
    FOLDERID_Pictures, FOLDERID_PublicDesktop, FOLDERID_PublicDocuments, FOLDERID_PublicDownloads,
    FOLDERID_PublicMusic, FOLDERID_PublicPictures, FOLDERID_PublicVideos, FOLDERID_Videos,
};

fn locations() -> Vec<PathBuf> {
    crate::sysops::library_references(&[
        &FOLDERID_Desktop,
        &FOLDERID_Documents,
        &FOLDERID_Downloads,
        &FOLDERID_Pictures,
        &FOLDERID_Music,
        &FOLDERID_Videos,
        &FOLDERID_OneDrive,
        &FOLDERID_PublicDesktop,
        &FOLDERID_PublicDocuments,
        &FOLDERID_PublicDownloads,
        &FOLDERID_PublicPictures,
        &FOLDERID_PublicMusic,
        &FOLDERID_PublicVideos,
    ])
}

fn roots(paths: &[PathBuf]) -> ProtectedRoots {
    ProtectedRoots::resolved(paths)
}

// Cache only the shell locations while the corresponding settings have not
// changed. Final authorization reads the current identities independently.
struct Settings {
    watch: Option<InstallationWatch>,
    index: ProtectedRoots,
}

impl Settings {
    fn current(&self) -> bool {
        self.watch
            .as_ref()
            .is_some_and(InstallationWatch::unchanged)
            && self.index.verify_links().is_ok()
    }
}

thread_local! {
    static SETTINGS: std::cell::RefCell<Option<Settings>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(super) fn reset_test_settings() {
    InstallationWatch::notify_test_libraries();
    SETTINGS.with_borrow_mut(|slot| *slot = None);
}

#[cfg(test)]
thread_local! {
    pub(crate) static NAME_CHECKS: std::cell::Cell<usize> = const {std::cell::Cell::new(0)};
}

fn with_names<T>(test: impl FnOnce(&[String]) -> T) -> T {
    #[cfg(test)]
    NAME_CHECKS.set(NAME_CHECKS.get() + 1);
    SETTINGS.with_borrow_mut(|slot| {
        if !slot.as_ref().is_some_and(Settings::current) {
            let watch = InstallationWatch::library_settings();
            *slot = Some(Settings {
                watch,
                index: roots(&locations()),
            });
        }
        let settings = slot.as_ref().expect("locations initialized");
        test(settings.index.library_keys())
    })
}

pub(crate) fn includes_root(path: &str) -> bool {
    if path.as_bytes().get(1) != Some(&b':') && !path.starts_with('\\') {
        return false;
    }
    with_names(|libraries| {
        libraries
            .iter()
            .any(|root| crate::ignore::resolved_path_contains(path, root))
    })
}

pub(super) fn classify(path: &str) -> (bool, bool) {
    with_names(|libraries| {
        let mut under = false;
        for root in libraries {
            if crate::ignore::resolved_path_contains(path, root) {
                return (true, false);
            }
            under |= crate::ignore::resolved_path_contains(root, path);
        }
        (false, under)
    })
}

/// One guard per pinned tree. Subscribe before resolving paths, and check
/// again both before a disposition and before closing the pending handle.
pub(crate) struct Guard {
    watch: Option<InstallationWatch>,
    index: ProtectedRoots,
}
impl Guard {
    pub(crate) fn new() -> Self {
        let watch = InstallationWatch::library_settings();
        let index = roots(&locations());
        Self { watch, index }
    }

    pub(crate) fn check(&self, path: &str) -> Result<(), &'static str> {
        self.verify(path, None, false)
    }

    pub(crate) fn check_path(&self, path: &std::path::Path) -> std::io::Result<()> {
        self.check(
            path.to_str()
                .ok_or_else(|| std::io::Error::other(UNKNOWN))?,
        )
        .map_err(std::io::Error::other)
    }

    pub(crate) fn check_pin(
        &self,
        path: &std::path::Path,
        pin: &crate::fsutil::DirPin,
    ) -> std::io::Result<()> {
        self.verify(
            path.to_str()
                .ok_or_else(|| std::io::Error::other(UNKNOWN))?,
            Some(pin.file_identity()?),
            false,
        )
        .map_err(std::io::Error::other)
    }

    /// Keep the package check active while working on its separate shims.
    /// The package handle is held and consumed last by the caller.
    pub(crate) fn bind_pin<'a>(
        &'a self,
        path: &'a std::path::Path,
        pin: &crate::fsutil::DirPin,
    ) -> std::io::Result<impl Fn() -> std::io::Result<()> + use<'a>> {
        let path = path
            .to_str()
            .ok_or_else(|| std::io::Error::other(UNKNOWN))?;
        let identity = Some(pin.file_identity()?);
        self.verify(path, identity, false)
            .map_err(std::io::Error::other)?;
        Ok(move || {
            self.verify(path, identity, true)
                .map_err(std::io::Error::other)
        })
    }

    fn verify(
        &self,
        path: &str,
        identity: Option<(u32, u64)>,
        checked: bool,
    ) -> Result<(), &'static str> {
        if !checked && super::is_profile_library_root(path) {
            return Err(crate::protection::tree::PROTECTED);
        }
        if let Some(watch) = &self.watch {
            if !watch.unchanged() {
                return Err(UNKNOWN);
            }
            // A new link can protect the current object or an unrelated
            // sibling. Only reuse a pinned decision while both kinds of
            // evidence are current. A stale index can never grant permission.
            let original = if checked {
                self.index.verify_links()
            } else {
                self.index.verify_library_target(path, identity)
            };
            if original == Err(UNKNOWN) {
                roots(&locations()).verify_library_target(path, identity)?;
            } else {
                original?;
            }
            if !watch.unchanged() {
                return Err(UNKNOWN);
            }
        } else {
            // Never reuse either a target decision or the old names without a subscription.
            roots(&locations()).verify_library_target(path, identity)?;
        }
        Ok(())
    }
}

/// Bound to a single target whose handle and parent chain remain pinned.
/// Only the target identity check can be reused. Each call still verifies
/// notifications and checks references that can change outside that chain.
pub(crate) struct PinnedLibraryCheck<'a> {
    guard: Guard,
    path: &'a str,
    identity: Option<(u32, u64)>,
    checked: bool,
}

impl<'a> PinnedLibraryCheck<'a> {
    pub(crate) fn new(path: &'a str, identity: Option<(u32, u64)>) -> Self {
        Self {
            guard: Guard::new(),
            path,
            identity,
            checked: false,
        }
    }

    pub(crate) fn verify(&mut self) -> Result<(), &'static str> {
        self.guard.verify(self.path, self.identity, self.checked)?;
        self.checked = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsubscribed_guard_rereads_even_after_a_positive_check() {
        let dir = crate::test_support::TempDir::new("unsubscribed-library");
        let safe = dir.subdir("Target");
        crate::safety::with_test_libraries(vec![], || {
            let mut guard = PinnedLibraryCheck::new(safe.to_str().unwrap(), None);
            guard.guard.watch = None;
            guard.verify().unwrap();
            crate::safety::replace_test_libraries(vec![safe.clone()]);
            assert!(guard.verify().is_err());
        });
    }

    #[test]
    fn relocating_and_reverting_before_the_next_write_invalidates_the_original_watch() {
        let tmp = crate::test_support::TempDir::new("changed-library");
        let safe = tmp.subdir("separate");
        let name = safe.to_str().unwrap();
        crate::safety::with_test_libraries(vec![], || {
            let original = Guard::new();
            assert!(original.watch.is_some());
            original.check(name).unwrap();
            assert!(!includes_root(name));
            crate::safety::replace_test_libraries(vec![safe.clone()]);
            assert!(includes_root(name));
            crate::safety::replace_test_libraries(vec![]);
            assert!(!includes_root(name));
            assert!(original.check(name).is_err());
            Guard::new().check(name).unwrap();
        });
    }

    #[test]
    fn shell_and_target_names_never_expand_literal_environment_tokens() {
        use crate::test_support::{EnvLock, EnvVar, TempDir};
        let _lock = EnvLock::new();
        let _label = EnvVar::set("REMOVA_TEST_LIBRARY_NAME", "PicturesHere");
        let root = TempDir::new("library-variables");
        let literal = root.subdir("%REMOVA_TEST_LIBRARY_NAME%");
        let expanded = root.subdir("PicturesHere");
        for (library, other) in [(&literal, &expanded), (&expanded, &literal)] {
            let personal = library.join("Viewer");
            let different = other.join("Viewer");
            std::fs::create_dir_all(&personal).unwrap();
            std::fs::create_dir_all(&different).unwrap();
            crate::safety::with_test_libraries(vec![library.clone()], || {
                let guard = Guard::new();
                for protected in [library.as_path(), root.path()] {
                    let path = protected.to_str().unwrap();
                    assert!(crate::safety::is_user_data_path(path));
                    assert!(!crate::safety::is_safe_restore_target(protected));
                    assert!(guard.check(path).is_err());
                }
                let name = other.to_str().unwrap();
                assert!(guard.check(name).is_ok());
                assert!(!crate::safety::is_user_data_path(name));
                assert!(crate::safety::is_safe_restore_target(other));
                assert!(crate::safety::is_user_library_path(
                    personal.to_str().unwrap()
                ));
                assert!(!crate::safety::is_user_library_path(
                    different.to_str().unwrap()
                ));
                let rule = crate::ignore::IgnoreList {
                    paths: vec![literal.display().to_string()],
                    ..Default::default()
                };
                assert!(crate::ignore::is_path_ignored(
                    &rule,
                    expanded.to_str().unwrap()
                ));
            });
        }
    }

    #[test]
    fn resolved_library_names_are_not_environment_expressions() {
        let tmp = crate::test_support::TempDir::new("literal-libraries");
        let parent = tmp.subdir("100% local");
        let library = parent.join("100% photos");
        std::fs::create_dir_all(&library).unwrap();
        let safe = tmp.subdir("separate");
        crate::safety::with_test_libraries(vec![library.clone()], || {
            let guard = Guard::new();
            assert!(guard.check(library.to_str().unwrap()).is_err());
            assert!(guard.check(parent.to_str().unwrap()).is_err());
            assert!(guard.check(safe.to_str().unwrap()).is_ok());
        });
        let unresolved =
            ProtectedRoots::collect([r"C:\%REMOVA_UNRESOLVED_LOCATION_FOR_TEST%\App"].into_iter());
        assert!(unresolved.verify(safe.to_str().unwrap()).is_err());
    }

    #[test]
    fn relocated_libraries_restrict_whole_trees_and_allow_separate_children() {
        let fixture = crate::test_support::TempDir::new("library-boundary");
        let parent = fixture.subdir("Personal");
        let own = parent.join("Landing Zone");
        let child = own.join("ReviewedApp");
        let sibling = parent.join("Landing Zone Extra");
        std::fs::create_dir_all(&child).unwrap();
        std::fs::create_dir_all(&sibling).unwrap();
        let key = own.to_str().unwrap();
        crate::safety::with_test_libraries(vec![own.clone()], || {
            let guard = Guard::new();
            for name in [
                key.to_string(),
                key.to_uppercase().replace('\\', "/"),
                format!(r"{key}. "),
                format!(r"\\?\{key}"),
                parent.to_string_lossy().into_owned(),
            ] {
                assert!(crate::safety::is_user_data_path(&name), "{name}");
                assert!(!crate::safety::is_safe_fs_for_delete(std::path::Path::new(
                    &name
                )));
                assert!(!crate::safety::is_safe_restore_target(
                    std::path::Path::new(&name)
                ));
            }
            assert!(guard.check(key).is_err());
            assert!(guard.check(parent.to_str().unwrap()).is_err());
            assert!(guard.check(child.to_str().unwrap()).is_ok());
            assert!(guard.check(sibling.to_str().unwrap()).is_ok());
            assert!(crate::safety::is_user_library_path(child.to_str().unwrap()));
            assert!(crate::safety::is_safe_restore_target(&child));
            assert!(!crate::safety::is_user_library_path(
                sibling.to_str().unwrap()
            ));
        });
    }
}
