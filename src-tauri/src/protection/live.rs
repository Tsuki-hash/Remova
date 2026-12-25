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

use crate::regops::InstallationWatch;

struct Generation<T> {
    index: T,
    watch: Option<InstallationWatch>,
}

impl<T> Generation<T> {
    fn current(&self) -> bool {
        self.watch
            .as_ref()
            .is_some_and(InstallationWatch::unchanged)
    }
    fn invalidated(&self) -> bool {
        self.watch.as_ref().is_some_and(|w| !w.unchanged())
    }
}

// Bound repeated full reads across the whole operation, including a
// permanently unavailable watcher. Never fall back to a stale generation.
const MAX_READS: usize = 3;
fn charge(reads: &mut usize, simulated: bool) -> Result<(), &'static str> {
    if !simulated && *reads >= MAX_READS {
        return Err(UNKNOWN);
    }
    *reads += 1;
    Ok(())
}

pub(crate) struct LiveOwnership<'a> {
    owner: RemovalOwner<'a>,
    scan: Option<&'a AppFileSnapshot>,
    generation: Option<Generation<Index>>,
    services: Option<Generation<super::ProtectedRoots>>,
    refreshes: usize,
    service_reads: usize,
}

impl<'a> LiveOwnership<'a> {
    pub(crate) fn new(owner: RemovalOwner<'a>, scan: Option<&'a AppFileSnapshot>) -> Self {
        Self {
            owner,
            scan,
            generation: None,
            services: None,
            refreshes: 0,
            service_reads: 0,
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
            #[cfg(test)]
            let simulated = crate::apps::inventory_test_support::current().is_some();
            #[cfg(not(test))]
            let simulated = false;
            if !self.generation.as_ref().is_some_and(Generation::current) {
                charge(&mut self.refreshes, simulated)?;
                let watch = if simulated {
                    None
                } else {
                    Some(InstallationWatch::start().ok_or(UNKNOWN)?)
                };
                if let Some(scan) = self.scan {
                    scan.verify_registration()
                        .map_err(|_| crate::scan_allow::APP_OBJECT_CHANGED)?;
                }
                self.generation = Some(Generation {
                    index: self.owner.read(),
                    watch,
                });
                checked = false;
            }
            if !self.services.as_ref().is_some_and(Generation::current) {
                charge(&mut self.service_reads, simulated)?;
                let watch = if simulated {
                    None
                } else {
                    Some(InstallationWatch::services().ok_or(UNKNOWN)?)
                };
                let index = if simulated {
                    #[cfg(test)]
                    {
                        SERVICE_SAMPLE.with_borrow(|s| {
                            super::ProtectedRoots::collect(s.iter().map(String::as_str))
                        })
                    }
                    #[cfg(not(test))]
                    {
                        unreachable!()
                    }
                } else {
                    crate::scanner::reg_scans::live_service_roots()?
                };
                self.services = Some(Generation { index, watch });
                checked = false;
            }
            let generation = self.generation.as_ref().ok_or(UNKNOWN)?;
            let services = self.services.as_ref().ok_or(UNKNOWN)?;
            if !checked {
                match &generation.index {
                    Index::Orphan(index) => index.verify(Path::new(path))?,
                    Index::Registered(index) => index.verify(path)?,
                }
                services.index.verify(path)?;
                checked = true;
            }
            if generation.invalidated() || services.invalidated() {
                return Err(UNKNOWN);
            }
            Ok(())
        }
    }
}

