//! One policy for scan, preview, backup and deletion. Only retained metadata
//! fingerprints cross the boundary between a scan and a cleanup request.
mod live;
pub(crate) use live::{LiveOwnership, RemovalOwner};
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
    pub(crate) fn retained_stamp(&self) -> Option<&str> {
        (!self.digest.is_empty() && self.blocked != Some(UNKNOWN)).then_some(&self.digest)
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
        && a.install_date == b.install_date
        && crate::inventory::normalized(&a.install_location)
            == crate::inventory::normalized(&b.install_location)
        && a.uninstall_string == b.uninstall_string
        && a.quiet_uninstall_string == b.quiet_uninstall_string
}

/// A drive letter, short component or case change must not let a parent
/// bypass a protected child. The index is scoped to a single policy read.
#[derive(Default)]
pub(crate) struct ProtectedRoots {
    paths: Vec<String>,
    incomplete: bool,
    // A stable registration says nothing about the directory entries it names.
    references: crate::fsutil::References,
    links: Vec<(std::path::PathBuf, crate::fsutil::OwnershipReference)>,
    roots: std::collections::HashSet<(u32, u64)>,
    ancestors: std::collections::HashSet<(u32, u64)>,
}

#[cfg(test)]
thread_local! {
    pub(super) static LIBRARY_TARGET_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl ProtectedRoots {
    pub(crate) fn collect<'a>(paths: impl Iterator<Item = &'a str>) -> Self {
        Self::collect_until(paths, || false)
    }

    /// Shell locations are already resolved. Percent signs in their names
    /// are literal, unlike environment substitutions in registration data.
    pub(crate) fn resolved(paths: &[std::path::PathBuf]) -> Self {
        let mut index = Self::default();
        let mut seen = std::collections::HashSet::new();
        let mut walk = crate::fsutil::IdentityWalk::default();
        for path in paths {
            match path.to_str() {
                Some(name) if !name.is_empty() => index.insert_literal(name, &mut seen, &mut walk),
                _ => index.incomplete = true,
            }
        }
        // Keep both the configured spelling and each verified local alias
        // for read-only classification and protection of parent directories.
        for (_, reference) in &index.links {
            index.paths.extend(reference.location_keys.iter().cloned());
        }
        index.paths.sort_unstable();
        index.paths.dedup();
        index
    }

    pub(crate) fn library_keys(&self) -> &[String] {
        &self.paths
    }

    pub(crate) fn collect_until<'a>(
        paths: impl Iterator<Item = &'a str>,
        stopped: impl Fn() -> bool,
    ) -> Self {
        let mut index = Self::default();
        let mut seen = std::collections::HashSet::new();
        let mut walk = crate::fsutil::IdentityWalk::default();
        for path in paths {
            if stopped() {
                index.incomplete = true;
                break;
            }
            let raw = path.trim().trim_matches('"');
            if raw.is_empty() {
                continue;
            }
            // A registration is evidence against deletion, never a new write
            // target. Keep the literal spelling as well as its local expansion.
            let expanded = crate::regops::expand_env_string(raw);
            if expanded != raw {
                index.insert_literal(raw, &mut seen, &mut walk);
            }
            if expanded.contains('%') && expanded.matches('%').count() >= 2 {
                index.incomplete = true;
            }
            index.insert_literal(&expanded, &mut seen, &mut walk);
        }
        index
    }

    fn insert_literal(
        &mut self,
        value: &str,
        seen: &mut std::collections::HashSet<String>,
        walk: &mut crate::fsutil::IdentityWalk,
    ) {
        let raw = value
            .trim_start_matches(r"\\?\")
            .trim_start_matches(r"\??\")
            .replace('/', "\\");
        let mut path = std::path::PathBuf::new();
        for piece in Path::new(&raw).components() {
            if piece == std::path::Component::ParentDir {
                // A reference containing a parent component is not itself
                // suitable for opening. Only collapse an ordinary local prefix.
                if crate::fsutil::path_id_chain(&path).is_err() || !path.pop() {
                    self.incomplete = true;
                    return;
                }
            } else {
                path.push(piece);
            }
        }
        let Some(key) = crate::fsutil::path_key(&path) else {
            return;
        };
        if !seen.insert(key.clone()) {
            return;
        }
        self.paths.push(key.clone());
        let ids = match self.references.read(walk, &path) {
            Ok(ids) => ids,
            // The literal form of an expanded value is also compared as
            // text. Only a local absolute reference can be opened.
            Err(_) if !path.is_absolute() && key.contains('%') => return,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // Preserve parent identity evidence for missing short names.
                if key.contains('~') {
                    for parent in path.ancestors().skip(1) {
                        if let Ok(ids) = crate::fsutil::path_id_chain(parent) {
                            self.ancestors.extend(ids);
                            return;
                        }
                    }
                    self.incomplete = true;
                }
                return;
            }
            Err(_) => match crate::fsutil::linked_reference(&path) {
                Ok(Some(reference)) => {
                    for blocked in &reference.denied {
                        if let Some(prefix) = crate::fsutil::path_key(blocked) {
                            self.paths.push(prefix);
                        } else {
                            self.incomplete = true;
                        }
                    }
                    self.ancestors.extend(reference.ids.iter().copied());
                    if reference.leaf_known {
                        self.roots.extend(reference.ids.last().copied());
                    }
                    self.links.push((path, reference));
                    return;
                }
                Ok(None) => return,
                Err(_) => {
                    self.incomplete = true;
                    return;
                }
            },
        };
        if let Some(id) = ids.last() {
            self.roots.insert(*id);
        }
        self.ancestors.extend(ids);
    }

    /// Linked names are always re-resolved. Ordinary and missing names also
    /// need current evidence even when the per-tree check was cached.
    pub(crate) fn verify_links(&self) -> Result<(), &'static str> {
        if self.incomplete || !self.references.current() {
            return Err(UNKNOWN);
        }
        for (reference, expected) in &self.links {
            let current = crate::fsutil::linked_reference(reference).map_err(|_| UNKNOWN)?;
            if current.as_ref() != Some(expected) {
                return Err(UNKNOWN);
            }
        }
        Ok(())
    }

    pub(crate) fn verify(&self, path: &str) -> Result<(), &'static str> {
        if self.incomplete {
            return Err(UNKNOWN);
        }
        if self.overlaps(path) {
            return Err(SHARED);
        }
        Ok(())
    }

    /// Unlike a protected installation, a personal library permits a separate
    /// review of an application *below* it. Its own root and ancestors cannot
    /// be treated as individual applications.
    fn includes_root(&self, path: &str, identity: Option<(u32, u64)>) -> bool {
        #[cfg(test)]
        LIBRARY_TARGET_READS.with(|n| n.set(n.get() + 1));
        if self.paths.is_empty() {
            return false;
        }
        let Some(key) = crate::fsutil::path_key(Path::new(path)) else {
            return true;
        };
        if self.paths.iter().any(|p| {
            p.strip_prefix(&key)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('\\'))
        }) {
            return true;
        }
        identity
            .or_else(|| {
                crate::fsutil::path_id_chain(Path::new(path))
                    .ok()
                    .and_then(|ids| ids.last().copied())
            })
            .is_some_and(|id| self.ancestors.contains(&id))
    }

    pub(crate) fn verify_library_target(
        &self,
        path: &str,
        identity: Option<(u32, u64)>,
    ) -> Result<(), &'static str> {
        if self.incomplete {
            return Err(UNKNOWN);
        }
        self.verify_links()?;
        if self.includes_root(path, identity) {
            return Err(tree::PROTECTED);
        }
        Ok(())
    }

    pub(crate) fn overlaps(&self, path: &str) -> bool {
        if self.incomplete || self.verify_links().is_err() {
            return true;
        }
        if self.paths.is_empty() {
            return false;
        }
        let Some(key) = crate::fsutil::path_key(Path::new(path)) else {
            return true;
        };
        let child_of = |a: &str, b: &str| a.strip_prefix(b).is_some_and(|s| s.starts_with('\\'));
        if self
            .paths
            .iter()
            .any(|p| p == &key || child_of(p, &key) || child_of(&key, p))
        {
            return true;
        }
        if let Ok(ids) = crate::fsutil::path_id_chain(Path::new(path)) {
            return ids.last().is_some_and(|id| self.ancestors.contains(id))
                || ids.iter().any(|id| self.roots.contains(id));
        }
        false
    }
}

