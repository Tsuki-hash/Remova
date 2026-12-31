//! Save an authorized file to a new, user-controlled location. Neither IPC
//! command accepts a source path or a destination path from the webview.
mod access;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) mod probe {
    use std::cell::RefCell;
    use std::io::Write;
    pub const CREATED: usize = 0;
    pub const BYTES: usize = 1;
    pub const RENAMED: usize = 2;
    pub const KEPT: usize = 3;
    type Action = Box<dyn FnMut(usize)>;
    thread_local! {
        pub(super) static FAIL_WRITE:RefCell<Option<Box<dyn FnOnce()>>>=const{RefCell::new(None)};
        static EVENTS:RefCell<[usize;4]>= const{ RefCell::new([0;4]) };
        pub(crate) static ACTION:RefCell<Option<Action>>=const{RefCell::new(None)};
        pub(crate) static SHELL:RefCell<Option<String>>=RefCell::new(super::account().ok());
    }
    pub(crate) fn reset() {
        EVENTS.set([0; 4]);
    }
    pub(crate) fn counts() -> [usize; 4] {
        EVENTS.with_borrow(|v| *v)
    }
    pub(super) fn record(key: usize, n: usize) {
        EVENTS.with_borrow_mut(|e| e[key] += n);
        ACTION.with_borrow_mut(|a| {
            if let Some(run) = a {
                run(key)
            }
        });
    }
    pub(super) struct Reader<'a>(pub(super) &'a std::fs::File);
    impl std::io::Read for Reader<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            crate::test_support::io_failure::check("source")?;
            std::io::Read::read(&mut self.0, buf)
        }
    }
    pub(super) struct Sink<'a>(pub(super) &'a std::fs::File);
    impl Write for Sink<'_> {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if let Some(fail) = FAIL_WRITE.take() {
                fail();
                return Err(std::io::Error::from_raw_os_error(112));
            }
            let n = self.0.write(buf)?;
            if n > 0 {
                record(BYTES, n);
            }
            Ok(n)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            self.0.flush()
        }
    }
}

use crate::{
    fsutil::{self, DirPin},
    path_seal,
    restore::publish,
    sysops,
};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{self, Seek},
    path::{Path, PathBuf},
};
use windows::Win32::Storage::FileSystem::READ_CONTROL;

type Error = String;
type Id = (u64, [u8; 16]);
const PRIVATE: &str = "copy:private";
const FOLDER: &str = "copy:folder";
const SOURCE: &str = "copy:source";
const CHANGED: &str = "copy:changed";
const CANCEL: &str = "copy:cancel";
const ACCOUNT: &str = "copy:account";
const UNSUPPORTED: &str = "copy:unsupported";

pub(crate) fn account() -> Result<String, Error> {
    sysops::current_user_sid().ok_or_else(|| ACCOUNT.into())
}

pub(crate) fn interactive_account() -> Result<String, Error> {
    let sid = account()?;
    #[cfg(test)]
    let shell = probe::SHELL.with_borrow(Clone::clone);
    #[cfg(not(test))]
    let shell = sysops::shell_user_sid();
    if shell.as_ref() != Some(&sid) {
        return Err(ACCOUNT.into());
    }
    Ok(sid)
}

pub(crate) fn valid_name(name: &str) -> bool {
    if name.is_empty()
        || name.ends_with(['.', ' '])
        || name.encode_utf16().count() > 255
        || name
            .chars()
            .any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c))
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) && !["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix)
            .is_some_and(|s| s.chars().count() == 1 && "0123456789¹²³".contains(s))
    })
}

fn plain(file: &File) -> Result<(), Error> {
    let meta = file.metadata().map_err(|_| SOURCE)?;
    if !meta.is_file()
        || fsutil::is_reparse_metadata(&meta)
        || crate::migrate::source_encrypted(&meta)
    {
        return Err(UNSUPPORTED.into());
    }
    fsutil::reject_named_data_streams(file).map_err(|_| UNSUPPORTED.into())
}

