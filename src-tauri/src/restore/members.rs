//! A short-lived directory index tied to one verified preview. Cache entries
//! are read hints. A write always re-authorizes the session under CLEANUP_LOCK.
use super::{payload::Inventory, RestoreInputs};
use crate::{
    executor, fsutil, inventory, path_seal,
    safe_copy::{self, Destination, Operation},
};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    fs::File,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
#[cfg(test)]
mod tests;

const STALE: &str = "member:stale";
const LIMIT: &str = "member:limit";
const MANUAL: &str = "member:manual";
const PAGE: usize = 200;
const TTL: Duration = Duration::from_secs(300);
const MAX_BYTES: usize = 48 * 1024 * 1024;
const MAX_ACTIVE: usize = 2;
const ROOT: usize = usize::MAX;
type Error = String;
type Id = (u64, [u8; 16]);

#[cfg(test)]
thread_local! { static TEST_CLOCK:std::cell::Cell<Option<u64>>=const {std::cell::Cell::new(None)}; }

fn now() -> Result<u64, Error> {
    #[cfg(test)]
    if let Some(t) = TEST_CLOCK.get() {
        return Ok(t);
    }
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .map_err(|_| MANUAL.into())
}
fn within(expiry: Option<u64>, clock: u64) -> Result<(), Error> {
    if clock >= expiry.ok_or(MANUAL)? {
        return Err("member:expired".into());
    }
    Ok(())
}

#[derive(PartialEq)]
struct Stamp {
    folder: Id,
    map: (Id, u64, SystemTime),
    manifest: Option<(Id, u64, SystemTime)>,
    seal: String,
}

fn fingerprint(seal: &path_seal::PathMapSeal) -> Result<String, Error> {
    let digest = path_seal::map_digest(&serde_json::to_vec(seal).map_err(|_| STALE)?);
    if digest.is_empty() {
        return Err(STALE.into());
    }
    Ok(digest)
}
fn metadata(file: &File) -> Result<(Id, u64, SystemTime), Error> {
    let m = file.metadata().map_err(|_| STALE)?;
    Ok((
        fsutil::object_identity(file).map_err(|_| STALE)?,
        m.len(),
        m.modified().map_err(|_| STALE)?,
    ))
}

// Pins live for one read/write only. An idle browser cannot prevent pruning.
struct Held {
    stamp: Stamp,
    _pins: Vec<fsutil::DirPin>,
    _files: Vec<File>,
}
fn hold(session: &Path) -> Result<Held, Error> {
    let pins = fsutil::pin_local_scan_path(session).map_err(|_| STALE)?;
    let folder = fsutil::object_identity(pins.last().ok_or(STALE)?).map_err(|_| STALE)?;
    let (seal, file) = path_seal::hold_verified_seal(session).map_err(|_| STALE)?;
    let open = |rel: &str| fsutil::open_local_regular_file(&session.join(rel)).map_err(|_| STALE);
    let map = open("files/path_map.json")?;
    let stamp = metadata(&map)?;
    let mut files = vec![file, map];
    let manifest = if seal.file_manifest_digest.is_some() {
        let file = open(path_seal::FILE_MANIFEST_NAME)?;
        let mark = metadata(&file)?;
        files.push(file);
        Some(mark)
    } else {
        None
    };
    Ok(Held {
        stamp: Stamp {
            folder,
            map: stamp,
            manifest,
            seal: fingerprint(&seal)?,
        },
        _pins: pins,
        _files: files,
    })
}

/// One parent at a time, scoped to a single response. Inspect each leaf
/// relative to its pinned parent without opening file contents. Never shared
/// with the writer, which reopens and verifies the entire selected member.
#[derive(Default)]
struct PageReader {
    parent: PathBuf,
    pins: Vec<fsutil::DirPin>,
}
impl PageReader {
    fn bytes(&mut self, path: &Path) -> Option<u64> {
        fsutil::validate_local_scan_path(path).ok()?;
        let parent = path.parent()?;
        if parent.as_os_str() != self.parent.as_os_str() {
            self.pins = fsutil::pin_local_scan_path(parent).ok()?;
            self.parent = parent.to_owned();
        }
        let pin = fsutil::inspect_child(self.pins.last()?, path.file_name()?, false).ok()?;
        let metadata = fsutil::pin_metadata(&pin).ok()?;
        metadata.is_file().then_some(metadata.len())
    }
}

