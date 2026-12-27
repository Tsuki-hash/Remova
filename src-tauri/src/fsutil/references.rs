//! Reuse local identity evidence only while its directory entries stay put.
//! Registration changes and existing links have separate checks. Here the
//! important cases are an ordinary component being replaced and a previously
//! missing component being created. Watch the parent *before* looking up each
//! component, including the first missing one. Never enumerate a directory.
use super::{DirPin, IdentityWalk};
use std::{
    cell::UnsafeCell,
    collections::HashMap,
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    sync::Mutex,
};
use windows::Win32::{
    Foundation::{HANDLE, WAIT_TIMEOUT},
    Storage::FileSystem::{
        ReadDirectoryChangesW, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_ATTRIBUTES,
        FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_SECURITY,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    },
    System::{
        Threading::{CreateEventW, WaitForMultipleObjects},
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
    },
};

type Id = (u32, u64);

#[cfg(test)]
thread_local! {
    static DENY_PARENT:std::cell::Cell<Option<Id>>=const {std::cell::Cell::new(None)};
    static FULL_READS:std::cell::Cell<usize>=const {std::cell::Cell::new(0)};
}

struct Pending {
    state: UnsafeCell<OVERLAPPED>,
    // The notification is only an invalidation hint. Never parse its names.
    buffer: UnsafeCell<[u32; 32]>,
}

struct Subscription {
    directory: DirPin,
    event: OwnedHandle,
    pending: Box<Pending>,
}

// SAFETY: the operation belongs to the two owned kernel handles. Moving
// their owner between threads never moves the allocation used by Windows.
// No Rust code reads the output buffer. Cancellation uses CancelIoEx and
// waits for completion before freeing that allocation, even on another thread.
unsafe impl Send for Subscription {}

impl Subscription {
    fn start(parent: &DirPin, subtree: bool) -> Option<Self> {
        // Reopen the already checked directory, never its potentially changed
        // path. Full sharing keeps these read-only watches out of the way.
        use windows::Wdk::Foundation::OBJECT_ATTRIBUTES;
        use windows::Wdk::Storage::FileSystem::{
            NtCreateFile, FILE_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_REPARSE_POINT,
        };
        use windows::Win32::Foundation::UNICODE_STRING;
        use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
        #[cfg(test)]
        if DENY_PARENT
            .get()
            .is_some_and(|id| parent.file_identity().ok() == Some(id))
        {
            return None;
        }
        let directory = {
            let name = UNICODE_STRING::default();
            let request = OBJECT_ATTRIBUTES {
                Length: std::mem::size_of::<OBJECT_ATTRIBUTES>() as u32,
                RootDirectory: parent.handle,
                ObjectName: &name,
                Attributes: 0x1000,
                ..Default::default()
            };
            let mut handle = HANDLE::default();
            let mut status = windows::Win32::System::IO::IO_STATUS_BLOCK::default();
            // SAFETY: the parent outlives the call. An empty relative name requests
            // the same object. No synchronous flag on this private watch handle.
            let opened = unsafe {
                NtCreateFile(
                    &mut handle,
                    FILE_LIST_DIRECTORY | windows::Win32::Storage::FileSystem::FILE_READ_ATTRIBUTES,
                    &request,
                    &mut status,
                    None,
                    FILE_FLAGS_AND_ATTRIBUTES(0),
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    FILE_OPEN,
                    FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT,
                    None,
                    0,
                )
            };
            if opened.0 < 0 {
                return None;
            }
            let directory = DirPin {
                handle,
                guard: None,
            };
            if directory.file_identity().ok()? != parent.file_identity().ok()?
                || super::is_reparse_metadata(&super::pin_metadata(&directory).ok()?)
            {
                return None;
            }
            directory
        };
        let event = unsafe {
            let handle = CreateEventW(None, true, false, None).ok()?;
            OwnedHandle::from_raw_handle(handle.0)
        };
        let pending = Box::new(Pending {
            state: UnsafeCell::new(OVERLAPPED {
                hEvent: HANDLE(event.as_raw_handle()),
                ..Default::default()
            }),
            buffer: UnsafeCell::new([0; 32]),
        });
        // SAFETY: both pointers remain valid and DWORD-aligned through Drop.
        // Each request owns a separate manual reset event and is issued once.
        unsafe {
            ReadDirectoryChangesW(
                directory.handle,
                pending.buffer.get().cast(),
                std::mem::size_of::<[u32; 32]>() as u32,
                subtree,
                FILE_NOTIFY_CHANGE_DIR_NAME
                    | FILE_NOTIFY_CHANGE_FILE_NAME
                    | FILE_NOTIFY_CHANGE_ATTRIBUTES
                    | FILE_NOTIFY_CHANGE_SECURITY,
                None,
                Some(pending.state.get()),
                None,
            )
            .ok()?;
        }
        Some(Self {
            directory,
            event,
            pending,
        })
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        let handle = self.directory.handle;
        let request = self.pending.state.get();
        // An already completed request can race cancellation. Drain either
        // result before releasing the buffer, event, or directory handle.
        unsafe {
            let _ = CancelIoEx(handle, Some(request));
            let _ = GetOverlappedResult(handle, request, &mut 0, true);
        }
    }
}