#[cfg(test)]
thread_local! {
    static SERVICE_SAMPLE:std::cell::RefCell<Option<String>>=const{std::cell::RefCell::new(None)};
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

    #[test]
    fn exhausted_observation_never_reuses_approval() {
        let mut reads = 0;
        let results: Vec<_> = (0..35).map(|_| charge(&mut reads, false)).collect();
        assert!(results[..MAX_READS].iter().all(Result::is_ok));
        assert!(results[MAX_READS..].iter().all(|r| *r == Err(UNKNOWN)));
        assert_eq!(reads, MAX_READS);
    }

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
    fn service_registration_at_each_write_boundary_protects_remaining_members() {
        let _source = fixture::use_source(|| (vec![], ScanCompleteness::complete()));
        for backed in [false, true] {
            for timing in 0..3 {
                SERVICE_SAMPLE.with_borrow_mut(|s| *s = None);
                let dir = TempDir::new("shared-service");
                let root = dir.subdir("Product Name");
                let component = dir.subdir("Product Name/Component");
                let service = component.join("Service Image.exe");
                let first = component.join("Other Image.exe");
                std::fs::write(&first, b"keep").unwrap();
                std::fs::write(&service, b"keep").unwrap();
                let image = if timing == 2 {
                    service.display().to_string()
                } else {
                    fsutil::short_path_form(&service)
                        .unwrap_or_else(|| service.display().to_string())
                };
                if timing == 0 {
                    SERVICE_SAMPLE.with_borrow_mut(|s| *s = Some(image.clone()));
                }
                let text = root.display().to_string();
                let mut live = LiveOwnership::new(RemovalOwner::Registered(None), None);
                let mut guard = live.for_tree(&text);
                let tree = fsutil::PinnedLocalDeleteTree::new(&root).unwrap();
                let alternate = first.display().to_string();
                let outcome: io::Result<()> = fsutil::with_delete_observer(
                    move |path, closed| {
                        if (timing == 1 && !closed) || (timing == 2 && closed) {
                            // Directory enumeration order is unspecified. After a
                            // close, register the other, still present image.
                            let new = if closed && path == Path::new(&image) {
                                &alternate
                            } else {
                                &image
                            };
                            SERVICE_SAMPLE.with_borrow_mut(|s| {
                                s.get_or_insert_with(|| new.clone());
                            });
                        }
                    },
                    || {
                        let check = || guard().map_err(io::Error::other);
                        if backed {
                            tree.remove_backed_up_checked(check)
                        } else {
                            tree.remove_scanned_checked(check)
                        }
                    },
                );
                let registered = SERVICE_SAMPLE.with_borrow_mut(Option::take).unwrap();
                assert!(outcome.is_err());
                assert_eq!(std::fs::read(registered).unwrap(), b"keep");
                assert_eq!(
                    [service, first].iter().filter(|p| p.exists()).count(),
                    if timing == 2 { 1 } else { 2 }
                );
            }
        }
    }

    #[test]
    fn ownership_reference_forms_preserve_the_same_objects() {
        let _lock = crate::test_support::EnvLock::new();
        let dir = TempDir::new("protected-location");
        let _env = crate::test_support::EnvVar::set("REMOVA_TEST_OWNER_ROOT", dir.path());
        for backed in [false, true] {
            for mode in 0..4 {
                let base = format!("App{mode}{backed}");
                let root = dir.subdir(&base);
                let child = dir.subdir(&format!("{base}/Other"));
                let first = root.join("one.tmp");
                let second = child.join("two.tmp");
                std::fs::write(&first, b"one").unwrap();
                std::fs::write(&second, b"two").unwrap();
                let mut row = app(&child);
                row.install_location = if mode == 3 {
                    dir.subdir("Neighbor")
                        .join("..")
                        .join(&base)
                        .join("Other")
                        .display()
                        .to_string()
                } else {
                    format!(r"%REMOVA_TEST_OWNER_ROOT%\{base}\Other")
                };
                let rows = Arc::new(Mutex::new(if mode < 2 {
                    Vec::new()
                } else {
                    vec![row.clone()]
                }));
                let src = rows.clone();
                let _source = fixture::use_source(move || {
                    (src.lock().unwrap().clone(), ScanCompleteness::complete())
                });
                let mut live = LiveOwnership::new(RemovalOwner::Registered(None), None);
                let text = root.display().to_string();
                let tree = fsutil::PinnedLocalDeleteTree::new(&root).unwrap();
                let mut guard = live.for_tree(&text);
                let result: io::Result<()> = fsutil::with_delete_observer(
                    move |_, closed| {
                        if (mode == 0 && closed) || (mode == 1 && !closed) {
                            rows.lock().unwrap().push(row.clone());
                        }
                    },
                    || {
                        let check = || guard().map_err(io::Error::other);
                        if backed {
                            tree.remove_backed_up_checked(check)
                        } else {
                            tree.remove_scanned_checked(check)
                        }
                    },
                );
                assert!(result.is_err() && child.exists() && root.exists());
                assert!(first.exists() || second.exists());
                if mode != 0 {
                    assert!(first.exists() && second.exists());
                }
            }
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
    fn directory_io_failure_after_a_close_is_partial_with_or_without_backup() {
        for backup in [false, true] {
            let root = TempDir::new("partial-io");
            let target = root.subdir("cache");
            let old = target.join("index.tmp");
            let late = target.join("late.tmp");
            std::fs::write(&old, b"old").unwrap();
            let added = late.clone();
            let tree = fsutil::PinnedLocalDeleteTree::new(&target).unwrap();
            let outcome: io::Result<()> = fsutil::with_delete_observer(
                move |_, closed| {
                    if closed && !added.exists() {
                        std::fs::write(&added, b"new").unwrap();
                    }
                },
                || {
                    if backup {
                        tree.remove_backed_up_checked(|| Ok(()))
                    } else {
                        tree.remove_scanned_checked(|| Ok(()))
                    }
                },
            );
            assert!(!old.exists());
            assert_eq!(std::fs::read(&late).unwrap(), b"new");
            assert!(outcome.unwrap_err().to_string().contains("partial removal"));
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
                "roots={count} targets={size} index={built:?} service_reads={} total={:?}",
                live.service_reads,
                begin.elapsed()
            );
        }
    }
}