struct Node {
    grant: std::sync::OnceLock<String>,
    key: String,
    relative: String,
    digest: Option<String>,
    children: Vec<usize>,
}
pub(super) struct Index {
    id: String,
    name: String,
    session: PathBuf,
    sid: String,
    stamp: Stamp,
    expires: u64,
    created: Instant,
    roots: Vec<usize>,
    nodes: Vec<Node>,
    claimed: AtomicBool,
}

#[derive(serde::Serialize)]
struct Member {
    id: String,
    relative: String,
    directory: bool,
    bytes: Option<u64>,
}
#[derive(serde::Serialize)]
pub(crate) struct Page {
    items: Vec<Member>,
    next: Option<String>,
}

#[derive(serde::Serialize)]
pub(crate) struct SearchPage {
    items: Vec<Member>,
    page: usize,
    total: usize,
}

// A substring must normalize identically inside a path and on its own.
// str::to_lowercase uses surrounding letters for some word endings. Use
// scalar mappings instead, with a shared lowercase representative for
// variants of one capital. Never expand a capital mapping like ß -> SS.
fn search_key(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|ch| {
            if ch.is_ascii() || !ch.is_lowercase() {
                return ch;
            }
            let mut upper = ch.to_uppercase();
            let Some(capital) = upper.next() else {
                return ch;
            };
            if upper.next().is_some() {
                return ch;
            }
            let mut lower = capital.to_lowercase();
            match (lower.next(), lower.next()) {
                (Some(single), None) => single,
                _ => ch,
            }
        })
        .collect()
}

fn normalize_query(query: &str) -> Result<String, Error> {
    if query.len() > 512
        || query.chars().count() > 128
        || query.chars().any(char::is_control)
        || query.trim().is_empty()
    {
        return Err("member:query".into());
    }
    Ok(search_key(&query.trim().replace('\\', "/")))
}

static INDEXES: Mutex<VecDeque<Arc<Index>>> = Mutex::new(VecDeque::new());
fn lookup(id: &str) -> Result<Arc<Index>, Error> {
    let mut indexes = INDEXES.lock().map_err(|_| STALE)?;
    indexes.retain(|i| i.created.elapsed() < TTL);
    indexes
        .iter()
        .find(|i| i.id == id)
        .cloned()
        .ok_or_else(|| STALE.into())
}

#[tauri::command]
pub(crate) fn close_backup_members(version: String) {
    if let Ok(mut indexes) = INDEXES.lock() {
        indexes.retain(|i| i.id != version);
    }
}

fn expires(dir: &Path, name: &str) -> Option<u64> {
    super::session_expiry(dir, name, crate::constants::BACKUP_RETENTION_DAYS)
}

pub(super) fn index(
    dir: &Path,
    name: &str,
    inputs: &RestoreInputs,
    stop: impl Fn() -> bool,
) -> Result<Index, Error> {
    let expiry = expires(dir, name);
    within(expiry, now()?)?;
    let held = hold(dir)?;
    if fingerprint(&inputs.seal)? != held.stamp.seal {
        return Err(STALE.into());
    }
    let mut result = Index {
        id: inventory::token()?,
        name: name.into(),
        session: dir.into(),
        sid: safe_copy::interactive_account()?,
        stamp: held.stamp,
        expires: expiry.ok_or(MANUAL)?,
        created: Instant::now(),
        roots: Vec::new(),
        nodes: Vec::new(),
        claimed: AtomicBool::new(false),
    };
    result.build(inputs, &stop)?;

    if stop() {
        return Err(STALE.into());
    }
    Ok(result)
}

pub(super) fn publish(result: Index) -> Result<String, Error> {
    result.live()?;
    let id = result.id.clone();
    let mut indexes = INDEXES.lock().map_err(|_| STALE)?;
    while indexes.len() >= MAX_ACTIVE {
        indexes.pop_front();
    }
    // Only one idle reaper, including across repeated opens and closes.
    static REAPING: AtomicBool = AtomicBool::new(false);
    if !REAPING.swap(true, Ordering::AcqRel) {
        let spawn = std::thread::Builder::new()
            .name("backup-index".into())
            .spawn(|| loop {
                std::thread::sleep(Duration::from_secs(5));
                let Ok(mut all) = INDEXES.lock() else {
                    return;
                };
                all.retain(|i| i.created.elapsed() < TTL && now().is_ok_and(|t| t < i.expires));
                if all.is_empty() {
                    REAPING.store(false, Ordering::Release);
                    return;
                }
            });
        if spawn.is_err() {
            REAPING.store(false, Ordering::Release);
            return Err(LIMIT.into());
        }
    }
    indexes.push_back(Arc::new(result));
    Ok(id)
}

