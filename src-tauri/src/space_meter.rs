//! One bounded, read-only observation. File names never leave the walker.
//! Group objects by the set of visible roots that actually reached them.
use crate::{
    dirsize,
    fsutil::{self, DirPin},
    scan_task,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[cfg(test)]
mod tests;
mod volumes;
use volumes::drive;
pub(crate) use volumes::{VolumeChange, Volumes};
#[cfg(test)]
thread_local! { static ENUMERATED:std::cell::Cell<usize>=const{std::cell::Cell::new(0)}; }

type Id = (u64, [u8; 16]);
const CAP: usize = 256;
const PATH_BUDGET: usize = 4 * 1024 * 1024;

#[derive(Serialize)]
struct Root {
    path: PathBuf,
    source: &'static str,
    selectable: bool,
    #[serde(skip)]
    id: Option<Id>,
}
impl Root {
    fn new(path: PathBuf, source: &'static str, selectable: bool) -> Self {
        Self {
            path,
            source,
            selectable,
            id: None,
        }
    }
}
#[derive(Default)]
struct Book {
    files: HashMap<Id, (Option<u64>, BTreeSet<usize>)>,
    changed: bool,
}
impl Book {
    fn record(&mut self, id: Id, len: u64, roots: &[usize]) {
        let (known, paths) = self
            .files
            .entry(id)
            .or_insert_with(|| (Some(len), Default::default()));
        if *known != Some(len) {
            *known = None;
            self.changed = true;
        }
        paths.extend(roots);
    }
    fn total(&self) -> u128 {
        self.files
            .values()
            .filter_map(|(len, _)| len.map(u128::from))
            .sum()
    }
    fn groups(self) -> Vec<Group> {
        let mut groups = BTreeMap::<Vec<usize>, u128>::new();
        for (len, roots) in self.files.into_values() {
            if let Some(n) = len {
                *groups.entry(roots.into_iter().collect()).or_default() += n as u128;
            }
        }
        groups
            .into_iter()
            .map(|(roots, bytes)| Group {
                roots,
                bytes: bytes.to_string(),
            })
            .collect()
    }
}

#[derive(Serialize)]
struct Group {
    roots: Vec<usize>,
    bytes: String,
}
#[derive(Serialize)]
pub(crate) struct Batch {
    id: String,
    volume: String,
    mount: Option<String>,
    observed: u64,
    roots: Vec<Root>,
    groups: Vec<Group>,
    bytes: String,
    gaps: BTreeSet<(Option<usize>, &'static str)>,
    visited: usize,
}

struct Walk<'a> {
    volume: u64,
    book: Book,
    roots: HashMap<Id, Vec<usize>>,
    seen: HashSet<Id>,
    gaps: BTreeSet<(Option<usize>, &'static str)>,
    remaining: usize,
    budget: usize,
    stop: &'a dyn Fn() -> bool,
    ignored: crate::ignore::IgnoredPaths,
}

impl Walk<'_> {
    fn gap(&mut self, owners: &[usize], reason: &'static str) {
        self.gaps.extend(owners.iter().map(|&i| (Some(i), reason)));
    }
    fn visit(
        &mut self,
        dir: &DirPin,
        path: Option<&Path>,
        parents: &[usize],
        depth: usize,
        left: &mut usize,
    ) -> Result<(), String> {
        if (self.stop)() {
            return Err("scan:cancelled".into());
        }
        let Ok(id) = fsutil::object_identity(dir) else {
            self.gap(parents, "unreadable");
            return Ok(());
        };
        if id.0 != self.volume {
            self.gap(parents, "volume");
            return Ok(());
        }
        let mut owners = parents.to_vec();
        if let Some(indices) = self.roots.get(&id) {
            owners.extend(indices);
        }
        owners.sort_unstable();
        owners.dedup();
        if !self.seen.insert(id) {
            return Ok(());
        }
        if depth > 8 || *left == 0 || self.remaining == 0 || self.budget == 0 {
            self.gap(&owners, "budget");
            return Ok(());
        }
        let limit = (*left).min(self.remaining);
        let entries = fsutil::read_meter_entries(dir, limit, self.stop, |name| {
            let cost = name.len() + owners.len() * std::mem::size_of::<usize>();
            if cost > self.budget {
                self.budget = 0;
                return false;
            }
            self.budget -= cost;
            *left -= 1;
            self.remaining -= 1;
            true
        });
        let Ok((entries, capped)) = entries else {
            self.gap(&owners, "unreadable");
            return Ok(());
        };
        #[cfg(test)]
        ENUMERATED.set(ENUMERATED.get() + entries.len());
        if capped {
            self.gap(&owners, "budget");
        }
        for (name, attrs) in entries {
            if (self.stop)() {
                return Err("scan:cancelled".into());
            }
            if attrs & 0x400 != 0 {
                self.gap(&owners, "link");
                continue;
            }
            // A visible ancestor must not bring an ignored subtree back into
            // the union. Use the path for rule matching only, never to open it.
            let child_path = path.map(|p| p.join(&name));
            if let Some(path) = &child_path {
                let Some(text) = path.to_str() else {
                    self.gap(&owners, "unreadable");
                    continue;
                };
                if self.ignored.contains(text) {
                    self.gap(&owners, "ignored");
                    continue;
                }
            }
            let Ok(child) = fsutil::inspect_child(dir, &name, attrs & 0x10 != 0) else {
                self.gap(&owners, "unreadable");
                continue;
            };
            let Ok(meta) = fsutil::pin_metadata(&child) else {
                self.gap(&owners, "unreadable");
                continue;
            };
            if meta.is_dir() {
                self.visit(&child, child_path.as_deref(), &owners, depth + 1, left)?;
            } else if meta.is_file() {
                match fsutil::object_identity(&child) {
                    Ok(file) if file.0 == self.volume => {
                        self.book.record(file, meta.len(), &owners)
                    }
                    _ => self.gap(&owners, "unreadable"),
                }
            } else {
                self.gap(&owners, "unreadable");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
fn measure(
    roots: Vec<Root>,
    system: &Path,
    limit: usize,
    stop: impl Fn() -> bool,
) -> Result<Batch, String> {
    measure_scoped(roots, system, limit, stop, &Default::default())
}
fn measure_scoped(
    mut roots: Vec<Root>,
    system: &Path,
    limit: usize,
    stop: impl Fn() -> bool,
    rules: &crate::ignore::IgnoreList,
) -> Result<Batch, String> {
    let ignored = crate::ignore::IgnoredPaths::snapshot(rules);
    roots.retain(|row| row.path.to_str().is_some_and(|s| !ignored.contains(s)));
    let _slot = dirsize::acquire_walk_slot_background().ok_or("scan:cancelled")?;
    let system_pins = fsutil::pin_local_scan_path(system).map_err(|_| "space:volume")?;
    let volume = fsutil::object_identity(system_pins.last().ok_or("space:volume")?)
        .map_err(|_| "space:volume")?
        .0;
    let mount = drive(system).and_then(crate::diskradar::volume_id);
    let started = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "space:time")?
        .as_secs();
    let mut walk = Walk {
        volume,
        book: Book::default(),
        roots: HashMap::new(),
        seen: HashSet::new(),
        gaps: BTreeSet::new(),
        remaining: limit,
        budget: PATH_BUDGET,
        stop: &stop,
        ignored,
    };
    if roots.len() > CAP {
        roots.truncate(CAP);
        walk.gaps.insert((None, "budget"));
    }
    let mut pins = Vec::new();
    for (i, root) in roots.iter_mut().enumerate() {
        if stop() {
            return Err("scan:cancelled".into());
        }
        let chain = match fsutil::pin_local_scan_path(&root.path) {
            Ok(chain) => chain,
            Err(_) => {
                walk.gap(&[i], "unreadable");
                root.selectable = false;
                continue;
            }
        };
        let Some((leaf, ancestors)) = chain.split_last() else {
            return Err("space:volume".into());
        };
        let Ok(id) = fsutil::object_identity(leaf) else {
            walk.gap(&[i], "unreadable");
            root.selectable = false;
            continue;
        };
        if id.0 != volume {
            walk.gap(&[i], "volume");
            root.selectable = false;
            continue;
        }
        root.id = Some(id);
        walk.roots.entry(id).or_default().push(i);
        let parents = ancestors
            .iter()
            .map(fsutil::object_identity)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| "space:volume")?;
        pins.push((i, parents, chain));
    }
    // Give known cache roots first use of the shared budget. Even if the
    // parent is truncated, ancestry comes from pinned directory identities.
    for (i, parents, chain) in &pins {
        let root = &roots[*i];
        let mut owners = vec![*i];
        owners.extend(
            parents
                .iter()
                .filter_map(|p| walk.roots.get(p))
                .flatten()
                .copied(),
        );
        let leaf = chain.last().ok_or("space:volume")?;
        let Ok(m) = fsutil::pin_metadata(leaf) else {
            walk.gap(&owners, "unreadable");
            continue;
        };
        if m.is_file() {
            if let Some(id) = root.id {
                walk.book.record(id, m.len(), &owners);
            }
        } else {
            let mut left = dirsize::MAX_WALK_ENTRIES as usize;
            let path = (!walk.ignored.is_empty()).then_some(root.path.as_path());
            walk.visit(leaf, path, &owners, 0, &mut left)?;
        }
    }
    if stop() {
        return Err("scan:cancelled".into());
    }
    if walk.book.changed {
        walk.gaps.insert((None, "changed"));
        for (length, owners) in walk.book.files.values() {
            if length.is_none() {
                walk.gaps
                    .extend(owners.iter().map(|&i| (Some(i), "changed")));
            }
        }
    }
    for (i, root) in roots.iter_mut().enumerate() {
        if walk.gaps.contains(&(Some(i), "ignored")) {
            root.selectable = false;
        }
    }
    let bytes = walk.book.total().to_string();
    Ok(Batch {
        id: crate::inventory::token()?,
        volume: format!("{volume:016X}"),
        mount: mount
            .filter(|id| drive(system).and_then(crate::diskradar::volume_id).as_ref() == Some(id)),
        observed: started,
        roots,
        bytes,
        groups: walk.book.groups(),
        gaps: walk.gaps,
        visited: limit - walk.remaining,
    })
}

#[tauri::command]
pub(crate) async fn measure_space(scan_id: u32) -> Result<Batch, String> {
    tauri::async_runtime::spawn_blocking(move || {
        scan_task::run_scoped(scan_id, "space-meter", || {
            crate::executor::dispatch::measurement_ready()?;
            use windows::Win32::UI::Shell::*;
            let folder = |id| crate::sysops::lookup_known_folder(id).ok_or("space:volume");
            let base = crate::triage::TriageRoots {
                windows: folder(&FOLDERID_Windows)?,
                program_files: folder(&FOLDERID_ProgramFiles)?,
                program_files_x86: crate::sysops::lookup_known_folder(&FOLDERID_ProgramFilesX86),
                program_data: folder(&FOLDERID_ProgramData)?,
                local_app_data: folder(&FOLDERID_LocalAppData)?,
                roaming_app_data: folder(&FOLDERID_RoamingAppData)?,
                user_profile: folder(&FOLDERID_Profile)?,
            };
            let (rules, stamp) = crate::inventory::visibility()?;
            if scan_task::cancelled() {
                return Err("scan:cancelled".into());
            }
            let catalog = crate::triage::catalog(&base);
            if scan_task::cancelled() {
                return Err("scan:cancelled".into());
            }
            let mut partial = catalog.truncated || catalog.anchor_budget_exhausted;
            let mut rows = Vec::new();
            if let Ok(layouts) = crate::regenclean::scan_regenerable(None, true) {
                partial |= layouts.omitted > 0 || layouts.unverified > 0;
                rows.extend(
                    layouts
                        .items
                        .into_iter()
                        .map(|v| Root::new(v.path.into(), "cache", v.deletable)),
                );
            } else {
                partial = true;
            }
            if scan_task::cancelled() {
                return Err("scan:cancelled".into());
            }
            let (cache, gap) = crate::toolcache::measurement_roots();
            if scan_task::cancelled() {
                return Err("scan:cancelled".into());
            }
            partial |= gap;
            rows.extend(
                cache
                    .into_iter()
                    .map(|path| Root::new(path, "tools", false)),
            );
            rows.extend(
                catalog
                    .entries
                    .into_iter()
                    .map(|v| Root::new(v.path.into(), "overview", false)),
            );
            if scan_task::cancelled() {
                return Err("scan:cancelled".into());
            }
            rows.extend(
                crate::diskradar::system_drive_roots()
                    .into_iter()
                    .map(|path| Root::new(path, "radar", false)),
            );
            let mut batch = measure_scoped(
                rows,
                &base.windows,
                dirsize::SIZE_WALK_ENTRY_BUDGET as usize,
                scan_task::cancelled,
                &rules,
            )?;
            if crate::inventory::visibility()?.1 != stamp {
                return Err("inventory:rules".into());
            }
            if partial {
                batch.gaps.insert((None, "sources"));
            }
            crate::executor::dispatch::measurement_ready()?;
            Ok(batch)
        })
    })
    .await
    .map_err(|_| "space:failed")??
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct Processed {
    pub(crate) logical_bytes: String,
    pub(crate) partial: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) volume_changes: Vec<VolumeChange>,
    pub(crate) net_bytes: Option<String>,
    pub(crate) evidence: Option<Attribution>,
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct Attribution {
    volume: String,
    start: u64,
    end: u64,
}

#[derive(Clone)]
struct Evidence {
    volume: String,
    start: u64,
    end: u64,
    exclusive: bool,
    allocated: u64,
    available_before: u64,
    available_after: u64,
    backup: bool,
    deferred: bool,
    concurrent: bool,
    recreated: bool,
}

impl Processed {
    pub(crate) fn new(bytes: u128, partial: bool) -> Self {
        Self {
            logical_bytes: bytes.to_string(),
            partial,
            volume_changes: Vec::new(),
            net_bytes: None,
            evidence: None,
        }
    }
    pub(crate) fn observed(mut self, before: Volumes) -> Self {
        self.volume_changes = before.finish();
        self
    }
    fn attribute(&mut self, proof: &Evidence) {
        self.net_bytes = None;
        self.evidence = None;
        if self.partial
            || proof.volume.is_empty()
            || proof.start >= proof.end
            || !proof.exclusive
            || proof.backup
            || proof.deferred
            || proof.concurrent
            || proof.recreated
            || proof.available_after.checked_sub(proof.available_before) != Some(proof.allocated)
        {
            return;
        }
        self.net_bytes = Some(proof.allocated.to_string());
        self.evidence = Some(Attribution {
            volume: proof.volume.clone(),
            start: proof.start,
            end: proof.end,
        });
    }
}

// Existing history estimates stay intact. Only count files beneath a
// successfully removed, verified tree. A partial row is not an empty tree.
pub(crate) fn processed(
    trees: &crate::protection::Trees,
    details: &[crate::executor::ItemDetail],
) -> Processed {
    let mut files = HashMap::new();
    let mut partial = false;
    for row in details
        .iter()
        .filter(|row| matches!(row.kind.as_str(), "file" | "dir"))
    {
        if row.disposition == Some(crate::executor::Disposition::Partial) {
            partial = true;
        }
        if row.status != "deleted" {
            continue;
        }
        let Some(tree) = trees.get(&row.path) else {
            partial = true;
            continue;
        };
        for (id, len) in tree.members.values().filter_map(|mark| mark.logical_file()) {
            let value = files.entry(id).or_insert(Some(len));
            if *value != Some(len) {
                *value = None;
                partial = true;
            }
        }
    }
    let bytes = files.values().flatten().map(|&n| u128::from(n)).sum();
    // The shared volume counter is never exclusive attribution.
    from_observation(bytes, partial, None)
}
fn from_observation(bytes: u128, partial: bool, proof: Option<&Evidence>) -> Processed {
    let mut result = Processed::new(bytes, partial);
    if let Some(e) = proof {
        result.attribute(e);
    }
    result
}