fn open_file(path: &Path) -> Result<File, Error> {
    let (_pins, leaf) =
        fsutil::open_local_scan_leaf(path, READ_CONTROL.0 | 0x81, 1).map_err(|_| SOURCE)?;
    if leaf.file_link_count().map_err(|_| SOURCE)? != 1 {
        return Err(SOURCE.into());
    }
    let file = fsutil::clone_pinned_regular_file(&leaf).map_err(|_| SOURCE)?;
    plain(&file)?;
    Ok(file)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Source {
    path: PathBuf,
    name: String,
    id: Id,
    len: u64,
    digest: String,
}

impl Source {
    pub(crate) fn matches(&self, id: Id, len: u64) -> bool {
        self.id == id && self.len == len
    }

    pub(crate) fn inspect(
        path: PathBuf,
        name: String,
        expected: Option<&str>,
    ) -> Result<Self, Error> {
        if !valid_name(&name) {
            return Err(SOURCE.into());
        }
        let file = open_file(&path)?;
        let id = fsutil::object_identity(&file).map_err(|_| SOURCE)?;
        let len = file.metadata().map_err(|_| SOURCE)?.len();
        #[cfg(test)]
        let input = probe::Reader(&file);
        #[cfg(not(test))]
        let input = &file;
        let digest = checked_step(SOURCE, || path_seal::publication_reader_digest(input))?;
        if expected.is_some_and(|s| s != digest) {
            return Err(CHANGED.into());
        }
        Ok(Self {
            path,
            name,
            id,
            len,
            digest,
        })
    }

    fn open(&self) -> Result<File, Error> {
        let file = open_file(&self.path)?;
        if fsutil::object_identity(&file).map_err(|_| SOURCE)? != self.id
            || file.metadata().map_err(|_| SOURCE)?.len() != self.len
        {
            return Err(CHANGED.into());
        }
        Ok(file)
    }
}

pub(crate) struct Destination {
    path: PathBuf,
    sid: String,
    id: Id,
    shell: Option<String>,
}

impl Destination {
    pub(crate) fn capture(path: PathBuf, sid: String) -> Result<Self, Error> {
        if account()? != sid
            || !crate::safety::is_safe_restore_target(&path)
            || !crate::safety::is_safe_restore_parent(&path)
        {
            return Err(FOLDER.into());
        }
        let (_, dir) = open_dir(&path)?;
        let id = fsutil::object_identity(&dir).map_err(|_| FOLDER)?;
        let dest = Self {
            path,
            sid,
            id,
            shell: None,
        };
        dest.check(&dir, &[], None)?;
        Ok(dest)
    }

    pub(crate) fn pick(owner: isize, sid: &str) -> Result<Self, Error> {
        if interactive_account()? != sid {
            return Err(ACCOUNT.into());
        }
        let path = crate::folder_references::pick_folder(owner)?.ok_or(CANCEL)?;
        if interactive_account()? != sid {
            return Err(ACCOUNT.into());
        }
        let mut dest = Self::capture(PathBuf::from(path), sid.to_owned())?;
        dest.shell = Some(sid.to_owned());
        Ok(dest)
    }

    fn check(&self, dir: &DirPin, kept: &[Source], temporary: Option<&str>) -> Result<(), Error> {
        if account()? != self.sid
            || self
                .shell
                .as_ref()
                .is_some_and(|sid| sysops::shell_user_sid().as_ref() != Some(sid))
        {
            return Err(ACCOUNT.into());
        }
        if fsutil::object_identity(dir).map_err(|_| FOLDER)? != self.id
            || fsutil::object_identity(&open_dir(&self.path)?.1).map_err(|_| FOLDER)? != self.id
        {
            return Err(CHANGED.into());
        }
        access::readers(dir, &self.sid, true)?;
        let expected = kept.len() + usize::from(temporary.is_some());
        let (entries, capped) = fsutil::read_pinned_directory_entries(dir, expected + 1, || false)
            .map_err(|_| FOLDER)?;
        if capped || entries.len() != expected {
            return Err(FOLDER.into());
        }
        for (name, _) in entries {
            let name = name.to_str().ok_or(FOLDER)?;
            if Some(name) == temporary {
                continue;
            }
            let prior = kept.iter().find(|src| src.name == name).ok_or(FOLDER)?;
            let file = prior.open()?;
            access::readers(&file, &self.sid, true)?;
            if path_seal::publication_reader_digest(&file).map_err(|_| CHANGED)? != prior.digest {
                return Err(CHANGED.into());
            }
        }
        Ok(())
    }
}

pub(crate) fn private_directory(path: &Path, sid: &str) -> Result<Id, Error> {
    let (_parents, dir) = open_dir(path)?;
    access::readers(&dir, sid, true)?;
    fsutil::object_identity(&dir).map_err(|_| FOLDER.into())
}

/// Keep the reviewed directory alive for fresh descriptor reads, even when
/// its own deletion is pending and reopening it by name would fail.
pub(crate) struct PrivateDirectory {
    _parents: Vec<DirPin>,
    pub(crate) pin: DirPin,
}
impl PrivateDirectory {
    pub(crate) fn hold(path: &Path, sid: &str, deletion: bool) -> Result<Self, Error> {
        // On a selected cache directory the extra handle needs only
        // READ_CONTROL and attributes, and must permit the deletion pin.
        let (parents, pin) = if deletion {
            fsutil::open_local_scan_leaf(path, READ_CONTROL.0 | 0x80, 5).map_err(|_| FOLDER)?
        } else {
            open_dir(path)?
        };
        let held = Self {
            _parents: parents,
            pin,
        };
        held.check(sid)?;
        Ok(held)
    }
    pub(crate) fn check(&self, sid: &str) -> Result<(), Error> {
        plain_directory(&self.pin)?;
        access::readers(&self.pin, sid, true)?;
        Ok(())
    }
}

fn open_dir(path: &Path) -> Result<(Vec<DirPin>, DirPin), Error> {
    let (parents, dir) =
        fsutil::open_local_scan_leaf(path, READ_CONTROL.0 | 0x81, 1).map_err(|_| FOLDER)?;
    plain_directory(&dir)?;
    Ok((parents, dir))
}

fn plain_directory(dir: &DirPin) -> Result<(), Error> {
    let meta = fsutil::pin_metadata(dir).map_err(|_| FOLDER)?;
    if !meta.is_dir()
        || fsutil::is_reparse_metadata(&meta)
        || crate::migrate::source_encrypted(&meta)
    {
        return Err(UNSUPPORTED.into());
    }
    Ok(())
}

#[derive(Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum State {
    Saved,
    Failed,
    Skipped,
    Unverified,
}
#[derive(Debug, serde::Serialize)]
pub(crate) struct Item {
    pub(crate) name: String,
    pub(crate) state: State,
    pub(crate) reason: Option<String>,
}
#[derive(Debug, serde::Serialize)]
pub(crate) struct Report {
    pub(crate) items: Vec<Item>,
    pub(crate) folder: String,
}