// Each ordinary reference records its complete chain. For a missing
// name the chain stops at the last existing directory. Watching this
// parent is essential even when the remaining suffix is several levels deep.
struct Reference {
    path: PathBuf,
    ids: Vec<Id>,
    exists: bool,
}

impl Reference {
    fn matches(&self, walk: &mut IdentityWalk, observe: impl FnMut(Id, &DirPin)) -> bool {
        #[cfg(test)]
        FULL_READS.set(FULL_READS.get() + 1);
        match walk.read_observed(&self.path, observe) {
            Ok(ids) => self.exists && ids == self.ids,
            Err(e) => {
                !self.exists
                    && e.kind() == io::ErrorKind::NotFound
                    && walk.chain.iter().map(|v| v.2).eq(self.ids.iter().copied())
            }
        }
    }

    fn parents(&self) -> &[Id] {
        &self.ids[..self.ids.len().saturating_sub(usize::from(self.exists))]
    }
}

const MAX_PARENTS: usize = 512;
type Plan = std::sync::Arc<HashMap<Id, bool>>;

// Cover the same directory chains within the handle budget. Start at the
// volume roots and split into narrower watches while there is space. Only
// descend recursively below a verified local directory, never a whole drive.
// A recursive watch is still an invalidation signal, never identity evidence.
fn compact(names: &[Reference]) -> Option<Plan> {
    use std::collections::{BTreeMap, BTreeSet, VecDeque};
    let mut roots = BTreeSet::new();
    let mut children: BTreeMap<Id, BTreeSet<Id>> = BTreeMap::new();
    for entry in names {
        let parents = entry.parents();
        if let Some(root) = parents.first() {
            roots.insert(*root);
        }
        for edge in parents.windows(2) {
            children.entry(edge[0]).or_default().insert(edge[1]);
        }
    }
    let mut queue: VecDeque<_> = roots.iter().copied().collect();
    let mut plan: HashMap<_, _> = roots.iter().map(|id| (*id, false)).collect();
    while let Some(parent) = queue.pop_front() {
        let Some(group) = children.get(&parent) else {
            continue;
        };
        if plan.len() + group.len() > MAX_PARENTS && !roots.contains(&parent) {
            plan.insert(parent, true);
            continue;
        }
        for child in group {
            if plan.insert(*child, false).is_some() {
                return None;
            }
            queue.push_back(*child);
        }
    }
    Some(std::sync::Arc::new(plan))
}

#[derive(Default)]
struct Watches {
    plan: Option<Plan>,
    overflow: bool,
    parents: HashMap<Id, Subscription>,
    // A denied directory must not disable the rest of the index.
    direct: std::collections::HashSet<Id>,
    unavailable: bool,
}

impl Watches {
    fn observe(&mut self, id: Id, parent: &DirPin) {
        if self.unavailable
            || self.overflow
            || self.parents.contains_key(&id)
            || self.direct.contains(&id)
        {
            return;
        }
        let recursive = match &self.plan {
            Some(plan) => match plan.get(&id) {
                Some(value) => *value,
                None => return,
            },
            None => false,
        };
        if self.parents.len() == MAX_PARENTS {
            if self.plan.is_none() {
                self.overflow = true;
                self.parents.clear();
                self.direct.clear();
                return;
            }
        } else if let Some(subscription) = Subscription::start(parent, recursive) {
            self.parents.insert(id, subscription);
            return;
        }
        self.direct.insert(id);
    }

    fn pending(&self) -> Result<Option<Id>, ()> {
        let mut events = [HANDLE::default(); 64];
        let mut ids = [Id::default(); 64];
        let mut remaining = self.parents.iter();
        loop {
            let mut count = 0;
            for (id, sub) in remaining.by_ref().take(events.len()) {
                events[count] = HANDLE(sub.event.as_raw_handle());
                ids[count] = *id;
                count += 1;
            }
            if count == 0 {
                return Ok(None);
            }
            // Each event is unique. A wait error cannot count as quiet.
            let result = unsafe { WaitForMultipleObjects(&events[..count], false, 0) };
            if result != WAIT_TIMEOUT {
                return ids[..count]
                    .get(result.0 as usize)
                    .copied()
                    .map(Some)
                    .ok_or(());
            }
        }
    }