impl Index {
    fn build(&mut self, inputs: &RestoreInputs, stop: &impl Fn() -> bool) -> Result<(), Error> {
        let inventory = inputs.inventory.as_ref().ok_or(MANUAL)?;
        let mut by_key = HashMap::<String, usize>::new();
        let mut budget = MAX_BYTES;
        let mut names = BTreeMap::<String, String>::new();
        for (key, path) in &inputs.map {
            if !super::is_safe_map_rel(key)
                || inputs
                    .seal
                    .targets
                    .binary_search(&path_seal::normalize_target(path))
                    .is_err()
            {
                return Err(MANUAL.into());
            }
            let name = Path::new(path)
                .file_name()
                .and_then(|v| v.to_str())
                .ok_or(MANUAL)?;
            if !safe_copy::valid_name(name) {
                return Err(MANUAL.into());
            }
            names.insert(key.clone(), name.into());
        }
        // Add just enough of the approved parent chain to distinguish equal
        // names. Display labels never select a payload or change its basename.
        let mut parents = inputs
            .map
            .iter()
            .map(|(k, v)| (k.as_str(), Path::new(v).parent()))
            .collect::<BTreeMap<_, _>>();
        loop {
            if stop() {
                return Err(STALE.into());
            }
            let mut counts = HashMap::new();
            for name in names.values() {
                *counts.entry(name.to_lowercase()).or_insert(0usize) += 1;
            }
            if counts.len() == names.len() {
                break;
            }
            let mut progressed = false;
            for (key, name) in &mut names {
                if counts[&name.to_lowercase()] < 2 {
                    continue;
                }
                let parent = parents.get_mut(key.as_str()).ok_or(MANUAL)?;
                if let Some(path) = *parent {
                    let part = path
                        .file_name()
                        .unwrap_or(path.as_os_str())
                        .to_str()
                        .ok_or(MANUAL)?
                        .trim_end_matches(['\\', '/']);
                    budget = budget.checked_sub(part.len() + 1).ok_or(LIMIT)?;
                    *name = format!("{part}/{name}");
                    *parent = path.parent();
                    progressed = true;
                }
            }
            if !progressed {
                return Err(MANUAL.into());
            }
        }
        let mut add = |key: &str, digest: Option<&str>| -> Result<(), Error> {
            if stop() {
                return Err(STALE.into());
            }
            let relative = key.strip_prefix("files/").ok_or(MANUAL)?;
            let mut parts = relative.split('/');
            let root = parts.next().ok_or(MANUAL)?;
            let mut display = names.get(root).ok_or(MANUAL)?.clone();
            let mut path = format!("files/{root}");
            let mut parent = ROOT;
            for depth in 0..=64 {
                let next = parts.next();
                let leaf = next.is_none();
                if let Inventory::Complete(entries) = inventory {
                    if !leaf && entries.get(&path) != Some(&None) {
                        return Err(MANUAL.into());
                    }
                }
                let folded = path.to_lowercase();
                let index = if let Some(&index) = by_key.get(&folded) {
                    let existing = &self.nodes[index];
                    if existing.key != path
                        || existing.digest.is_some()
                        || (leaf && digest.is_some())
                    {
                        return Err(MANUAL.into());
                    }
                    index
                } else {
                    if self.nodes.len() >= path_seal::MAX_PAYLOAD_NODES {
                        return Err(LIMIT.into());
                    }
                    budget = budget
                        .checked_sub(320 + path.len() * 2 + display.len())
                        .ok_or(LIMIT)?;
                    let index = self.nodes.len();
                    self.nodes.push(Node {
                        grant: Default::default(),
                        key: path.clone(),
                        relative: display.clone(),
                        digest: if leaf {
                            digest.map(str::to_owned)
                        } else {
                            None
                        },
                        children: vec![],
                    });
                    by_key.insert(folded, index);
                    if parent == ROOT {
                        self.roots.push(index);
                    } else {
                        self.nodes[parent].children.push(index);
                    }
                    index
                };
                let Some(part) = next else {
                    return Ok(());
                };
                if depth >= 64 || !safe_copy::valid_name(part) {
                    return Err(MANUAL.into());
                }
                parent = index;
                path.push('/');
                path.push_str(part);
                display.push('/');
                display.push_str(part);
            }
            Err(LIMIT.into())
        };
        match inventory {
            Inventory::Complete(files) => {
                for (key, digest) in files {
                    add(key, digest.as_deref())?;
                }
            }
            Inventory::LegacyFiles(files) => {
                for (key, digest) in files {
                    add(key, Some(digest))?;
                }
            }
        }
        if !self.nodes.iter().any(|n| n.digest.is_some()) {
            return Err(MANUAL.into());
        }
        Ok(())
    }