fn preflight(dest: &Destination, sources: &[Source], excluded: &[PathBuf]) -> Result<(), Error> {
    if !publish::automatic_file_restore_supported() {
        return Err(UNSUPPORTED.into());
    }
    let mut names = BTreeSet::new();
    for src in sources {
        if !valid_name(&src.name)
            || !names.insert(src.name.to_lowercase())
            || !crate::safety::is_safe_restore_target(&dest.path.join(&src.name))
        {
            return Err(FOLDER.into());
        }
    }
    if dest.shell.is_some() {
        crate::protection::Owners::read(None)
            .verify(dest.path.to_str().ok_or(FOLDER)?)
            .map_err(|_| "copy:scope")?;
    }
    let mut roots = excluded.to_vec();
    roots.extend(sources.iter().map(|s| s.path.clone()));
    roots.push(crate::backup::backup_root());
    roots.extend(crate::scan_allow::pending_paths()?);
    for id in [
        windows::Win32::UI::Shell::FOLDERID_Startup,
        windows::Win32::UI::Shell::FOLDERID_CommonStartup,
    ] {
        if let Some(path) = sysops::known_folder(&id) {
            roots.push(path);
        }
    }
    crate::protection::ProtectedRoots::resolved(&roots)
        .verify(dest.path.to_str().ok_or(FOLDER)?)
        .map_err(|_| "copy:scope".into())
}