    fn confirm(&mut self, names: &[Reference]) -> bool {
        if !self.direct.is_empty() {
            let mut walk = IdentityWalk::default();
            for entry in names {
                if entry.parents().iter().any(|id| self.direct.contains(id))
                    && !entry.matches(&mut walk, |_, _| {})
                {
                    return false;
                }
            }
        }
        // A concurrent change may arrive during validation. Drain a bounded
        // number of events, then refuse rather than use a moving snapshot.
        for _ in 0..self.parents.len() + 8 {
            let id = match self.pending() {
                Ok(None) => return true,
                Ok(Some(id)) => id,
                Err(()) => return false,
            };
            let recursive = self
                .plan
                .as_ref()
                .and_then(|p| p.get(&id))
                .copied()
                .unwrap_or(false);
            let Some(previous) = self.parents.get_mut(&id) else {
                return false;
            };
            // Subscribe on the same object before reading. Another parent
            // watch covers replacement of this directory itself.
            let Some(next) = Subscription::start(&previous.directory, recursive) else {
                return false;
            };
            *previous = next;
            if !previous.confirm_entries(id, recursive, names) {
                return false;
            }
        }
        false
    }
}

impl Subscription {
    fn confirm_entries(&self, id: Id, recursive: bool, names: &[Reference]) -> bool {
        let mut seen = std::collections::HashSet::new();
        let mut walk = IdentityWalk::default();
        for entry in names {
            let Some(at) = entry.parents().iter().position(|&ancestor| ancestor == id) else {
                continue;
            };
            if recursive {
                if !entry.matches(&mut walk, |_, _| {}) {
                    return false;
                }
                continue;
            }
            // A direct notification concerns one component. Verify each
            // distinct registered child once, without walking sibling trees.
            let Some(name) = entry
                .path
                .components()
                .filter_map(|c| match c {
                    std::path::Component::Normal(p) => Some(p),
                    _ => None,
                })
                .nth(at)
            else {
                return false;
            };
            let expected = entry.ids.get(at + 1).copied();
            if !seen.insert((name, expected)) {
                continue;
            }
            match super::open_relative_with_share(&self.directory, name, 0x80, 7, false) {
                Ok(pin) if expected.is_some() && pin.file_identity().ok() == expected => {}
                Err(e) if expected.is_none() && e.kind() == io::ErrorKind::NotFound => {}
                _ => return false,
            }
        }
        true
    }
}

#[derive(Default)]
pub(crate) struct References {
    ordinary: Vec<Reference>,
    watches: Mutex<Watches>,
}