    fn deadline(&self) -> Result<(), Error> {
        within(Some(self.expires), now()?)?;
        if self.created.elapsed() >= TTL {
            return Err(STALE.into());
        }
        Ok(())
    }
    fn live(&self) -> Result<(), Error> {
        self.deadline()?;
        if Some(self.expires) != expires(&self.session, &self.name)
            || safe_copy::interactive_account()? != self.sid
            || super::session_path(&self.name)? != self.session
        {
            return Err(STALE.into());
        }
        Ok(())
    }
    fn check(&self) -> Result<Held, Error> {
        self.live()?;
        let h = hold(&self.session)?;
        if h.stamp != self.stamp {
            return Err(STALE.into());
        }
        Ok(h)
    }
    fn node(&self, token: &str) -> Result<usize, Error> {
        let (grant, n) = token.rsplit_once(':').ok_or(STALE)?;
        let pos = n.parse::<usize>().map_err(|_| STALE)?;
        if self
            .nodes
            .get(pos)
            .and_then(|node| node.grant.get())
            .map(String::as_str)
            != Some(grant)
        {
            return Err(STALE.into());
        }
        Ok(pos)
    }
    fn member(&self, n: usize, reader: &mut PageReader) -> Result<Member, Error> {
        let row = &self.nodes[n];
        let directory = row.digest.is_none();
        let bytes = if directory {
            None
        } else {
            reader.bytes(&self.session.join(&row.key))
        };
        if row.grant.get().is_none() {
            let _ = row.grant.set(inventory::token()?);
        }
        let grant = row.grant.get().ok_or(STALE)?;
        Ok(Member {
            id: format!("{grant}:{n}"),
            relative: row.relative.clone(),
            directory,
            bytes,
        })
    }

    fn active(&self) -> Result<(), Error> {
        self.live()?;
        if self.claimed.load(Ordering::Acquire) || !std::ptr::eq(lookup(&self.id)?.as_ref(), self) {
            return Err(STALE.into());
        }
        Ok(())
    }

    fn matching(
        &self,
        needle: &str,
        offset: usize,
        stop: &impl Fn() -> bool,
    ) -> Result<(Vec<usize>, usize), Error> {
        let mut positions = Vec::with_capacity(PAGE);
        let mut total = 0;
        for (i, node) in self.nodes.iter().enumerate() {
            if stop() {
                return Err("scan:cancelled".into());
            }
            if i % 256 == 0 {
                self.deadline()?;
            }
            if node.digest.is_some() && search_key(&node.relative).contains(needle) {
                if total >= offset && positions.len() < PAGE {
                    positions.push(i);
                }
                total += 1;
            }
        }
        if offset > 0 && positions.is_empty() {
            return Err("member:page".into());
        }
        Ok((positions, total))
    }

    fn search(
        &self,
        query: &str,
        page: usize,
        stop: impl Fn() -> bool,
    ) -> Result<SearchPage, Error> {
        let needle = normalize_query(query)?;
        let offset = page.checked_mul(PAGE).ok_or("member:page")?;
        self.active()?;
        let _held = self.check()?;
        let mut reader = PageReader::default();
        let (positions, total) = self.matching(&needle, offset, &stop)?;
        self.active()?;
        let mut items = Vec::with_capacity(positions.len());
        for n in positions {
            if stop() {
                return Err("scan:cancelled".into());
            }
            items.push(self.member(n, &mut reader)?);
        }
        self.active()?;
        Ok(SearchPage { items, total, page })
    }

