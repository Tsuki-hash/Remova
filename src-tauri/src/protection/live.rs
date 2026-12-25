//! Keep the original approval and check for changes through the last member.
//! Backup and removal never share a generation across a vendor handoff.
use super::{tree::UNKNOWN, Owners};
use crate::{apps::InstalledApp, orphans::CleanupOwnership, scan_allow::AppFileSnapshot};
use std::path::Path;

#[derive(Clone, Copy)]
pub(crate) enum RemovalOwner<'a> {
    Orphan,
    Registered(Option<&'a InstalledApp>),
}

enum Index {
    Orphan(CleanupOwnership),
    Registered(Owners),
}

impl RemovalOwner<'_> {
    fn read(self) -> Index {
        match self {
            Self::Orphan => Index::Orphan(CleanupOwnership::read()),
            Self::Registered(app) => Index::Registered(Owners::read(app)),
        }
    }
}

struct Generation {
    index: Index,
    watch: Option<crate::regops::InstallationWatch>,
}

pub(crate) struct LiveOwnership<'a> {
    owner: RemovalOwner<'a>,
    scan: Option<&'a AppFileSnapshot>,
    generation: Option<Generation>,
    #[cfg(test)]
    refreshes: usize,
}

impl<'a> LiveOwnership<'a> {
    pub(crate) fn new(owner: RemovalOwner<'a>, scan: Option<&'a AppFileSnapshot>) -> Self {
        Self {
            owner,
            scan,
            generation: None,
            #[cfg(test)]
            refreshes: 0,
        }
    }