pub(crate) struct Owners {
    roots: ProtectedRoots,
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
                !except.is_some_and(|app| {
                    same_registration(row, app) || crate::inventory::duplicate_views(row, app)
                })
            })
            .filter_map(|row| {
                if !row.install_location.trim().is_empty() {
                    Some(row.install_location.clone())
                } else {
                    crate::inventory::paired_install_root(row, None)?
                        .to_str()
                        .map(str::to_owned)
                }
            })
            .collect::<Vec<_>>();
        Self {
            roots: ProtectedRoots::collect(roots.iter().map(String::as_str)),
            complete,
        }
    }
    pub(crate) fn verify(&self, path: &str) -> Result<(), &'static str> {
        if !self.complete {
            return Err(UNKNOWN);
        }
        self.roots.verify(path)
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
        if item.kind == ItemKind::Registry {
            if let Some(scan) = scan {
                return match scan.verify_registry_target(&item.path) {
                    Ok(true) => Ok(()),
                    Ok(false) => Err("registry entry missing"),
                    Err(_) => Err(crate::scan_allow::APP_OBJECT_CHANGED),
                };
            }
        }
        if !is_fs(item) {
            return Ok(());
        }
        let path = Path::new(&item.path);
        if matches!(crate::fsutil::scan_path_metadata(path), Err(e) if e.kind()==std::io::ErrorKind::NotFound)
        {
            return Err("path missing");
        }
        if scan.is_some_and(|s| !s.matches(item)) {
            return Err(crate::scan_allow::APP_OBJECT_CHANGED);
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
