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
    #[cfg(test)]
    if let Some(paths) = super::test_library_paths() {
        return paths;
    }
    [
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
    ]
    .into_iter()
    .filter_map(crate::sysops::lookup_known_folder)
    .collect()
}

fn roots(paths: &[PathBuf]) -> ProtectedRoots {
    ProtectedRoots::collect(paths.iter().filter_map(|p| p.to_str()))
}

// Cache only the shell locations while the corresponding settings have not
// changed. Final authorization reads the current identities independently.
struct Settings {
    watch: Option<InstallationWatch>,
    names: crate::ignore::IgnoreList,
}

impl Settings {
    fn current(&self) -> bool {
        self.watch
            .as_ref()
            .is_some_and(InstallationWatch::unchanged)
    }
}

thread_local! {
    static SETTINGS: std::cell::RefCell<Option<Settings>> = const { std::cell::RefCell::new(None) };
}

fn names() -> crate::ignore::IgnoreList {
    crate::ignore::IgnoreList {
        paths: locations()
            .into_iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect(),
        ..Default::default()
    }
}

fn with_names(test: impl FnOnce(&crate::ignore::IgnoreList) -> bool) -> bool {
    #[cfg(test)]
    if super::test_library_paths().is_some() {
        return test(&names());
    }
    SETTINGS.with_borrow_mut(|slot| {
        if !slot.as_ref().is_some_and(Settings::current) {
            let watch = InstallationWatch::library_settings();
            *slot = Some(Settings {
                watch,
                names: names(),
            });
        }
        let settings = slot.as_ref().expect("locations initialized");
        test(&settings.names)
    })
}

pub(crate) fn includes_root(path: &str) -> bool {
    if path.as_bytes().get(1) != Some(&b':') && !path.starts_with('\\') {
        return false;
    }
    let candidate = crate::ignore::IgnoreList {
        paths: vec![path.to_owned()],
        ..Default::default()
    };
    with_names(|libraries| {
        libraries
            .paths
            .iter()
            .any(|root| crate::ignore::is_path_ignored(&candidate, root))
    })
}

pub(super) fn under_root(path: &str) -> bool {
    with_names(|libraries| crate::ignore::is_path_ignored(libraries, path))
}

/// One guard per pinned tree. Subscribe before resolving paths, and check
/// again both before a disposition and before closing the pending handle.
pub(crate) struct Guard {
    watch: Option<InstallationWatch>,
    index: ProtectedRoots,
    #[cfg(test)]
    fixture: Option<Vec<PathBuf>>,
}
impl Guard {
    pub(crate) fn new() -> Self {
        let watch = InstallationWatch::library_settings();
        let index = roots(&locations());
        Self {
            watch,
            index,
            #[cfg(test)]
            fixture: super::test_library_paths(),
        }
    }
    pub(crate) fn check(&self, path: &str) -> Result<(), &'static str> {
        #[cfg(test)]
        if self.fixture != super::test_library_paths() {
            return Err(UNKNOWN);
        }
        if let Some(watch) = &self.watch {
            if !watch.unchanged() {
                return Err(UNKNOWN);
            }
            self.index.verify_library_target(path)?;
            if !watch.unchanged() {
                return Err(UNKNOWN);
            }
        } else {
            // A missing subscription is never a reason to reuse an older list.
            roots(&locations()).verify_library_target(path)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
