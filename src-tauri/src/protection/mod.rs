//! One policy for scan, preview, backup and deletion. Only retained metadata
//! fingerprints cross the boundary between a scan and a cleanup request.
pub(crate) mod tree;
pub(crate) mod vendor;
use crate::apps::{self, InstalledApp};
use crate::scan_contract::ScanStatus;
use crate::scanner::{CleanupItem, ItemKind};
use std::collections::HashMap;
use std::path::Path;
use tree::{Budget, Tree, CHANGED, SHARED, UNKNOWN};

pub(crate) type Trees = HashMap<String, Tree>;

#[derive(Clone)]
pub(crate) struct Observation {
    digest: String,
    blocked: Option<&'static str>,
}
impl Observation {
    pub(crate) fn read(path: &str, budget: &mut Budget<'_>) -> Self {
        let current = Tree::inspect(Path::new(path), budget);
        Self {
            digest: current.stamp(),
            blocked: current.blocked(),
        }
    }
    pub(crate) fn check(&self, now: &Tree) -> Result<(), &'static str> {
        if let Some(reason) = self.blocked.or_else(|| now.blocked()) {
            return Err(reason);
        }
        if self.digest.is_empty() || self.digest != now.stamp() {
            return Err(CHANGED);
        }
        Ok(())
    }
    pub(crate) fn refusal(&self) -> Option<&'static str> {
        self.blocked
    }
}

pub(crate) fn same_registration(a: &InstalledApp, b: &InstalledApp) -> bool {
    a.source == b.source
        && a.registry_key.eq_ignore_ascii_case(&b.registry_key)
        && a.name == b.name
        && a.publisher == b.publisher
        && a.version == b.version
        && crate::inventory::normalized(&a.install_location)
            == crate::inventory::normalized(&b.install_location)
        && a.uninstall_string == b.uninstall_string
        && a.quiet_uninstall_string == b.quiet_uninstall_string
}

pub(crate) struct Owners {
    roots: Vec<String>,
    complete: bool,
}
impl Owners {
    pub(crate) fn read(except: Option<&InstalledApp>) -> Self {
        let (raw, c) = apps::scan_install_registrations();
        Self::from_rows(
            &raw,
            except,
            c.status == ScanStatus::Complete && c.failed_roots.is_empty(),
        )
    }
    pub(crate) fn from_rows(
        rows: &[InstalledApp],
        except: Option<&InstalledApp>,
        complete: bool,
    ) -> Self {
        let roots = rows
            .iter()
            .filter(|row| {
                !row.install_location.trim().is_empty()
                    && !except.is_some_and(|app| {
                        same_registration(row, app) || crate::inventory::duplicate_views(row, app)
                    })
            })
            .map(|row| row.install_location.clone())
            .collect();
        Self { roots, complete }
    }
    pub(crate) fn verify(&self, path: &str) -> Result<(), &'static str> {
        if !self.complete {
            return Err(UNKNOWN);
        }
        if self
            .roots
            .iter()
            .any(|root| crate::inventory::overlaps(path, root))
        {
            return Err(SHARED);
        }
        Ok(())
    }
}

pub(crate) fn is_fs(it: &CleanupItem) -> bool {
    matches!(it.kind, ItemKind::File | ItemKind::Dir)
}

#[derive(Default)]
pub(crate) struct Checks {
    pub(crate) trees: Trees,
    owners: Option<Owners>,
}

impl Checks {
    pub(crate) fn check(
        &mut self,
        app: &InstalledApp,
        item: &CleanupItem,
        source: crate::policy::CleanupSource,
        scan: Option<&crate::scan_allow::AppFileSnapshot>,
    ) -> Result<(), &'static str> {
        if !is_fs(item) {
            return Ok(());
        }
        let path = Path::new(&item.path);
        if scan.is_some_and(|s| !s.matches(item)) {
            return Err(crate::scan_allow::APP_OBJECT_CHANGED);
        }
        if matches!(crate::fsutil::scan_path_metadata(path), Err(e) if e.kind()==std::io::ErrorKind::NotFound)
        {
            return Err("path missing");
        }
        let current = Tree::inspect(path, &mut Budget::new());
        if let Some(reason) = current.blocked() {
            return Err(reason);
        }
        if let Some(s) = scan {
            s.check_tree(item, &current)?;
        }
        // The orphan scanner independently checks all owners, including
        // non-registry evidence. The other sources need a fresh exclusion set.
        if source != crate::policy::CleanupSource::Orphan {
            self.owners
                .get_or_insert_with(|| Owners::read((!source.is_scoped_scan()).then_some(app)))
                .verify(&item.path)?;
        }
        self.trees.insert(item.path.clone(), current);
        Ok(())
    }
}

pub(crate) fn verify_all(trees: &Trees) -> Result<(), &'static str> {
    for (path, expected) in trees {
        if crate::executor::cleanup_cancelled() {
            return Err("cleanup cancelled");
        }
        let actual = Tree::inspect(Path::new(path), &mut Budget::new());
        if actual != *expected || actual.blocked().is_some() {
            return Err(CHANGED);
        }
    }
    Ok(())
}
