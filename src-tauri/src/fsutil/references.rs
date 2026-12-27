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
    fn start(parent: &DirPin) -> Option<Self> {
        // Reopen the already checked directory, never its potentially changed
        // path. Full sharing keeps these read-only watches out of the way.
        use windows::Wdk::Foundation::OBJECT_ATTRIBUTES;
        use windows::Wdk::Storage::FileSystem::{
            NtCreateFile, FILE_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_REPARSE_POINT,
        };
        use windows::Win32::Foundation::UNICODE_STRING;
        use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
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
                false,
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

#[derive(Default)]
struct Watches {
    parents: HashMap<Id, Subscription>,
    unavailable: bool,
}

impl Watches {
    fn observe(&mut self, id: Id, parent: &DirPin) {
        if self.unavailable || self.parents.contains_key(&id) {
            return;
        }
        // Bound kernel resources even with an unusually large inventory.
        if self.parents.len() < 512 {
            if let Some(subscription) = Subscription::start(parent) {
                self.parents.insert(id, subscription);
                return;
            }
        }
        self.unavailable = true;
        self.parents.clear();
    }

    fn changed(&self) -> bool {
        let mut events = [HANDLE::default(); 64];
        let mut remaining = self.parents.values();
        loop {
            let mut count = 0;
            for sub in remaining.by_ref().take(events.len()) {
                events[count] = HANDLE(sub.event.as_raw_handle());
                count += 1;
            }
            if count == 0 {
                return false;
            }
            // Any completion (including overflow) or wait error invalidates
            // the cached evidence. Never reset an event and lose a change.
            if unsafe { WaitForMultipleObjects(&events[..count], false, 0) } != WAIT_TIMEOUT {
                return true;
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct References {
    ordinary: Vec<(PathBuf, Option<Vec<Id>>)>,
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
            Ok(ids) => self.ordinary.push((path.to_owned(), Some(ids.clone()))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                self.ordinary.push((path.to_owned(), None))
            }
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
        if !watches.unavailable && !watches.changed() {
            return true;
        }
        // An unrelated sibling can share the same parent. Arm fresh watches
        // before comparing all identities. If unsupported, perform a full
        // fresh comparison on every call. Never reuse a failed observation.
        let mut next = Watches {
            unavailable: watches.unavailable,
            ..Default::default()
        };
        *watches = Watches {
            unavailable: true,
            ..Default::default()
        };
        let mut walk = IdentityWalk::default();
        for (path, expected) in &self.ordinary {
            match (
                walk.read_observed(path, |id, parent| next.observe(id, parent)),
                expected,
            ) {
                (Ok(ids), Some(original)) if ids == *original => {}
                (Err(e), None) if e.kind() == io::ErrorKind::NotFound => {}
                _ => return false,
            }
        }
        if next.changed() {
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
        assert!(names.watches.get_mut().unwrap().changed());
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