impl References {
    pub(crate) fn read(&mut self, walk: &mut IdentityWalk, path: &Path) -> io::Result<Vec<Id>> {
        let watches = self
            .watches
            .get_mut()
            .map_err(|_| io::Error::other("location watch unavailable"))?;
        let read = walk.read_observed(path, |id, parent| watches.observe(id, parent));
        match &read {
            Ok(ids) => self.ordinary.push(Reference {
                path: path.to_owned(),
                ids: ids.clone(),
                exists: true,
            }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => self.ordinary.push(Reference {
                path: path.to_owned(),
                ids: walk.chain.iter().map(|v| v.2).collect(),
                exists: false,
            }),
            // Links and denied references are checked separately on every use.
            Err(_) => {}
        }
        read
    }

    pub(crate) fn current(&self) -> bool {
        if self.ordinary.is_empty() {
            return true;
        }
        let Ok(mut watches) = self.watches.lock() else {
            return false;
        };
        if !watches.unavailable && !watches.overflow {
            if watches.confirm(&self.ordinary) {
                return true;
            }
            // Never let a new subscription bless an old, rejected snapshot.
            *watches = Watches {
                unavailable: true,
                ..Default::default()
            };
            return false;
        }
        // An unrelated sibling can share the same parent. Arm fresh watches
        // before comparing all identities. If unsupported, perform a full
        // fresh comparison on every call. Never reuse a failed observation.
        let plan = if watches.overflow {
            compact(&self.ordinary)
        } else {
            watches.plan.clone()
        };
        let mut next = Watches {
            unavailable: watches.unavailable || (watches.overflow && plan.is_none()),
            plan,
            ..Default::default()
        };
        *watches = Watches {
            unavailable: true,
            ..Default::default()
        };
        let mut walk = IdentityWalk::default();
        for entry in &self.ordinary {
            if !entry.matches(&mut walk, |id, parent| next.observe(id, parent)) {
                return false;
            }
        }
        if next.overflow
            || next.plan.as_ref().is_some_and(|plan| {
                !next.unavailable && next.parents.len() + next.direct.len() != plan.len()
            })
            || !next.confirm(&self.ordinary)
        {
            return false;
        }
        *watches = next;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    #[test]
    fn deep_registrations_keep_bounded_change_detection() {
        let tmp = TempDir::new("deep-registration");
        let mut names = References::default();
        let mut walk = IdentityWalk::default();
        let mut targets = vec![];
        for i in 0..110 {
            let path = tmp.subdir(&format!("Vendor{i}/Layer/Cache/Version/Local/Files"));
            names.read(&mut walk, &path).unwrap();
            targets.push(path);
        }
        drop(walk);
        assert!(names.current());
        for _ in 0..128 {
            assert!(names.current());
        }
        // A sibling in the common temp parent does not affect any registration.
        for i in 0..4 {
            tmp.subdir(&format!("Other{i}"));
            assert!(names.current());
        }
        let observations = names.watches.get_mut().unwrap();
        assert!(!observations.unavailable);
        assert!(observations.parents.len() <= MAX_PARENTS);
        assert!(observations.direct.is_empty());
        let old = targets.last().unwrap();
        let parent = old.parent().unwrap();
        std::fs::rename(old, parent.join("previous")).unwrap();
        std::fs::create_dir(old).unwrap();
        assert!(!names.current(), "the last branch must be covered too");
        assert!(!names.current(), "the rejected decision must stay invalid");
    }

    #[test]
    fn one_unavailable_parent_does_not_discard_unrelated_watches() {
        let tmp = TempDir::new("one-unavailable");
        let unobserved = tmp.subdir("Limited");
        let ordinary = tmp.subdir("Other");
        let file = unobserved.join("tool");
        let other = ordinary.join("tool");
        std::fs::write(&file, b"one").unwrap();
        std::fs::write(&other, b"two").unwrap();
        let mut names = References::default();
        let mut walk = IdentityWalk::default();
        DENY_PARENT.set(
            super::super::path_id_chain(&unobserved)
                .unwrap()
                .last()
                .copied(),
        );
        names.read(&mut walk, &file).unwrap();
        names.read(&mut walk, &other).unwrap();
        drop(walk);
        DENY_PARENT.set(None);
        assert!(names.current());
        let state = names.watches.get_mut().unwrap();
        assert!(!state.unavailable && !state.parents.is_empty());
        assert_eq!(state.direct.len(), 1);
        FULL_READS.set(0);
        for _ in 0..3 {
            assert!(names.current());
        }
        assert_eq!(FULL_READS.get(), 3);
        std::fs::rename(&file, unobserved.join("old")).unwrap();
        std::fs::write(&file, b"replacement").unwrap();
        assert!(!names.current());
    }

    #[test]
    fn quiet_parent_is_reused_and_rearmed_after_sibling_changes() {
        let tmp = TempDir::new("parent-watch");
        let path = tmp.subdir("Configured");
        let absent = tmp.join("Absent");
        let mut names = References::default();
        let mut walk = IdentityWalk::default();
        let depth = names.read(&mut walk, &path).unwrap().len();
        assert_eq!(
            names.read(&mut walk, &absent).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        drop(walk);
        {
            let initial = names.watches.get_mut().unwrap();
            assert!(!initial.unavailable);
            assert_eq!(initial.parents.len(), depth - 1);
        }
        assert!(names.current());
        tmp.subdir("unrelated");
        assert!(names
            .watches
            .get_mut()
            .unwrap()
            .pending()
            .unwrap()
            .is_some());
        assert!(names.current());
        std::thread::scope(|s| {
            s.spawn(|| std::fs::create_dir(&absent).unwrap())
                .join()
                .unwrap();
        });
        assert!(!names.current());
        assert!(!names.current());
        std::thread::spawn(move || drop(names)).join().unwrap();
    }

    #[test]
    fn unavailable_parent_watch_never_reuses_a_positive_read() {
        let tmp = TempDir::new("no-parent-watch");
        let path = tmp.subdir("Original");
        let mut names = References::default();
        names.read(&mut IdentityWalk::default(), &path).unwrap();
        *names.watches.get_mut().unwrap() = Watches {
            unavailable: true,
            ..Default::default()
        };
        assert!(names.current());
        // Hitting the handle budget or a denied parent must not repeatedly
        // allocate a fresh set of watches for every file or backup chunk.
        assert!(names.watches.get_mut().unwrap().unavailable);
        assert!(names.watches.get_mut().unwrap().parents.is_empty());
        std::fs::rename(&path, tmp.join("Earlier")).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(!names.current());
    }
}