    /// Per-tree state only lives while that exact tree and its parents are
    /// pinned. Never reuse a path decision for a subsequently acquired tree.
    pub(crate) fn for_tree<'b>(
        &'b mut self,
        path: &'b str,
    ) -> impl FnMut() -> Result<(), &'static str> + 'b + use<'a, 'b> {
        let mut checked = false;
        move || {
            let changed = self
                .generation
                .as_ref()
                .and_then(|g| g.watch.as_ref())
                .is_none_or(|w| !w.unchanged());
            if changed {
                #[cfg(test)]
                {
                    self.refreshes += 1;
                }
                // Substituted inventories have no corresponding native events.
                #[cfg(test)]
                let simulated = crate::apps::inventory_test_support::current().is_some();
                #[cfg(not(test))]
                let simulated = false;
                let watch = if simulated {
                    None
                } else {
                    crate::regops::InstallationWatch::start()
                };
                if let Some(scan) = self.scan {
                    scan.verify_registration()
                        .map_err(|_| crate::scan_allow::APP_OBJECT_CHANGED)?;
                }
                let index = self.owner.read();
                self.generation = Some(Generation { index, watch });
                checked = false;
            }
            let generation = self.generation.as_ref().ok_or(UNKNOWN)?;
            if !checked {
                match &generation.index {
                    Index::Orphan(index) => index.verify(Path::new(path))?,
                    Index::Registered(index) => index.verify(path)?,
                }
                checked = true;
            }
            // An event during enumeration or authorization invalidates that
            // read as well. If notification setup failed, never cache the read.
            if generation.watch.as_ref().is_some_and(|w| !w.unchanged()) {
                return Err(UNKNOWN);
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        apps::{inventory_test_support as fixture, InstalledApp},
        fsutil,
        scan_contract::ScanCompleteness,
        test_support::TempDir,
    };
    use std::{
        io,
        sync::{Arc, Mutex},
    };

    pub(super) fn app(path: &Path) -> InstalledApp {
        InstalledApp {
            name: "Example owner".into(),
            source: "HKCU".into(),
            registry_key: r"HKCU\Fixture\Owner".into(),
            version: "1".into(),
            publisher: "Fixture".into(),
            install_location: path.display().to_string(),
            uninstall_string: "unused.exe".into(),
            quiet_uninstall_string: String::new(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        }
    }

    #[test]
    fn a_new_owner_stops_the_remaining_members_with_or_without_a_backup() {
        for backed in [false, true] {
            for short in [false, true] {
                let dir = TempDir::new("live-ownership");
                let root = dir.subdir("Directory with spaces");
                let child = dir.subdir("Directory with spaces/Acquired subtree");
                let mut row = app(&child);
                if short {
                    row.install_location =
                        fsutil::short_path_form(&child).unwrap_or(row.install_location);
                }
                let a = child.join("first.bin");
                let b = child.join("second.bin");
                std::fs::write(&a, b"one").unwrap();
                std::fs::write(&b, b"two").unwrap();
                let rows = Arc::new(Mutex::new(vec![]));
                let src = rows.clone();
                let _source = fixture::use_source(move || {
                    (src.lock().unwrap().clone(), ScanCompleteness::complete())
                });
                let tree = fsutil::PinnedLocalDeleteTree::new(&root).unwrap();
                let mut live = LiveOwnership::new(RemovalOwner::Registered(None), None);
                let text = root.display().to_string();
                let mut check = live.for_tree(&text);
                let result: io::Result<()> = fsutil::with_delete_observer(
                    move |_, closed| {
                        if closed {
                            rows.lock().unwrap().push(row.clone());
                        }
                    },
                    || {
                        let verify = || check().map_err(io::Error::other);
                        if backed {
                            tree.remove_backed_up_checked(verify)
                        } else {
                            tree.remove_scanned_checked(verify)
                        }
                    },
                );
                assert!(result.unwrap_err().to_string().contains("partial removal"));
                assert!(root.exists() && child.exists());
                assert_ne!(a.exists(), b.exists());
                assert!(matches!(
                    std::fs::read(if a.exists() { a } else { b })
                        .unwrap()
                        .as_slice(),
                    b"one" | b"two"
                ));
            }
        }
    }

    #[test]
    fn change_after_mark_rolls_back_disposition() {
        let dir = TempDir::new("rollback-mark");
        let path = dir.join("target.txt");
        std::fs::write(&path, b"data").unwrap();
        let mut calls = 0;
        let result: io::Result<()> = fsutil::PinnedLocalDeleteTree::new(&path)
            .unwrap()
            .remove_scanned_checked(|| {
                calls += 1;
                if calls <= 2 {
                    Ok(())
                } else {
                    Err(io::Error::other("changed"))
                }
            });
        assert!(result.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"data");
    }

    #[test]
    fn copy_rechecks_ownership_before_publishing_each_file() {
        let dir = TempDir::new("copy-members");
        let tree = dir.subdir("Cache");
        let out = dir.join("stage");
        let path = tree.join("cache.bin");
        std::fs::write(path, b"data").unwrap();
        let mut calls = 0;
        crate::ignore::with_test_ignore_path(dir.join("ignore.json"), || {
            let expected = crate::protection::tree::Tree::inspect(
                &tree,
                &mut crate::protection::tree::Budget::new(),
            );
            let result =
                fsutil::PinnedLocalDeleteTree::copy_reviewed(&tree, &out, &expected, || {
                    calls += 1;
                    if calls >= 2 {
                        Err(io::Error::other("changed"))
                    } else {
                        Ok(())
                    }
                });
            assert_eq!(result.unwrap_err().to_string(), "changed");
            assert!(!out.join("cache.bin").exists());
        });
    }

    #[test]
    fn registration_change_invalidates_the_analysis_between_members() {
        let dir = TempDir::new("live-registration");
        let path = dir.subdir("Cache");
        let original = app(&path);
        let row = original.clone();
        let _source =
            fixture::use_source(move || (vec![row.clone()], ScanCompleteness::complete()));
        let rev = crate::scan_allow::remember_app(&original, &mut []);
        let snapshot =
            crate::scan_allow::resolve_app_files(&crate::apps::app_key(&original), rev, &[])
                .unwrap();
        let mut live =
            LiveOwnership::new(RemovalOwner::Registered(Some(&original)), Some(&snapshot));
        let mut check = live.for_tree(&original.install_location);
        check().unwrap();
        let previous = fixture::REGISTRATION_TIME.with(|stamp| stamp.replace(17));
        let result = check();
        fixture::REGISTRATION_TIME.with(|stamp| stamp.set(previous));
        assert!(result.is_err());
    }
}

#[test]
#[ignore = "read-only Windows registry change notification and temporary directory timing"]
fn stable_ownership_batch() {
    let dir = crate::test_support::TempDir::new("ownership-cost");
    let mut rows = Vec::new();
    let targets: Vec<_> = (0..64)
        .map(|i| dir.subdir(&format!("Target{i}")).display().to_string())
        .collect();
    for i in 0..500 {
        let root = dir.subdir(&format!("Vendor{i}/Layer/Cache/Version/Local/Files"));
        rows.push(tests::app(&root));
    }
    for count in [20, 100, 500] {
        for size in [1, 12, 64] {
            let begin = std::time::Instant::now();
            let watch = crate::regops::InstallationWatch::start().expect("Windows notifications");
            let index = Index::Registered(Owners::from_rows(&rows[..count], None, true));
            let mut live = LiveOwnership::new(RemovalOwner::Registered(None), None);
            live.generation = Some(Generation {
                index,
                watch: Some(watch),
            });
            let built = begin.elapsed();
            for target in &targets[..size] {
                let mut check = live.for_tree(target);
                check().unwrap();
                check().unwrap();
            }
            assert_eq!(
                live.refreshes, 0,
                "the original index should still be valid"
            );
            println!(
                "roots={count} targets={size} index={built:?} total={:?}",
                begin.elapsed()
            );
        }
    }
}
