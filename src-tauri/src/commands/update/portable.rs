//! Portable updates only publish the four verified distribution files.
//! Never unpack archive names as paths or modify a neighbor supplied by the user.
use crate::{fsutil, restore::publish};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
    sync::OnceLock,
};

const CURRENT: &str = env!("CARGO_PKG_VERSION");
const NAMES: [&str; 4] = [
    "LICENSE",
    "THIRD-PARTY-NOTICES.md",
    "PORTABLE.txt",
    "Remova.exe",
];
const LICENSE: &[u8] = include_bytes!("../../../../LICENSE");
const NOTICES: &[u8] = include_bytes!("../../../../THIRD-PARTY-NOTICES.md");
type Id = (u32, u64);
static RUNNING: OnceLock<Option<Id>> = OnceLock::new();

fn notice(version: &str) -> Vec<u8> {
    include_str!("../../../windows/PORTABLE.txt")
        .replace("\r\n", "\n")
        .replace("{version}", version)
        .into_bytes()
}
fn backup_name(name: &str) -> String {
    if name == "Remova.exe" {
        format!("Remova-{CURRENT}.previous.exe")
    } else {
        format!("{name}.{CURRENT}.previous")
    }
}
fn reject() -> io::Error {
    io::Error::other("portable distribution changed")
}
fn identity(exe: &Path) -> io::Result<Id> {
    let (_, pin) = fsutil::open_local_scan_leaf(exe, 0x81, 1)?;
    let meta = fsutil::pin_metadata(&pin)?;
    if !meta.is_file() || fsutil::is_reparse_metadata(&meta) || pin.file_link_count()? != 1 {
        return Err(reject());
    }
    pin.file_identity()
}
pub(crate) fn capture_image() {
    let _ = RUNNING.get_or_init(|| std::env::current_exe().ok().and_then(|p| identity(&p).ok()));
}
pub(super) fn recognized(exe: &Path) -> bool {
    RUNNING
        .get()
        .copied()
        .flatten()
        .is_some_and(|id| recognize(exe, id))
}
pub(super) fn install(bytes: &[u8], version: &str) -> io::Result<()> {
    let id = RUNNING.get().copied().flatten().ok_or_else(reject)?;
    replace(&std::env::current_exe()?, id, bytes, version)
}

fn archive(bytes: &[u8], version: &str) -> io::Result<Vec<Vec<u8>>> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
    if zip.len() != NAMES.len() {
        return Err(reject());
    }
    let mut data = Vec::new();
    for name in NAMES {
        let entry = zip.by_name(name)?;
        let limit = if name == "Remova.exe" {
            128 << 20
        } else {
            8 << 20
        };
        let size = entry.size();
        if entry.name_raw() != name.as_bytes()
            || !entry.is_file()
            || entry.encrypted()
            || size == 0
            || size > limit
        {
            return Err(reject());
        }
        let mut buffer = Vec::new();
        entry.take(size + 1).read_to_end(&mut buffer)?;
        if buffer.len() as u64 != size {
            return Err(reject());
        }
        if name == "PORTABLE.txt" && buffer != notice(version) {
            return Err(reject());
        }
        if name == "Remova.exe" && !buffer.starts_with(b"MZ") {
            return Err(reject());
        }
        data.push(buffer);
    }
    Ok(data)
}

fn check_scope(exe: &Path) -> io::Result<()> {
    if !exe
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("Remova.exe"))
    {
        return Err(reject());
    }
    for name in ["uninstall.exe", ".remova-install-channel"] {
        match std::fs::symlink_metadata(exe.with_file_name(name)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            _ => return Err(reject()),
        }
    }
    Ok(())
}

// Compare the installed documentation against this build, not against
// metadata from the incoming package. Never replace edited local files.
fn originals(parent: &fsutil::DirPin, id: Id, rename: bool) -> io::Result<Vec<File>> {
    let marker = notice(CURRENT);
    let mut files = Vec::new();
    for (name, expected) in NAMES.into_iter().zip([LICENSE, NOTICES, &marker, &[]]) {
        let pin = if rename {
            fsutil::pin_file_for_rename(parent, name)?
        } else {
            fsutil::open_local_child(parent, name.as_ref())?
        };
        if pin.file_link_count()? != 1 {
            return Err(reject());
        }
        let file = fsutil::clone_pinned_regular_file(&pin)?;
        if name == "Remova.exe" {
            if pin.file_identity()? != id {
                return Err(reject());
            }
        } else {
            let mut bytes = Vec::new();
            (&file)
                .take(expected.len() as u64 + 1)
                .read_to_end(&mut bytes)?;
            if bytes != expected {
                return Err(reject());
            }
        }
        files.push(file);
    }
    Ok(files)
}

fn recognize(exe: &Path, id: Id) -> bool {
    let check = || -> io::Result<()> {
        check_scope(exe)?;
        let pins = fsutil::pin_existing_parents(exe)?;
        originals(pins.last().ok_or_else(reject)?, id, false)?;
        Ok(())
    };
    check().is_ok()
}

fn replace(exe: &Path, id: Id, bytes: &[u8], version: &str) -> io::Result<()> {
    let payload = archive(bytes, version)?;
    let pins = fsutil::pin_existing_parents(exe)?;
    let parent = pins.last().ok_or_else(reject)?;
    check_scope(exe)?;
    let original = originals(parent, id, true)?;
    let mut staged = Vec::new();
    for (i, bytes) in payload.into_iter().enumerate() {
        let tmp = format!(".remova-{}-{i}.tmp", std::process::id());
        let mut file = publish::create_temporary_file(parent, tmp.as_ref(), 0)?;
        publish::check_temporary_publication(&file)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        staged.push(file);
    }
    check_scope(exe)?;
    let mut moved = 0;
    let mut kept = 0;
    let result = (|| {
        // All moves use pinned handles and refuse collisions. Publish
        // Remova.exe last so a partial distribution cannot be launched.
        for (index, name) in NAMES.iter().enumerate() {
            publish::commit_file(&original[index], backup_name(name).as_ref())?;
            moved += 1;
            publish::commit_file(&staged[index], name.as_ref())?;
        }
        for file in &staged {
            publish::keep_published_entry(file)?;
            kept += 1;
        }
        Ok(())
    })();
    if result.is_err() {
        // Unkept files are still delete-on-close. Restore only names moved by
        // this operation, never replacing a name another process took.
        for file in staged.iter().take(kept) {
            let _ = publish::check_temporary_publication(file);
        }
        drop(staged);
        let mut incomplete = false;
        for index in (0..moved).rev() {
            incomplete |= publish::commit_file(&original[index], NAMES[index].as_ref()).is_err();
        }
        if incomplete {
            return Err(io::Error::other("previous files retained"));
        }
    }
    result
}

#[cfg(test)]
mod tests;