    fn page(
        &self,
        parent: Option<&str>,
        cursor: Option<&str>,
        stop: impl Fn() -> bool,
    ) -> Result<Page, Error> {
        let _held = self.check()?;
        let mut reader = PageReader::default();
        let children = if let Some(token) = parent {
            let node = &self.nodes[self.node(token)?];
            if node.digest.is_some() {
                return Err(STALE.into());
            }
            &node.children
        } else {
            &self.roots
        };
        // The previous page's last issued member is the cursor. Child
        // positions increase in insertion order and belong to one parent.
        let offset = match cursor {
            Some(token) => {
                children
                    .binary_search(&self.node(token)?)
                    .map_err(|_| STALE)?
                    + 1
            }
            None => 0,
        };
        if cursor.is_some() && (offset >= children.len() || !offset.is_multiple_of(PAGE)) {
            return Err(STALE.into());
        }
        let mut items = Vec::new();
        for &n in children.iter().skip(offset).take(PAGE) {
            if stop() {
                return Err("scan:cancelled".into());
            }
            items.push(self.member(n, &mut reader)?);
        }
        self.active()?;
        let end = offset + items.len();
        let next = if end < children.len() {
            items.last().map(|item| item.id.clone())
        } else {
            None
        };
        Ok(Page { items, next })
    }
}

#[tauri::command]
pub(crate) async fn search_backup_members(
    version: String,
    query: String,
    page: usize,
    scan_id: u32,
) -> Result<SearchPage, Error> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::scan_task::run(scan_id, || {
            lookup(&version)?.search(&query, page, crate::scan_task::cancelled)
        })
    })
    .await
    .map_err(|_| STALE)??
}

#[tauri::command]
pub(crate) async fn list_backup_members(
    version: String,
    parent: Option<String>,
    cursor: Option<String>,
    scan_id: u32,
) -> Result<Page, Error> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::scan_task::run(scan_id, || {
            lookup(&version)?.page(
                parent.as_deref(),
                cursor.as_deref(),
                crate::scan_task::cancelled,
            )
        })
    })
    .await
    .map_err(|_| STALE)??
}

fn retrieve(
    list: &Index,
    member: &str,
    dest: &Destination,
    op: &safe_copy::CopyGuard,
) -> Result<safe_copy::Report, Error> {
    let node = &list.nodes[list.node(member)?];
    let digest = node.digest.as_deref().ok_or(MANUAL)?;
    let name = node.relative.rsplit('/').next().ok_or(MANUAL)?;
    op.locked(|| {
        let _held = list.check()?;
        if !super::publish::automatic_file_restore_supported() || executor::reboot::any_pending() {
            return Err(MANUAL.into());
        }
        let inputs = safe_copy::checked_step(STALE, || {
            super::validate_session(&list.session, executor::cleanup_cancelled)
        })?;
        if fingerprint(&inputs.seal)? != list.stamp.seal {
            return Err(STALE.into());
        }
        let actual = match inputs.inventory.as_ref().ok_or(MANUAL)? {
            Inventory::Complete(entries) => entries.get(&node.key).and_then(Option::as_deref),
            Inventory::LegacyFiles(entries) => entries.get(&node.key).map(String::as_str),
        };
        if actual != Some(digest) {
            return Err(STALE.into());
        }
        let source =
            safe_copy::Source::inspect(list.session.join(&node.key), name.into(), Some(digest))?;
        let blocked = inputs.map.values().map(PathBuf::from).collect::<Vec<_>>();
        Ok(safe_copy::save_checked(
            dest,
            &[source],
            &blocked,
            || {
                if executor::reboot::any_pending() {
                    return Err(MANUAL.into());
                }
                list.live()
            },
            || list.deadline(),
            || op.stopped(),
        ))
    })
}

#[tauri::command]
pub(crate) async fn retrieve_backup_file(
    window: tauri::WebviewWindow,
    version: String,
    member: String,
    operation_id: String,
) -> Result<safe_copy::Report, Error> {
    let owner = window.hwnd().map_err(|_| STALE)?.0 as isize;
    let op = Operation::begin("member", &operation_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let list = lookup(&version)?;
        list.check()?;
        if list.nodes[list.node(&member)?].digest.is_none()
            || list.claimed.swap(true, Ordering::AcqRel)
        {
            return Err(STALE.into());
        }
        let dest = Destination::pick(owner, &list.sid)?;
        retrieve(&list, &member, &dest, &op)
    })
    .await
    .map_err(|_| "copy:unknown")?
}