// Source inspection, session validation and streaming can all block on
// I/O. Map only a stop observed by the failing step to cancellation.
pub(crate) fn checked_step<T>(
    failure: &'static str,
    work: impl FnOnce() -> Result<T, String>,
) -> Result<T, Error> {
    let (result, interrupted) = crate::executor::observe_cancellation(work);
    result.map_err(|_| if interrupted { CANCEL } else { failure }.into())
}

fn copy_digest(
    input: impl io::Read,
    output: impl io::Write,
    stop: impl Fn() -> bool,
    failure: &'static str,
) -> Result<String, Error> {
    checked_step(failure, || {
        path_seal::stream_digest(input, output, || crate::executor::observe_stop(stop()))
    })
}

#[cfg(test)]
pub(crate) fn save(
    dest: &Destination,
    sources: &[Source],
    excluded: &[PathBuf],
    verify: impl Fn() -> Result<(), Error>,
    stop: impl Fn() -> bool,
) -> Report {
    save_checked(dest, sources, excluded, verify, || Ok(()), stop)
}

pub(crate) fn save_checked(
    dest: &Destination,
    sources: &[Source],
    excluded: &[PathBuf],
    verify: impl Fn() -> Result<(), Error>,
    expires: impl Fn() -> Result<(), Error>,
    stop: impl Fn() -> bool,
) -> Report {
    let mut report = Report {
        folder: dest.path.to_string_lossy().into_owned(),
        items: sources
            .iter()
            .map(|src| Item {
                name: src.name.clone(),
                state: State::Skipped,
                reason: None,
            })
            .collect(),
    };
    let mut kept = Vec::new();
    for (src, item) in sources.iter().zip(&mut report.items) {
        let mut published = false;
        let result = (|| -> Result<Source, Error> {
            if stop() {
                return Err(CANCEL.into());
            }
            preflight(dest, sources, excluded)?;
            verify()?;
            if stop() {
                return Err(CANCEL.into());
            }
            let (_chain, dir) = open_dir(&dest.path)?;
            dest.check(&dir, &kept, None)?;
            let source = src.open()?;
            let source_readers = access::readers(&source, &dest.sid, false)?;
            let target = dest.path.join(&src.name);
            let tmp = fsutil::atomic_tmp_path(&target);
            let temp_name = tmp.file_name().and_then(|s| s.to_str()).ok_or(FOLDER)?;
            if temp_name.eq_ignore_ascii_case(&src.name) {
                return Err(FOLDER.into());
            }
            // Opening the source and checking its readers can also block.
            // Observe cancellation at the first filesystem mutation.
            if stop() {
                return Err(CANCEL.into());
            }
            let mut file = publish::create_temporary_file(&dir, temp_name.as_ref(), READ_CONTROL.0)
                .map_err(|_| FOLDER)?;
            #[cfg(test)]
            probe::record(probe::CREATED, 1);
            let id = fsutil::object_identity(&file).map_err(|_| FOLDER)?;
            let validate_access = |file: &File| -> Result<(), Error> {
                plain(file)?;
                // The file ID does not cover its security descriptor. Retain
                // neither a new reader nor a grant revoked during the copy.
                let output = access::readers(file, &dest.sid, true)?;
                if !output.is_subset(&source_readers)
                    || !output.is_subset(&access::readers(&source, &dest.sid, false)?)
                {
                    return Err(PRIVATE.into());
                }
                Ok(())
            };
            validate_access(&file)?;
            publish::check_temporary_publication(&file).map_err(|_| UNSUPPORTED)?;
            #[cfg(test)]
            let sink = probe::Sink(&file);
            #[cfg(not(test))]
            let sink = &file;
            let digest = copy_digest(&source, sink, &stop, "copy:write")?;
            file.sync_all().map_err(|_| "copy:write")?;
            file.rewind().map_err(|_| "copy:write")?;
            if digest != src.digest
                || file.metadata().map_err(|_| CHANGED)?.len() != src.len
                || copy_digest(&file, io::sink(), &stop, CHANGED)? != src.digest
            {
                return Err(CHANGED.into());
            }
            plain(&source)?;
            validate_access(&file)?;
            let _current = src.open()?;
            preflight(dest, sources, excluded)?;
            // Re-authorization may perform slow inventory reads. After it
            // returns, recheck the live directory and grants on the held
            // objects. Only the short deadline and stop checks may follow.
            let authorize = |name: &str| -> Result<(), Error> {
                if stop() {
                    return Err(CANCEL.into());
                }
                verify()?;
                dest.check(&dir, &kept, Some(name))?;
                plain(&source)?;
                validate_access(&file)?;
                expires()?;
                if stop() {
                    return Err(CANCEL.into());
                }
                Ok(())
            };
            authorize(temp_name)?;
            publish::commit_file(&file, src.name.as_ref()).map_err(|_| FOLDER)?;
            #[cfg(test)]
            probe::record(probe::RENAMED, 1);
            // The renamed entry is still delete-on-close until this last step.
            authorize(&src.name)?;
            publish::keep_published_entry(&file).map_err(|_| UNSUPPORTED)?;
            published = true;
            #[cfg(test)]
            probe::record(probe::KEPT, 1);
            drop(file);
            let retained = Source {
                path: target,
                id,
                ..src.clone()
            };
            let reopened = retained.open()?;
            validate_access(&reopened)?;
            if path_seal::publication_reader_digest(&reopened).map_err(|_| CHANGED)? != src.digest {
                return Err(CHANGED.into());
            }
            Ok(retained)
        })();
        match result {
            Ok(file) => {
                kept.push(file);
                item.state = State::Saved;
            }
            Err(reason) => {
                item.state = if published {
                    State::Unverified
                } else if reason == CANCEL {
                    State::Skipped
                } else {
                    State::Failed
                };
                item.reason = Some(reason);
                break;
            }
        }
    }
    report
}

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

static OPERATIONS: Mutex<Vec<Operation>> = Mutex::new(Vec::new());
pub(crate) struct Operation {
    kind: &'static str,
    id: String,
    stop: Arc<AtomicBool>,
}

impl Operation {
    pub(crate) fn begin(kind: &'static str, id: &str) -> Result<CopyGuard, Error> {
        if id.is_empty() || id.len() > 64 || !id.is_ascii() {
            return Err(CHANGED.into());
        }
        let mut ops = OPERATIONS.lock().map_err(|_| CHANGED)?;
        if ops.iter().any(|op| op.kind == kind && op.id == id) || ops.len() >= 4 {
            return Err("copy:busy".into());
        }
        let stop = Arc::new(AtomicBool::new(false));
        ops.push(Operation {
            kind,
            id: id.into(),
            stop: stop.clone(),
        });
        Ok(CopyGuard(stop))
    }
}

pub(crate) struct CopyGuard(Arc<AtomicBool>);
impl CopyGuard {
    pub(crate) fn stopped(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
    pub(crate) fn locked<T>(&self, work: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
        let _lock = crate::executor::wait_for_cleanup_lock(|| self.stopped())?.ok_or(CANCEL)?;
        if self.stopped() {
            return Err(CANCEL.into());
        }
        crate::executor::with_operation_cancellation(self.0.clone(), work)
    }
}
impl Drop for CopyGuard {
    fn drop(&mut self) {
        if let Ok(mut ops) = OPERATIONS.lock() {
            ops.retain(|op| !Arc::ptr_eq(&op.stop, &self.0));
        }
    }
}

#[tauri::command]
pub(crate) fn cancel_copy(kind: String, operation_id: String) -> bool {
    let Ok(ops) = OPERATIONS.lock() else {
        return false;
    };
    let Some(op) = ops
        .iter()
        .find(|op| op.kind == kind && op.id == operation_id)
    else {
        return false;
    };
    op.stop.store(true, Ordering::Release);
    true
}
