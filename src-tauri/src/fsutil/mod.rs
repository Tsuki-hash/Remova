//! Shared filesystem helpers (dedupe backup/restore copy).

use std::path::{Path, PathBuf};

mod references;
pub(crate) use references::References;

pub(crate) fn check_record_size(size: usize, limit: usize) -> std::io::Result<()> {
    if size > limit {
        return Err(std::io::Error::new(
            std::io::ErrorKind::FileTooLarge,
            "record exceeds size limit",
        ));
    }
    Ok(())
}

/// Check the open handle, then cap the read even if the file grows. Never
/// parse a valid prefix while ignoring additional bytes. Records may contain
/// credentials, so clear the buffer on every return path.
pub(crate) fn read_record(
    file: std::fs::File,
    limit: usize,
) -> std::io::Result<zeroize::Zeroizing<Vec<u8>>> {
    use std::io::Read;
    let size = usize::try_from(file.metadata()?.len()).unwrap_or(usize::MAX);
    check_record_size(size, limit)?;
    let mut bytes = zeroize::Zeroizing::new(Vec::with_capacity(size.saturating_add(1)));
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    check_record_size(bytes.len(), limit)?;
    Ok(bytes)
}

#[cfg(windows)]
mod streams;
#[cfg(windows)]
pub(crate) use streams::reject_named_data_streams;

#[cfg(windows)]
mod cleanup_snapshot;
#[cfg(windows)]
pub(crate) use cleanup_snapshot::{
    object_identity, remove_empty_backup_session, remove_empty_backup_session_checked,
    remove_verified_backup_session, CleanupTreeIdentity,
};

#[cfg(not(windows))]
pub(crate) fn remove_empty_backup_session(_: &Path) -> std::io::Result<()> {
    Err(std::io::Error::other(
        "backup session removal requires Windows",
    ))
}

#[cfg(not(windows))]
pub(crate) fn remove_empty_backup_session_checked(
    _: &Path,
    _: impl FnOnce(&DirPin) -> std::io::Result<()>,
) -> std::io::Result<()> {
    Err(std::io::Error::other(
        "backup session removal requires Windows",
    ))
}

#[cfg(not(windows))]
pub(crate) fn remove_verified_backup_session(
    _: &Path,
    _: impl FnOnce(&DirPin) -> Result<(), String>,
) -> Result<(), String> {
    Err("backup session removal requires Windows".into())
}

/// Whether already-loaded metadata describes a reparse point. Callers that just
/// stat'ed the entry must use this instead of a second `is_reparse_point` call.
pub fn is_reparse_metadata(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_REPARSE_POINT = 0x400 — covers junctions, not just symlinks.
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

/// A hard link lets an unprivileged user point a user-writable path at a
/// protected file; an elevated writer must refuse it instead of appending.
pub fn has_multiple_links(p: &Path) -> bool {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::Storage::FileSystem::{
            CreateFileW, GetFileInformationByHandle, FILE_FLAGS_AND_ATTRIBUTES,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_MODE,
            FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        };
        let Some(path_str) = p.to_str() else {
            // A path we cannot spell is not one we will write through.
            return true;
        };
        // A file that does not exist yet has no link to hijack; the first
        // append is allowed to create it. Existing files fail closed below.
        if !p.exists() {
            return false;
        }
        unsafe {
            let wide = wide_path_for_create_file(path_str);
            let Ok(handle) = CreateFileW(
                PCWSTR(wide.as_ptr()),
                0,
                FILE_SHARE_MODE(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0),
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(
                    FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0,
                ),
                None,
            ) else {
                // Cannot prove single-link ownership: refuse the write.
                return true;
            };
            let mut info = std::mem::zeroed();
            let ok = GetFileInformationByHandle(handle, &mut info).is_ok();
            let _ = CloseHandle(handle);
            !ok || info.nNumberOfLinks > 1
        }
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::symlink_metadata(p)
            .map(|m| m.nlink() > 1)
            .unwrap_or(true)
    }
}

/// Refuse to create or write through a path whose existing ancestors include a
/// reparse point. Shared ProgramData directories can be pre-planted by a local
/// user; an elevated writer must not follow that junction into another tree.
pub fn ensure_no_reparse_ancestors(p: &Path) -> std::io::Result<()> {
    for ancestor in p.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        match std::fs::symlink_metadata(ancestor) {
            Ok(meta) if is_reparse_metadata(&meta) => {
                return Err(std::io::Error::other(format!(
                    "reparse point in path ancestors: {}",
                    ancestor.display()
                )));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Resolve each component relative to the preceding verified directory handle.
/// Sharing pins alone do NOT prevent FILE_WRITE_ATTRIBUTES from converting an
/// empty directory to a junction. Never reuse these pins to authorize path IO.
pub fn pin_local_scan_path(path: &Path) -> std::io::Result<Vec<DirPin>> {
    validate_local_scan_path(path)?;
    let mut pins = Vec::new();
    for component in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let pin = if let Some(parent) = pins.last() {
            open_relative(
                parent,
                component
                    .file_name()
                    .ok_or_else(|| std::io::Error::other("invalid component"))?,
                0x81,
                false,
            )?
        } else {
            pin_scan_component(component)?
        };
        pins.push(pin);
    }
    Ok(pins)
}

pub(crate) fn local_directory_id(path: &Path) -> std::io::Result<(u32, u64)> {
    #[cfg(windows)]
    {
        let pins = pin_local_scan_path(path)?;
        let pin = pins
            .last()
            .ok_or_else(|| std::io::Error::other("empty path"))?;
        if !pin_metadata(pin)?.is_dir() {
            return Err(std::io::Error::other("expected a directory"));
        }
        pin.file_identity()
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err(std::io::Error::other("directory identity requires Windows"))
    }
}

#[cfg(windows)]
pub(crate) fn pin_metadata(pin: &DirPin) -> std::io::Result<std::fs::Metadata> {
    use std::os::windows::io::FromRawHandle;
    let file = std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_handle(pin.handle.0) });
    file.metadata()
}
#[cfg(not(windows))]
fn pin_metadata(_: &DirPin) -> std::io::Result<std::fs::Metadata> {
    Err(std::io::Error::other(
        "handle-relative scanning requires Windows",
    ))
}

/// One name only, no traversal. OBJ_DONT_REPARSE prevents native name resolution
/// from reparsing; OPEN_REPARSE_POINT opens the final link object, not its target.
fn open_relative(
    parent: &DirPin,
    name: &std::ffi::OsStr,
    access: u32,
    allow_reparse: bool,
) -> std::io::Result<DirPin> {
    open_relative_with_share(parent, name, access, 1, allow_reparse)
}

fn open_relative_with_share(
    parent: &DirPin,
    name: &std::ffi::OsStr,
    access: u32,
    share: u32,
    allow_reparse: bool,
) -> std::io::Result<DirPin> {
    relative_child(parent, name, access, share, allow_reparse, false)
}

fn relative_child(
    parent: &DirPin,
    name: &std::ffi::OsStr,
    access: u32,
    share: u32,
    allow_reparse: bool,
    create_directory: bool,
) -> std::io::Result<DirPin> {
    nt_relative(
        parent,
        name,
        RelativeMode::Child {
            access,
            share,
            allow_reparse,
            create_directory,
        },
    )
}

enum RelativeMode {
    Child {
        access: u32,
        share: u32,
        allow_reparse: bool,
        create_directory: bool,
    },
    // An unreadable parent can still grant traverse access to a descendant.
    // NT must reject any intermediate reparse, and return only the link itself
    // at the leaf. No write, create or delete access is available in this mode.
    Ownership,
}

fn nt_relative(
    parent: &DirPin,
    name: &std::ffi::OsStr,
    mode: RelativeMode,
) -> std::io::Result<DirPin> {
    let (access, share, allow_reparse, create_directory, suffix) = match mode {
        RelativeMode::Child {
            access,
            share,
            allow_reparse,
            create_directory,
        } => (access, share, allow_reparse, create_directory, false),
        RelativeMode::Ownership => (0x80, 7, true, false, true),
    };
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::core::PWSTR;
        use windows::Wdk::Foundation::OBJECT_ATTRIBUTES;
        use windows::Wdk::Storage::FileSystem::{
            NtCreateFile, FILE_CREATE, FILE_DIRECTORY_FILE, FILE_OPEN, NTCREATEFILE_CREATE_OPTIONS,
        };
        use windows::Win32::Foundation::{HANDLE, UNICODE_STRING};
        use windows::Win32::Storage::FileSystem::{
            FILE_ACCESS_RIGHTS, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_MODE,
        };
        let mut wide: Vec<u16> = name.encode_wide().collect();
        let invalid = |part: &[u16]| {
            part.is_empty()
                || part.len() > 255
                || part.iter().any(|c| matches!(*c, 0 | 47 | 92 | 58))
                || part == [46]
                || part == [46, 46]
        };
        if wide.len() > (u16::MAX as usize) / 2
            || if suffix {
                wide.split(|c| *c == 92).any(invalid)
            } else {
                invalid(&wide)
            }
        {
            return Err(std::io::Error::other("invalid relative name"));
        }
        let unicode = UNICODE_STRING {
            Length: (wide.len() * 2) as u16,
            MaximumLength: (wide.len() * 2) as u16,
            Buffer: PWSTR(wide.as_mut_ptr()),
        };
        let attributes = OBJECT_ATTRIBUTES {
            Length: std::mem::size_of::<OBJECT_ATTRIBUTES>() as u32,
            RootDirectory: parent.handle,
            ObjectName: &unicode,
            Attributes: 0x40 | 0x1000,
            ..Default::default()
        };
        let mut handle = HANDLE::default();
        let mut status = windows::Win32::System::IO::IO_STATUS_BLOCK::default();
        let result = unsafe {
            NtCreateFile(
                &mut handle,
                FILE_ACCESS_RIGHTS(access | 0x0010_0000),
                &attributes,
                &mut status,
                None,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                FILE_SHARE_MODE(share),
                if create_directory {
                    FILE_CREATE
                } else {
                    FILE_OPEN
                },
                NTCREATEFILE_CREATE_OPTIONS(
                    0x0020_0000
                        | 0x20
                        | if create_directory {
                            FILE_DIRECTORY_FILE.0
                        } else {
                            0
                        },
                ),
                None,
                0,
            )
        };
        if result.0 < 0 {
            if result.0 as u32 == 0xc000_0043 {
                return Err(std::io::Error::from_raw_os_error(32));
            }
            let kind = match result.0 as u32 {
                0xc0000034 | 0xc000003a | 0xc000000f => std::io::ErrorKind::NotFound,
                0xc0000022 => std::io::ErrorKind::PermissionDenied,
                _ => std::io::ErrorKind::Other,
            };
            return Err(std::io::Error::new(
                kind,
                format!("relative open NTSTATUS {:08x}", result.0 as u32),
            ));
        }
        let pin = DirPin {
            handle,
            guard: None,
        };
        if !allow_reparse && is_reparse_metadata(&pin_metadata(&pin)?) {
            return Err(std::io::Error::other("relative open refuses reparse point"));
        }
        Ok(pin)
    }
    #[cfg(not(windows))]
    {
        let _ = (parent, name, access, share, allow_reparse, create_directory);
        Err(std::io::Error::other(
            "handle-relative scanning requires Windows",
        ))
    }
}

/// Read identities only, including when the delete pipeline already holds
/// an exclusive rename pin. Never use these handles to authorize a write.
pub(crate) fn path_id_chain(path: &Path) -> std::io::Result<Vec<(u32, u64)>> {
    IdentityWalk::default().read(path)
}

#[derive(PartialEq)]
pub(crate) struct OwnershipReference {
    // Normalized comparison keys only. Never used to open or delete a file.
    pub(crate) location_keys: Vec<String>,
    pub(crate) ids: Vec<(u32, u64)>,
    pub(crate) denied: Vec<PathBuf>,
    pub(crate) leaf_known: bool,
}

/// A reference is evidence against deletion. Never give a caller an alternative
/// path to delete or a write handle. Each substituted path must be local.
pub(crate) fn linked_reference(path: &Path) -> std::io::Result<Option<OwnershipReference>> {
    read_ownership_reference(path, |_| false)
}

pub(super) fn read_ownership_reference(
    path: &Path,
    restricted: impl Fn(&Path) -> bool,
) -> std::io::Result<Option<OwnershipReference>> {
    let mut denied = Vec::new();
    let invalid = || std::io::Error::other("unverified ownership reference");
    let mut current = path.to_path_buf();
    let mut location_keys = Vec::new();
    let mut visited = std::collections::HashSet::new();
    'restart: for _ in 0..16 {
        validate_local_scan_path(&current)?;
        location_keys.push(path_key(&current).ok_or_else(invalid)?);
        let mut opened = Vec::new();
        let mut identities = Vec::new();
        let starting = current.clone();
        let mut parent_path: Option<&Path> = None;
        let mut leaf_known = false;
        for part in starting.ancestors().collect::<Vec<_>>().into_iter().rev() {
            let pin = match (opened.last(), parent_path) {
                (None, None) => pin_scan_component(part)?,
                (Some(parent), Some(base)) => {
                    let suffix = part.strip_prefix(base).map_err(|_| invalid())?;
                    let result = if restricted(part) {
                        Err(std::io::ErrorKind::PermissionDenied.into())
                    } else {
                        nt_relative(parent, suffix.as_os_str(), RelativeMode::Ownership)
                    };
                    match result {
                        Ok(pin) => pin,
                        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                            // Keep this whole subtree. Continue from the last pinned
                            // parent with OBJ_DONT_REPARSE, inspecting each suffix.
                            // An intervening link cannot be silently traversed.
                            denied.push(part.to_path_buf());
                            leaf_known = false;
                            continue;
                        }
                        Err(e)
                            if visited.is_empty() && e.kind() == std::io::ErrorKind::NotFound =>
                        {
                            if denied.is_empty() {
                                return Ok(None);
                            }
                            leaf_known = false;
                            break;
                        }
                        Err(e) => return Err(e),
                    }
                }
                _ => return Err(invalid()),
            };
            let id = pin.file_identity()?;
            if is_reparse_metadata(&pin_metadata(&pin)?) {
                if !visited.insert(id) {
                    return Err(invalid());
                }
                let (_, target) = read_reparse_target(pin.handle)?;
                if !target.is_absolute() {
                    return Err(invalid());
                }
                let rest = current.strip_prefix(part).map_err(|_| invalid())?;
                current = if rest.as_os_str().is_empty() {
                    target
                } else {
                    target.join(rest)
                };
                continue 'restart;
            }
            identities.push(id);
            opened.push(pin);
            parent_path = Some(part);
            leaf_known = true;
        }
        return Ok(Some(OwnershipReference {
            location_keys,
            ids: identities,
            denied,
            leaf_known,
        }));
    }
    Err(invalid())
}

/// Reuse the common ancestors of adjacent registrations during one read.
/// Only identities are retained after the read, never permissions or handles.
#[derive(Default)]
pub(crate) struct IdentityWalk {
    chain: Vec<(PathBuf, DirPin, (u32, u64))>,
}

impl IdentityWalk {
    pub(crate) fn read(&mut self, path: &Path) -> std::io::Result<Vec<(u32, u64)>> {
        self.read_observed(path, |_, _| {})
    }

    fn read_observed(
        &mut self,
        path: &Path,
        mut observe: impl FnMut((u32, u64), &DirPin),
    ) -> std::io::Result<Vec<(u32, u64)>> {
        validate_local_scan_path(path)?;
        while self
            .chain
            .last()
            .is_some_and(|(p, _, _)| !path.starts_with(p))
        {
            self.chain.pop();
        }
        let pieces = path.ancestors().collect::<Vec<_>>();
        for part in pieces.into_iter().rev().skip(self.chain.len()) {
            let pin = if let Some((_, parent, id)) = self.chain.last() {
                observe(*id, parent);
                let name = part
                    .file_name()
                    .ok_or_else(|| std::io::Error::other("missing name"))?;
                open_relative_with_share(parent, name, 0x80, 7, false)?
            } else {
                pin_scan_component(part)?
            };
            let id = pin.file_identity()?;
            self.chain.push((part.into(), pin, id));
        }
        Ok(self.chain.iter().map(|(_, _, id)| *id).collect())
    }
}

/// Hold the exact source through a non-replacing sibling rename.
pub(crate) fn pin_file_for_rename(parent: &DirPin, name: &str) -> std::io::Result<DirPin> {
    let pin = open_relative(parent, name.as_ref(), 0x10081, false)?;
    if !pin_metadata(&pin)?.is_file() {
        return Err(std::io::Error::other("expected a regular file"));
    }
    Ok(pin)
}

pub(crate) fn open_local_child(parent: &DirPin, name: &std::ffi::OsStr) -> std::io::Result<DirPin> {
    open_relative(parent, name, 0x81, false)
}

/// Inventory needs attributes and identity only for a leaf. Opening file
/// contents here can hydrate a placeholder or trigger a full content scan.
pub(crate) fn inspect_child(
    parent: &DirPin,
    name: &std::ffi::OsStr,
    directory: bool,
) -> std::io::Result<DirPin> {
    open_relative(parent, name, if directory { 0x81 } else { 0x80 }, false)
}

pub(crate) fn create_local_child_directory(
    parent: &DirPin,
    name: &std::ffi::OsStr,
) -> std::io::Result<DirPin> {
    if is_reparse_metadata(&pin_metadata(parent)?) {
        return Err(std::io::Error::other(
            "destination parent is a reparse point",
        ));
    }
    relative_child(parent, name, 0x81, 1, false, true)
}

#[cfg(windows)]
pub(crate) fn remove_created_empty_child(
    parent: &DirPin,
    name: &std::ffi::OsStr,
    expected: (u32, u64),
) -> std::io::Result<()> {
    use windows::Win32::Storage::FileSystem::{
        FileDispositionInfo, SetFileInformationByHandle, DELETE, FILE_DISPOSITION_INFO,
    };
    let child = open_relative(parent, name, 0x81 | DELETE.0, false)?;
    if !pin_metadata(&child)?.is_dir() || child.file_identity()? != expected {
        return Err(std::io::Error::other("created directory identity changed"));
    }
    let info = FILE_DISPOSITION_INFO {
        DeleteFile: true.into(),
    };
    // Windows refuses directory disposition when the directory is nonempty.
    unsafe {
        SetFileInformationByHandle(
            child.handle,
            FileDispositionInfo,
            std::ptr::from_ref(&info).cast(),
            std::mem::size_of_val(&info) as u32,
        )
    }
    .map_err(std::io::Error::other)
}

#[cfg(windows)]
pub(crate) fn open_local_scan_leaf(
    path: &Path,
    access: u32,
    share: u32,
) -> std::io::Result<(Vec<DirPin>, DirPin)> {
    validate_local_scan_path(path)?;
    let parents = pin_local_scan_path(
        path.parent()
            .ok_or_else(|| std::io::Error::other("no path parent"))?,
    )?;
    let pin = open_relative_with_share(
        parents
            .last()
            .ok_or_else(|| std::io::Error::other("empty handle chain"))?,
        path.file_name()
            .ok_or_else(|| std::io::Error::other("no path name"))?,
        access,
        share,
        true,
    )?;
    Ok((parents, pin))
}

pub(crate) fn scan_path_metadata(path: &Path) -> std::io::Result<std::fs::Metadata> {
    let pins = pin_local_scan_path(path)?;
    pin_metadata(
        pins.last()
            .ok_or_else(|| std::io::Error::other("empty handle chain"))?,
    )
}

pub fn local_scan_is_dir(path: &Path) -> bool {
    scan_path_metadata(path).is_ok_and(|md| md.is_dir())
}

/// Check the current link object without following it. Unrecognized link tags
/// have no readable destination but still count as reparse directories.
pub(crate) fn inspect_local_directory_link(path: &Path) -> std::io::Result<Option<PathBuf>> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;
        let (_parents, link) = open_local_scan_leaf(path, 0x81, 1)?;
        let metadata = pin_metadata(&link)?;
        if metadata.file_attributes() & FILE_ATTRIBUTE_DIRECTORY.0 == 0
            || !is_reparse_metadata(&metadata)
        {
            return Err(std::io::Error::other("directory link changed during scan"));
        }
        Ok(read_reparse_target(link.handle)
            .ok()
            .map(|(_, target)| target))
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err(std::io::Error::other("Windows handle required"))
    }
}

/// Read the kernel's substitute name from the already-open reparse object.
#[cfg(windows)]
pub(crate) fn read_reparse_target(
    handle: windows::Win32::Foundation::HANDLE,
) -> std::io::Result<(u32, PathBuf)> {
    let mut buffer = [0u8; 16384];
    let mut returned = 0;
    unsafe {
        windows::Win32::System::IO::DeviceIoControl(
            handle,
            0x900a8,
            None,
            0,
            Some(buffer.as_mut_ptr().cast()),
            buffer.len() as u32,
            Some(&mut returned),
            None,
        )
    }
    .map_err(std::io::Error::other)?;
    let invalid = || std::io::Error::other("invalid reparse data");
    let buffer = buffer.get(..returned as usize).ok_or_else(invalid)?;
    if buffer.len() < 12 {
        return Err(invalid());
    }
    let tag = u32::from_le_bytes(buffer[..4].try_into().unwrap());
    let start = match tag {
        0xa0000003 => 16,
        0xa000000c => 20,
        _ => return Err(std::io::Error::other("unknown reparse tag")),
    };
    let offset = u16::from_le_bytes(buffer[8..10].try_into().unwrap()) as usize;
    let len = u16::from_le_bytes(buffer[10..12].try_into().unwrap()) as usize;
    if !offset.is_multiple_of(2) || !len.is_multiple_of(2) {
        return Err(invalid());
    }
    let units: Vec<u16> = buffer
        .get(start + offset..start + offset + len)
        .ok_or_else(invalid)?
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes)
        .collect();
    let target = String::from_utf16(&units).map_err(std::io::Error::other)?;
    // Normalize only a local NT DOS prefix; UNC stays a rejected remote form.
    let target = if let Some(rest) = target.strip_prefix(r"\??\") {
        if let Some(unc) = rest.strip_prefix(r"UNC\") {
            format!(r"\\{unc}")
        } else {
            rest.to_owned()
        }
    } else {
        target
    };
    Ok((tag, target.into()))
}

pub(crate) fn validate_local_scan_path(path: &Path) -> std::io::Result<()> {
    let denied = || std::io::Error::other("scan requires an ordinary absolute local path");
    let raw = path.to_str().ok_or_else(denied)?;
    #[cfg(windows)]
    {
        let candidate = local_drive_candidate(raw).ok_or_else(denied)?;
        if raw.trim() != raw
            || raw.contains('"')
            || candidate[3..]
                .split('\\')
                .any(|s| s == "." || s == ".." || s.ends_with(['.', ' ']) || s.contains(':'))
        {
            return Err(denied());
        }
        // Deliberately bypass the drive/type and prefix caches used for UI hints.
        let root = to_wide(&candidate[..3]);
        let ty = unsafe {
            windows::Win32::Storage::FileSystem::GetDriveTypeW(windows::core::PCWSTR(root.as_ptr()))
        };
        if !matches!(ty, 2 | 3 | 5 | 6) {
            return Err(denied());
        }
    }
    #[cfg(not(windows))]
    if !path.is_absolute() || raw.contains("..") {
        return Err(denied());
    }
    Ok(())
}

fn pin_scan_component(path: &Path) -> std::io::Result<DirPin> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use std::os::windows::io::IntoRawHandle;
        let file = std::fs::OpenOptions::new()
            .access_mode(0x81) // READ_DATA/LIST_DIRECTORY + ATTRIBUTES: enforce WRITE sharing
            .share_mode(1) // No ordinary write/rename; attribute-only mutation is handled by relative IO
            .custom_flags(0x0220_0000) // BACKUP_SEMANTICS | OPEN_REPARSE_POINT
            .open(path)?;
        if is_reparse_metadata(&file.metadata()?) {
            return Err(std::io::Error::other("scan refuses reparse point"));
        }
        Ok(DirPin {
            handle: windows::Win32::Foundation::HANDLE(file.into_raw_handle()),
            guard: None,
        })
    }
    #[cfg(not(windows))]
    {
        let md = std::fs::symlink_metadata(path)?;
        if is_reparse_metadata(&md) {
            return Err(std::io::Error::other("scan refuses symlink"));
        }
        Ok(DirPin {})
    }
}

/// Compatibility predicate only. IO callers must retain `pin_local_scan_path`.
pub fn is_safe_local_scan_root(path: &Path) -> bool {
    pin_local_scan_path(path).is_ok()
}

const SCAN_TEXT_LIMIT: usize = 1_048_576;

pub fn read_local_scan_text(path: &Path) -> std::io::Result<String> {
    read_local_scan_text_with_limit(path, SCAN_TEXT_LIMIT)
}

pub(crate) fn read_local_scan_text_with_limit(
    path: &Path,
    limit: usize,
) -> std::io::Result<String> {
    let pins = pin_local_scan_path(path)?;
    read_pin_text(
        pins.last()
            .ok_or_else(|| std::io::Error::other("empty handle chain"))?,
        limit,
    )
}

/// Open an ordinary local file by its verified final handle, without reopening its path.
#[cfg(windows)]
pub(crate) fn open_local_regular_file(path: &Path) -> std::io::Result<std::fs::File> {
    let pins = retry_file_operation(false, || pin_local_scan_path(path))?;
    let pin = pins
        .last()
        .ok_or_else(|| std::io::Error::other("empty handle chain"))?;
    clone_pinned_regular_file(pin)
}

#[cfg(windows)]
pub(crate) fn clone_pinned_regular_file(pin: &DirPin) -> std::io::Result<std::fs::File> {
    use std::os::windows::io::FromRawHandle;
    if !pin_metadata(pin)?.is_file() {
        return Err(std::io::Error::other("not an ordinary local file"));
    }
    let file = std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_handle(pin.handle.0) });
    file.try_clone()
}

fn read_pin_text(pin: &DirPin, limit: usize) -> std::io::Result<String> {
    #[cfg(windows)]
    {
        use std::io::{Read, Seek, SeekFrom};
        use std::os::windows::io::FromRawHandle;
        let borrowed =
            std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_handle(pin.handle.0) });
        let mut source = borrowed.try_clone()?;
        source.seek(SeekFrom::Start(0))?;
        let mut text = String::new();
        source
            .take((limit as u64).saturating_add(1))
            .read_to_string(&mut text)?;
        if text.len() > limit {
            return Err(std::io::Error::other("text exceeds scan budget"));
        }
        Ok(text)
    }
    #[cfg(not(windows))]
    {
        let _ = (pin, limit);
        Err(std::io::Error::other("Windows handle required"))
    }
}

/// Enumerate the opened directory object, never its potentially redirected path.
fn relative_names(pin: &DirPin) -> std::io::Result<Vec<std::ffi::OsString>> {
    relative_names_with_limit(pin, 20_000)
}

#[cfg(windows)]
pub(crate) fn read_local_entry_names(
    path: &Path,
    limit: usize,
) -> std::io::Result<Vec<std::ffi::OsString>> {
    let pins = pin_local_scan_path(path)?;
    let pin = pins
        .last()
        .ok_or_else(|| std::io::Error::other("empty handle chain"))?;
    relative_names_with_limit(pin, limit)
}

fn relative_names_with_limit(
    pin: &DirPin,
    limit: usize,
) -> std::io::Result<Vec<std::ffi::OsString>> {
    relative_entries_with_limit(pin, limit, false, || false, |name, _| name).map(|(names, _)| names)
}

pub(crate) fn read_local_directory_entries(
    path: &Path,
    deadline: std::time::Instant,
) -> std::io::Result<DirectoryEntries> {
    let pins = pin_local_scan_path(path)?;
    let parent = pins
        .last()
        .ok_or_else(|| std::io::Error::other("empty handle chain"))?;
    relative_entries_with_limit(
        parent,
        20_000,
        false,
        || std::time::Instant::now() >= deadline,
        |name, attributes| (name, attributes),
    )
}

type DirectoryEntries = (Vec<(std::ffi::OsString, u32)>, bool);

#[cfg(windows)]
pub(crate) fn read_pinned_directory_entries(
    pin: &DirPin,
    limit: usize,
    stop: impl Fn() -> bool,
) -> std::io::Result<DirectoryEntries> {
    if is_reparse_metadata(&pin_metadata(pin)?) {
        return Err(std::io::Error::other("directory became a reparse point"));
    }
    relative_entries_with_limit(pin, limit, true, stop, |name, attributes| {
        (name, attributes)
    })
}

fn relative_entries_with_limit<T>(
    pin: &DirPin,
    limit: usize,
    keep_prefix: bool,
    stop: impl Fn() -> bool,
    entry_value: impl Fn(std::ffi::OsString, u32) -> T,
) -> std::io::Result<(Vec<T>, bool)> {
    relative_entries_while(pin, limit, keep_prefix, stop, |_| true, entry_value)
}

/// The prefix and the caller's byte allowance are reserved before any
/// recursive descent. A rejected name never enters the returned vector.
#[cfg(windows)]
pub(crate) fn read_meter_entries(
    pin: &DirPin,
    limit: usize,
    stop: impl Fn() -> bool,
    admit: impl FnMut(&std::ffi::OsStr) -> bool,
) -> std::io::Result<DirectoryEntries> {
    if is_reparse_metadata(&pin_metadata(pin)?) {
        return Err(std::io::Error::other("directory became a reparse point"));
    }
    relative_entries_while(pin, limit, true, stop, admit, |name, attr| (name, attr))
}

fn relative_entries_while<T>(
    pin: &DirPin,
    limit: usize,
    keep_prefix: bool,
    stop: impl Fn() -> bool,
    mut admit: impl FnMut(&std::ffi::OsStr) -> bool,
    entry_value: impl Fn(std::ffi::OsString, u32) -> T,
) -> std::io::Result<(Vec<T>, bool)> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        use windows::Win32::Storage::FileSystem::{
            FileIdBothDirectoryInfo, FileIdBothDirectoryRestartInfo, GetFileInformationByHandleEx,
            FILE_ID_BOTH_DIR_INFO,
        };
        let mut entries = Vec::new();
        let mut first = true;
        loop {
            if stop() {
                return Ok((entries, true));
            }
            let mut buffer = vec![0u64; 8192]; // native structures require 8-byte alignment
            let result = unsafe {
                GetFileInformationByHandleEx(
                    pin.handle,
                    if first {
                        FileIdBothDirectoryRestartInfo
                    } else {
                        FileIdBothDirectoryInfo
                    },
                    buffer.as_mut_ptr().cast(),
                    (buffer.len() * 8) as u32,
                )
            };
            first = false;
            if let Err(e) = result {
                if e.code().0 as u32 == 0x80070012 {
                    break;
                } // ERROR_NO_MORE_FILES
                return Err(std::io::Error::other(e.to_string()));
            }
            let mut offset = 0;
            loop {
                // FILE_ID_BOTH_DIR_INFO has a variable UTF-16 tail.
                let entry = unsafe {
                    &*(buffer
                        .as_ptr()
                        .cast::<u8>()
                        .add(offset)
                        .cast::<FILE_ID_BOTH_DIR_INFO>())
                };
                let len = entry.FileNameLength as usize / 2;
                let name_offset =
                    (&entry.FileName as *const _ as usize) - (buffer.as_ptr() as usize);
                if entry.FileNameLength % 2 != 0 || name_offset + len * 2 > buffer.len() * 8 {
                    return Err(std::io::Error::other("invalid directory record"));
                }
                let units = unsafe { std::slice::from_raw_parts(entry.FileName.as_ptr(), len) };
                let name = std::ffi::OsString::from_wide(units);
                if name != "." && name != ".." {
                    if stop() || (keep_prefix && entries.len() == limit) {
                        return Ok((entries, true));
                    }
                    if entries.len() == limit {
                        return Err(std::io::Error::other("directory budget exceeded"));
                    }
                    if !admit(&name) {
                        return Ok((entries, true));
                    }
                    entries.push(entry_value(name, entry.FileAttributes));
                }
                if entry.NextEntryOffset == 0 {
                    break;
                }
                let next = offset + entry.NextEntryOffset as usize;
                if next <= offset
                    || next + std::mem::size_of::<FILE_ID_BOTH_DIR_INFO>() > buffer.len() * 8
                {
                    return Err(std::io::Error::other("invalid directory offset"));
                }
                offset = next;
            }
        }
        Ok((entries, false))
    }
    #[cfg(not(windows))]
    {
        let _ = (pin, limit, keep_prefix, stop, admit, entry_value);
        Err(std::io::Error::other("Windows handle required"))
    }
}

pub struct LocalScanEntry {
    path: PathBuf,
    metadata: std::fs::Metadata,
    _pin: DirPin,
}
impl LocalScanEntry {
    pub fn path(&self) -> PathBuf {
        self.path.clone()
    }
    pub fn file_name(&self) -> std::ffi::OsString {
        self.path.file_name().unwrap().into()
    }
    pub fn file_type(&self) -> std::io::Result<std::fs::FileType> {
        Ok(self.metadata.file_type())
    }
    pub fn metadata(&self) -> std::io::Result<std::fs::Metadata> {
        Ok(self.metadata.clone())
    }
}
pub struct LocalScanDir {
    entries: std::vec::IntoIter<std::io::Result<LocalScanEntry>>,
    _pins: Vec<DirPin>,
}
impl Iterator for LocalScanDir {
    type Item = std::io::Result<LocalScanEntry>;
    fn next(&mut self) -> Option<Self::Item> {
        self.entries.next()
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.entries.size_hint()
    }
}
pub fn read_local_scan_dir(path: &Path) -> std::io::Result<LocalScanDir> {
    read_local_scan_dir_bounded(path, None).map(|(entries, _)| entries)
}

pub(crate) fn read_local_scan_dir_capped(
    path: &Path,
    limit: usize,
) -> std::io::Result<(LocalScanDir, bool)> {
    read_local_scan_dir_bounded(path, Some(limit))
}

fn read_local_scan_dir_bounded(
    path: &Path,
    limit: Option<usize>,
) -> std::io::Result<(LocalScanDir, bool)> {
    let pins = pin_local_scan_path(path)?;
    let parent = pins
        .last()
        .ok_or_else(|| std::io::Error::other("empty handle chain"))?;
    let (names, capped) = match limit {
        Some(limit) => relative_entries_with_limit(
            parent,
            limit,
            true,
            crate::scan_task::cancelled,
            |name, _| name,
        )?,
        None => (relative_names(parent)?, false),
    };
    let entries = names
        .into_iter()
        .map(|name| {
            let pin = open_relative(parent, &name, 0x81, true)?;
            let metadata = pin_metadata(&pin)?;
            Ok(LocalScanEntry {
                path: path.join(name),
                metadata,
                _pin: pin,
            })
        })
        .collect::<Vec<_>>()
        .into_iter();
    Ok((
        LocalScanDir {
            entries,
            _pins: pins,
        },
        capped,
    ))
}

/// Missing is only conclusive with held ordinary parents. An inaccessible or
/// redirected manifest is unknown, never evidence of an orphan package.
pub fn local_scan_file_exists(path: &Path) -> std::io::Result<bool> {
    match scan_path_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
        Ok(md) => Ok(md.is_file()),
    }
}

pub fn local_scan_exists(path: &Path) -> std::io::Result<bool> {
    match scan_path_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
        Ok(_) => Ok(true),
    }
}

/// Bounded CLI size estimate. Each descendant is pinned before any IO; unlike
/// a generic size walker this cannot enter a junction swapped in mid-scan.
#[cfg(test)]
pub fn local_scan_size(root: &Path) -> (i64, bool) {
    local_scan_size_with_budget(root, &mut 4999)
}

pub(crate) fn local_scan_size_with_budget(root: &Path, remaining: &mut usize) -> (i64, bool) {
    if *remaining == 0 || crate::scan_task::cancelled() {
        return (0, true);
    }
    let Ok(pins) = pin_local_scan_path(root) else {
        return (0, true);
    };
    let Some(root) = pins.last() else {
        return (0, true);
    };
    pinned_package_size(root, remaining)
}

pub(crate) fn pinned_package_size(root: &DirPin, remaining: &mut usize) -> (i64, bool) {
    let allowance = (*remaining).min(4999);
    let mut left = allowance;
    let result = pinned_scan_size_with_budget(root, &mut left, crate::scan_task::cancelled);
    *remaining -= allowance - left;
    result
}

pub(crate) fn pinned_scan_size(root: &DirPin) -> (i64, bool) {
    pinned_scan_size_with_budget(root, &mut 4999, crate::scan_task::cancelled)
}

fn pinned_scan_size_with_budget(
    root: &DirPin,
    remaining: &mut usize,
    stop: impl Fn() -> bool,
) -> (i64, bool) {
    fn walk_pin(
        pin: &DirPin,
        depth: usize,
        left: &mut usize,
        bytes: &mut u64,
        stop: &impl Fn() -> bool,
    ) -> bool {
        if stop() {
            return true;
        }
        let Ok(md) = pin_metadata(pin) else {
            return true;
        };
        if is_reparse_metadata(&md) {
            return true;
        }
        if md.is_file() {
            *bytes = bytes.saturating_add(md.len());
            return false;
        }
        if !md.is_dir() {
            return true;
        }
        let limit = if depth >= 8 { 0 } else { *left };
        let Ok((names, mut capped)) =
            relative_entries_with_limit(pin, limit, true, stop, |name, _| name)
        else {
            return true;
        };
        // Reserve enumerated siblings before descending: the budget is shared
        // even while the parent list remains alive on the stack.
        *left -= names.len();
        for name in names {
            if stop() {
                return true;
            }
            capped |= open_relative(pin, &name, 0x81, false)
                .map_or(true, |child| walk_pin(&child, depth + 1, left, bytes, stop));
        }
        capped
    }
    let mut bytes = 0;
    let capped = walk_pin(root, 0, remaining, &mut bytes, &stop);
    let kb = if capped {
        bytes / 1024
    } else {
        bytes.div_ceil(1024)
    };
    (kb.min(i64::MAX as u64) as i64, capped)
}

#[cfg(all(test, windows))]
#[test]
fn pinned_size_preserves_prefix_and_shares_budget() {
    let tmp = crate::test_support::TempDir::new("size-budget");
    let dir = tmp.subdir("sub");
    for path in [tmp.join("one"), dir.join("two"), dir.join("three")] {
        std::fs::write(path, [0; 1024]).unwrap();
    }
    let pins = pin_local_scan_path(tmp.path()).unwrap();
    let root = pins.last().unwrap();
    assert_eq!(
        pinned_scan_size_with_budget(root, &mut 3, || false),
        (2, true)
    );
    assert_eq!(
        pinned_scan_size_with_budget(root, &mut 4, || false),
        (3, false)
    );
    assert_eq!(
        pinned_scan_size_with_budget(root, &mut 5, || false),
        (3, false)
    );
    assert_eq!(
        pinned_scan_size_with_budget(root, &mut 5, || true),
        (0, true)
    );
}

#[cfg(all(test, windows))]
#[test]
#[ignore = "writes twenty thousand small files to a private temp directory"]
fn pinned_size_preserves_prefix_in_a_wide_directory() {
    let tmp = crate::test_support::TempDir::new("wide-size-budget");
    for count in 1..=20_001 {
        std::fs::write(tmp.join(format!("file-{count:05}")), [0; 1024]).unwrap();
        if matches!(count, 4_998 | 4_999 | 5_000 | 20_001) {
            let pins = pin_local_scan_path(tmp.path()).unwrap();
            let root = pins.last().unwrap();
            let (names, capped) =
                relative_entries_with_limit(root, 4_999, true, || false, |name, _| name).unwrap();
            assert_eq!(names.len(), count.min(4_999));
            assert_eq!(capped, count > 4_999);
            assert_eq!(
                pinned_scan_size(root),
                (count.min(4_999) as i64, count > 4_999)
            );
        }
    }
}

/// Windows reparse point (junction / mount / symlink). Never follow when copying.
pub fn is_reparse_point(p: &Path) -> bool {
    std::fs::symlink_metadata(p)
        .map(|m| is_reparse_metadata(&m))
        .unwrap_or(false)
}

/// Deterministic candidate order for directory scans.
///
/// `read_dir` order is filesystem-dependent, so any `take(n)` applied during
/// enumeration — or any result cap applied while pushing — silently drops a
/// different subset on different machines, and on the same machine across runs.
/// Callers collect everything first, order it here, then truncate.
pub fn order_candidates(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
    paths.sort_by_cached_key(|p| p.to_string_lossy().to_lowercase());
    paths.dedup();
    paths
}

/// Recursively copy a directory tree (files + dirs). Symlinks and other reparse points are skipped.
pub fn copy_dir(src: &Path, dest: &Path) -> std::io::Result<()> {
    copy_dir_before_file(src, dest, &mut |_| Ok(()))
}

/// Create one level at a time, holding every existing/created ancestor against
/// replacement. Never follow a junction planted above an output directory.
pub fn create_dirs_pinned(p: &Path) -> std::io::Result<Vec<DirPin>> {
    let mut pins = vec![];
    let ancestors: Vec<&Path> = p.ancestors().collect();
    let total = ancestors.len();
    // regression fix: a drive root has no parent to hold the next component, so the
    // "ancestors are non-empty by construction" argument does not apply to it —
    // never drop a marker into `C:\` when it is itself the target.
    let is_drive_root = !target_can_be_marked(p);
    for (index, ancestor) in ancestors.into_iter().rev().enumerate() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        if !ancestor.exists() {
            std::fs::create_dir(ancestor)?;
        }
        let mut pin = pin_dir_with_access(ancestor, 0x0081)?;
        // only the output directory itself is guarded even when it is
        // non-empty. Ancestors (including `C:\` and `%ProgramData%`) get a
        // marker only when they are actually empty — a marker left behind by a
        // crash must never land in a shared system directory.
        pin.guard_empty(index + 1 == total && !is_drive_root)?;
        pins.push(pin);
    }
    Ok(pins)
}

fn copy_dir_before_file(
    src: &Path,
    dest: &Path,
    before_file: &mut impl FnMut(&Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    // Per-level pin (same as the delete path): a child swapped for a junction
    // between the reparse check and this open is refused, not followed.
    let mut pin = pin_dir_with_access(src, 0x0081)?;
    #[cfg(windows)]
    pin.check_data_streams()?;
    pin.guard_empty(true)?;
    let _dest_pins = create_dirs_pinned(dest)?;
    for entry in std::fs::read_dir(src)? {
        if crate::executor::cleanup_cancelled() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "cleanup cancelled",
            ));
        }
        let entry = entry?;
        #[cfg(windows)]
        if pin
            .guard
            .as_ref()
            .is_some_and(|(name, _)| entry.file_name() == std::ffi::OsStr::new(name))
        {
            continue;
        }
        let path = entry.path();
        // junction/mount reparse: `file_type().is_symlink()` is false on Windows — must use attributes.
        if is_reparse_point(&path) {
            continue;
        }
        let ty = entry.file_type()?;
        let target = dest.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_before_file(&path, &target, before_file)?;
        } else if ty.is_file() {
            // the reparse check above is a path stat — a child
            // swapped for a link before `fs::copy` re-opens the path would be
            // followed. The dedicated primitive opens by non-following handle.
            before_file(&path)?;
            copy_file_no_reparse(&path, &target)?;
        }
    }
    Ok(())
}

/// Copy a single file; refuse reparse sources so `fs::copy` cannot follow a swapped junction.
/// Stream `reader` into a sibling tmp file, fsync, then atomically replace
/// `dest`. A mid-copy failure leaves any pre-existing `dest` bytes intact and
/// removes the tmp — never truncate-in-place.
fn copy_stream_atomic<R: std::io::Read>(
    reader: R,
    dest: &Path,
    verify_source: impl FnOnce(&R) -> std::io::Result<()>,
) -> std::io::Result<u64> {
    copy_checked_stream(reader, dest, || Ok(()), verify_source)
}

fn copy_checked_stream<R: std::io::Read>(
    mut reader: R,
    dest: &Path,
    mut check: impl FnMut() -> std::io::Result<()>,
    verify_source: impl FnOnce(&R) -> std::io::Result<()>,
) -> std::io::Result<u64> {
    // pid+nonce tmp: a fixed sibling name let a second Remova process (or a
    // concurrent restore in-process) truncate and interleave into the same
    // tmp file, tearing the restored/backed-up bytes.
    let (tmp, mut out) = create_atomic_tmp_with(|| atomic_tmp_path(dest))?;
    let result = (|| {
        use std::io::Write;
        let mut copied = 0u64;
        let mut chunk = [0u8; 64 * 1024];
        loop {
            if crate::executor::cleanup_cancelled() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "cleanup cancelled",
                ));
            }
            check()?;
            let n = match reader.read(&mut chunk) {
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                result => result?,
            };
            if n == 0 {
                break;
            }
            check()?;
            out.write_all(&chunk[..n])?;
            copied += n as u64;
        }
        out.sync_all()?;
        verify_source(&reader)?;
        check()?;
        if crate::executor::cleanup_cancelled() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "cleanup cancelled",
            ));
        }
        drop(out);
        rename_with_retry(&tmp, dest)?;
        Ok(copied)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

pub fn copy_file_no_reparse(src: &Path, dest: &Path) -> std::io::Result<u64> {
    if crate::executor::cleanup_cancelled() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "cleanup cancelled",
        ));
    }
    if is_reparse_point(src) {
        return Err(std::io::Error::other("refusing to copy reparse point"));
    }
    // Read through a handle that never follows a link swapped in after the
    // check (streamed — no whole-file buffering).
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        let f = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(src)?;
        use std::os::windows::io::AsRawHandle;
        let mut source_info =
            windows::Win32::Storage::FileSystem::BY_HANDLE_FILE_INFORMATION::default();
        unsafe {
            windows::Win32::Storage::FileSystem::GetFileInformationByHandle(
                windows::Win32::Foundation::HANDLE(f.as_raw_handle()),
                &mut source_info,
            )
        }
        .map_err(|e| std::io::Error::other(e.to_string()))?;
        if source_info.dwFileAttributes & (0x400 | 0x10) != 0 {
            return Err(std::io::Error::other(
                "refusing reparse/directory copy source",
            ));
        }
        let parent = dest
            .parent()
            .ok_or_else(|| std::io::Error::other("missing copy parent"))?;
        let _parent_pins = create_dirs_pinned(parent)?;
        if is_reparse_point(dest) {
            return Err(std::io::Error::other(
                "refusing reparse/directory copy destination",
            ));
        }
        reject_named_data_streams(&f)?;
        copy_stream_atomic(f, dest, reject_named_data_streams)
    }
    #[cfg(not(windows))]
    {
        copy_stream_atomic(std::fs::File::open(src)?, dest, |_| Ok(()))
    }
}

/// a handle that pins a directory (or file) while it is being
/// cleared. Opened with FILE_FLAG_OPEN_REPARSE_POINT — a swapped-in junction
/// is opened as the link itself, never its target — and a share mode WITHOUT
/// FILE_SHARE_DELETE, so the path cannot be renamed away while pinned: the
/// object verified below is exactly the object that will be removed.
pub struct DirPin {
    #[cfg(windows)]
    handle: windows::Win32::Foundation::HANDLE,
    #[cfg(windows)]
    guard: Option<(String, std::fs::File)>,
}

impl DirPin {
    #[cfg(windows)]
    pub(crate) fn object_id(&self) -> std::io::Result<String> {
        use windows::Win32::Storage::FileSystem::{
            FileIdInfo, GetFileInformationByHandleEx, FILE_ID_INFO,
        };
        let mut info = FILE_ID_INFO::default();
        unsafe {
            GetFileInformationByHandleEx(
                self.handle,
                FileIdInfo,
                std::ptr::from_mut(&mut info).cast(),
                std::mem::size_of_val(&info) as u32,
            )
        }
        .map_err(std::io::Error::other)?;
        let id = u128::from_le_bytes(info.FileId.Identifier);
        if id == 0 {
            return Err(std::io::Error::other(
                "volume did not report a file identity",
            ));
        }
        Ok(format!("{:016x}:{id:032x}", info.VolumeSerialNumber))
    }

    #[cfg(windows)]
    fn file_information(
        &self,
    ) -> std::io::Result<windows::Win32::Storage::FileSystem::BY_HANDLE_FILE_INFORMATION> {
        use windows::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe { GetFileInformationByHandle(self.handle, &mut info) }
            .map_err(std::io::Error::other)?;
        Ok(info)
    }

    /// Return the original leaf spelling while retaining the caller's parent.
    /// The returned path is for review only, never an alternate write target.
    #[cfg(windows)]
    pub(crate) fn original_spelling(&self, requested: &Path) -> std::io::Result<Option<PathBuf>> {
        let full = normalized_handle_path(self.handle)?;
        let leaf = Path::new(&full)
            .file_name()
            .ok_or_else(|| std::io::Error::other("missing directory name"))?;
        let typed = requested
            .file_name()
            .ok_or_else(|| std::io::Error::other("missing entry name"))?;
        if leaf == typed
            || leaf.to_string_lossy().to_lowercase() == typed.to_string_lossy().to_lowercase()
        {
            return Ok(None);
        }
        Ok(Some(requested.with_file_name(leaf)))
    }

    #[cfg(windows)]
    pub(crate) fn file_link_count(&self) -> std::io::Result<u32> {
        Ok(self.file_information()?.nNumberOfLinks)
    }

    #[cfg(windows)]
    pub(crate) fn file_identity(&self) -> std::io::Result<(u32, u64)> {
        let info = self.file_information()?;
        let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
        if index == 0 {
            return Err(std::io::Error::other(
                "volume did not report a file identity",
            ));
        }
        Ok((info.dwVolumeSerialNumber, index))
    }

    #[cfg(windows)]
    pub(crate) fn check_data_streams(&self) -> std::io::Result<()> {
        streams::check(self.handle)
    }

    #[cfg(windows)]
    pub(crate) fn read_scan_text(&self) -> std::io::Result<String> {
        read_pin_text(self, SCAN_TEXT_LIMIT)
    }

    /// Exact temporary entry held open by this pin, if one was created.
    pub(crate) fn guard_name(&self) -> Option<&std::ffi::OsStr> {
        #[cfg(windows)]
        return self
            .guard
            .as_ref()
            .map(|(name, _)| std::ffi::OsStr::new(name));
        #[cfg(not(windows))]
        None
    }

    fn guard_empty(&mut self, mark_even_if_non_empty: bool) -> std::io::Result<()> {
        #[cfg(windows)]
        {
            self.guard = guard_empty_directory(self.handle, mark_even_if_non_empty)?;
        }
        Ok(())
    }
}

/// A marker name that is unique per attempt and always short.
/// The name combines the process ID, timestamp and attempt number.
#[cfg(windows)]
fn guard_marker_name(attempt: u32) -> String {
    format!(
        ".remova-guard-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
            + attempt as u128
    )
}

/// Raw NtCreateFile errors carry an NTSTATUS-derived HRESULT (`0xD0000022`
/// for ACCESS_DENIED), not the Win32 `0x80070005` that `GetLastError` would
/// return. Accept both so the fallback is reachable and its intent clear.
#[cfg(windows)]
fn is_access_denied_error(error: &windows::core::Error) -> bool {
    matches!(error.code().0 as u32, 0x8007_0005 | 0xD000_0022)
}

/// An empty directory can be changed into a junction even while a handle pins
/// its name. Create an exclusive delete-on-close marker through that verified
/// handle, so the directory cannot become empty under us. Never resolve its
/// pathname a second time.
///
/// `mark_even_if_non_empty`: the directory may be emptied by this operation, so
/// mark it even when it is currently non-empty. Ancestors pass `false` and get
/// no marker, so a shared system directory like `C:\` or `%ProgramData%` is
/// never written to.
#[cfg(windows)]
pub(crate) fn guard_empty_directory(
    handle: windows::Win32::Foundation::HANDLE,
    mark_even_if_non_empty: bool,
) -> std::io::Result<Option<(String, std::fs::File)>> {
    use std::os::windows::io::FromRawHandle;
    use windows::core::PWSTR;
    use windows::Wdk::Foundation::OBJECT_ATTRIBUTES;
    use windows::Wdk::Storage::FileSystem::{
        NtCreateFile, FILE_CREATE, FILE_DELETE_ON_CLOSE, FILE_NON_DIRECTORY_FILE,
        FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT, NTCREATEFILE_CREATE_OPTIONS,
    };
    use windows::Win32::Foundation::{HANDLE, UNICODE_STRING};
    use windows::Win32::Storage::FileSystem::*;
    use windows::Win32::System::IO::IO_STATUS_BLOCK;
    // only the operation's own target is marked. Ancestors are non-empty
    // by construction (they hold the next path component), and writing a marker
    // into `C:\` or `%ProgramData%` just to learn they are non-empty would need
    // list access the pin does not have.
    if !mark_even_if_non_empty {
        return Ok(None);
    }
    // regression fix: the marker name carries a nanosecond stamp, but two threads can
    // still stamp in the same tick; a name collision is worth one retry with a
    // fresh stamp rather than failing the whole operation.
    for attempt in 0..3u32 {
        let name = guard_marker_name(attempt);
        let mut wide: Vec<u16> = name.encode_utf16().collect();
        let unicode = UNICODE_STRING {
            Length: (wide.len() * 2) as u16,
            MaximumLength: (wide.len() * 2) as u16,
            Buffer: PWSTR(wide.as_mut_ptr()),
        };
        let attributes = OBJECT_ATTRIBUTES {
            Length: std::mem::size_of::<OBJECT_ATTRIBUTES>() as u32,
            RootDirectory: handle,
            ObjectName: &unicode,
            Attributes: 0x40 | 0x1000,
            ..Default::default()
        };
        let mut marker = HANDLE::default();
        let mut status = IO_STATUS_BLOCK::default();
        let marker_result = unsafe {
            NtCreateFile(
                &mut marker,
                FILE_ACCESS_RIGHTS(0x0011_0082),
                &attributes,
                &mut status,
                None,
                FILE_FLAGS_AND_ATTRIBUTES(0x102),
                FILE_SHARE_MODE(0),
                FILE_CREATE,
                NTCREATEFILE_CREATE_OPTIONS(
                    FILE_DELETE_ON_CLOSE.0
                        | FILE_NON_DIRECTORY_FILE.0
                        | FILE_OPEN_REPARSE_POINT.0
                        | FILE_SYNCHRONOUS_IO_NONALERT.0,
                ),
                None,
                0,
            )
            .ok()
        };
        match marker_result {
            Ok(()) => {
                return Ok(Some((name, unsafe {
                    std::fs::File::from_raw_handle(marker.0)
                })))
            }
            // This process cannot create the marker, which usually means the
            // directory's ACL denies it. That does not strictly prove a swap is
            // impossible (a creator-owner ACL could allow another process to
            // empty and convert the target), but refusing here would break
            // backups into protected roots; the name pin remains the backstop.
            Err(e) if is_access_denied_error(&e) => return Ok(None),
            Err(_) if attempt + 1 < 3 => continue,
            Err(e) => return Err(std::io::Error::other(e.to_string())),
        }
    }
    unreachable!("the retry loop always returns")
}

impl Drop for DirPin {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.handle);
        }
    }
}

#[cfg(windows)]
impl std::os::windows::io::AsRawHandle for DirPin {
    fn as_raw_handle(&self) -> std::os::windows::io::RawHandle {
        self.handle.0
    }
}

/// Reserve deletion and security inspection together; active staging pins refuse this open.
#[cfg(windows)]
pub(crate) fn pin_private_delete(p: &Path) -> std::io::Result<DirPin> {
    pin_dir_with_access(p, 0x0003_0081)
}

/// Open `p` and verify it is not a reparse point — by handle, not by path.
pub fn pin_dir_no_reparse(p: &Path) -> std::io::Result<DirPin> {
    pin_dir_with_access(p, 0x0001_0080)
}

/// Validate a locked target with read access so denied DELETE sharing is enforced.
pub fn pin_target_readonly(p: &Path) -> std::io::Result<DirPin> {
    pin_dir_with_access(p, 0x0081)
}

fn pin_dir_with_access(p: &Path, desired_access: u32) -> std::io::Result<DirPin> {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::Storage::FileSystem::{
            CreateFileW, GetFileInformationByHandle, FILE_FLAGS_AND_ATTRIBUTES,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_MODE,
            FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        };
        // DELETE (0x00010000) is not exported by this windows crate build (same
        // as regops); FILE_READ_ATTRIBUTES (0x0080) for the by-handle check.
        // lossy conversion would pin a U+FFFD-replaced path — fail closed.
        let Some(path_str) = p.to_str() else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "path contains unpaired surrogates",
            ));
        };
        unsafe {
            let wide = wide_path_for_create_file(path_str);
            // Denying DELETE sharing prevents later rename/delete opens.
            let handle = CreateFileW(
                PCWSTR(wide.as_ptr()),
                desired_access,
                FILE_SHARE_MODE(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0),
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(
                    FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0,
                ),
                None,
            )
            .map_err(|e| std::io::Error::other(e.to_string()))?;
            let mut info = std::mem::zeroed();
            if GetFileInformationByHandle(handle, &mut info).is_err()
                || info.dwFileAttributes & 0x400 != 0
            {
                let _ = CloseHandle(handle);
                return Err(std::io::Error::other(
                    "refusing to delete through reparse point",
                ));
            }
            Ok(DirPin {
                handle,
                guard: None,
            })
        }
    }
    #[cfg(not(windows))]
    {
        let _ = desired_access;
        if is_reparse_point(p) {
            return Err(std::io::Error::other(
                "refusing to delete through reparse point",
            ));
        }
        Ok(DirPin {})
    }
}

/// A path can carry a guard marker only when it has a parent directory. Drive
/// roots and UNC share roots cannot be converted to a junction in place and
/// must never receive a marker; a pure unit test pins this.
fn target_can_be_marked(p: &Path) -> bool {
    p.parent().is_some()
}

/// A NUL-terminated UTF-16 path for a raw `CreateFileW`.
///
/// Raw Win32 calls do not get std's automatic `\\?\` conversion, so a
/// destination whose absolute length passes MAX_PATH failed even when every
/// component was valid. Short paths keep their ordinary form; long
/// absolute paths are promoted to an extended-length form. Relative paths are
/// left alone — they cannot be made verbatim without changing their meaning.
#[cfg(windows)]
fn wide_path_for_create_file(raw: &str) -> Vec<u16> {
    let path = raw.replace('/', "\\");
    let long = path.encode_utf16().count() >= 240;
    let promoted = if !long || path.starts_with(r"\\?\") {
        path
    } else if let Some(rest) = path.strip_prefix(r"\\") {
        format!(r"\\?\UNC\{rest}")
    } else if path.as_bytes().get(1) == Some(&b':') {
        format!(r"\\?\{path}")
    } else {
        path
    };
    promoted.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A NUL-terminated UTF-16 path for a raw Win32 security call.
///
/// Like [`wide_path_for_create_file`], the path is promoted to an
/// extended-length form once it approaches MAX_PATH: `SetFileSecurityW` has the
/// same limit and otherwise fails with a bogus "invalid name" error (123) on a
/// deep backup tree that every component of which is valid.
#[cfg(windows)]
pub fn wide_path_for_security(path: &Path) -> Vec<u16> {
    let raw = path.to_string_lossy();
    let promoted = raw.replace('/', "\\");
    let long = promoted.encode_utf16().count() >= 240;
    let promoted = if !long || promoted.starts_with(r"\\?\") {
        promoted
    } else if let Some(rest) = promoted.strip_prefix(r"\\") {
        format!(r"\\?\UNC\{rest}")
    } else if promoted.as_bytes().get(1) == Some(&b':') {
        format!(r"\\?\{promoted}")
    } else {
        promoted
    };
    promoted.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A pin on a directory plus its by-handle resolved final path. While held,
/// the pinned object cannot be renamed away (no FILE_SHARE_DELETE), and the
/// caller can re-run string gates against the *resolved* location instead of
/// the requested one (restore write-back hardening).
pub struct DirResolvedPin {
    #[cfg(windows)]
    handle: windows::Win32::Foundation::HANDLE,
    final_path: String,
}

impl DirResolvedPin {
    pub fn final_path(&self) -> &str {
        &self.final_path
    }
}

impl Drop for DirResolvedPin {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.handle);
        }
    }
}

/// Open `p` (following reparse chains, unlike [`pin_dir_no_reparse`]) and
/// return the held pin plus the resolved final path. The caller compares the
/// resolved path against the requested one: a mismatch means a junction or
/// symlink was in the chain and the write must not proceed.
pub fn pin_dir_resolved(p: &Path) -> std::io::Result<DirResolvedPin> {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::{
            CreateFileW, GetFileInformationByHandle, FILE_ATTRIBUTE_DIRECTORY,
            FILE_FLAGS_AND_ATTRIBUTES, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_MODE,
            FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        };
        const FILE_READ_ATTR: u32 = 0x0000_0081; // attributes + directory listing (sharing is enforced)
        let Some(path_str) = p.to_str() else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "path contains unpaired surrogates",
            ));
        };
        unsafe {
            let wide = wide_path_for_create_file(path_str);
            // No FILE_FLAG_OPEN_REPARSE_POINT: the handle must land on the
            // chain target so the final path exposes any planted junction.
            let handle = CreateFileW(
                PCWSTR(wide.as_ptr()),
                FILE_READ_ATTR,
                FILE_SHARE_MODE(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0),
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(FILE_FLAG_BACKUP_SEMANTICS.0),
                None,
            )
            .map_err(|e| std::io::Error::other(e.to_string()))?;
            let mut info = std::mem::zeroed();
            if GetFileInformationByHandle(handle, &mut info).is_err()
                || info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 == 0
            {
                let _ = windows::Win32::Foundation::CloseHandle(handle);
                return Err(std::io::Error::other("restore parent is not a directory"));
            }
            let final_path = match normalized_handle_path(handle) {
                Ok(path) => path,
                Err(error) => {
                    let _ = windows::Win32::Foundation::CloseHandle(handle);
                    return Err(error);
                }
            };
            Ok(DirResolvedPin { handle, final_path })
        }
    }
    #[cfg(not(windows))]
    {
        if is_reparse_point(p) {
            return Err(std::io::Error::other("refusing reparse restore parent"));
        }
        Ok(DirResolvedPin {
            final_path: p.to_string_lossy().into_owned(),
        })
    }
}

#[cfg(windows)]
fn normalized_handle_path(handle: windows::Win32::Foundation::HANDLE) -> std::io::Result<String> {
    use windows::Win32::Storage::FileSystem::{
        GetFinalPathNameByHandleW, GETFINALPATHNAMEBYHANDLE_FLAGS,
    };
    unsafe {
        // windows 0.58 binding: (HANDLE, &mut [u16], flags) — an empty
        // slice makes the API return the required length (incl. NUL).
        let need = GetFinalPathNameByHandleW(handle, &mut [], GETFINALPATHNAMEBYHANDLE_FLAGS(0));
        if need == 0 {
            return Err(std::io::Error::other("final path query failed"));
        }
        let mut buf = vec![0u16; need as usize];
        let written =
            GetFinalPathNameByHandleW(handle, &mut buf, GETFINALPATHNAMEBYHANDLE_FLAGS(0));
        if written == 0 || written as usize >= buf.len() {
            return Err(std::io::Error::other("final path query failed"));
        }
        buf.truncate(written as usize);
        while buf.last().copied() == Some(0) {
            buf.pop();
        }
        let raw = String::from_utf16_lossy(&buf);
        // `\\?\C:\...` → `C:\...`, `\\?\UNC\srv\share` → `\\srv\share`.
        let final_path = raw
            .strip_prefix(r"\\?\UNC\")
            .map(|rest| format!(r"\\{rest}"))
            .or_else(|| raw.strip_prefix(r"\\?\").map(str::to_string))
            .unwrap_or(raw);

        Ok(final_path)
    }
}

/// Only names compatible with an 8.3 component can be short aliases.
/// A literal tilde in an ordinary long name is not a wildcard.
pub(crate) fn possible_short_segment(part: &str) -> bool {
    if !part.contains('~') || part.contains(' ') {
        return false;
    }
    let (base, ext) = part.split_once('.').unwrap_or((part, ""));
    !base.is_empty()
        && base.encode_utf16().count() <= 8
        && !ext.contains('.')
        && ext.encode_utf16().count() <= 3
}

/// Resolve the longest verified prefix of a short path via local handles.
/// If an alias is missing, callers must treat the remaining components as
/// unverified. This result is never a filesystem operation target.
#[cfg(windows)]
pub(crate) struct ShortPathExpansion {
    pub spelling: String,
    pub uncertain_tail: usize,
}

#[cfg(windows)]
pub(crate) fn expand_short_prefix(path: &Path) -> Option<ShortPathExpansion> {
    validate_local_scan_path(path).ok()?;
    let short = |part: &Path| {
        part.file_name()
            .is_some_and(|name| possible_short_segment(&name.to_string_lossy()))
    };
    let last_short = path.ancestors().find(|part| short(part))?;
    // A failed later lookup cannot invalidate the evidence already obtained
    // for an earlier alias. Never walk through a failure or a reparse point.
    let mut pins = Vec::new();
    for part in last_short.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let result = if let Some((_, parent)) = pins.last() {
            open_relative_with_share(parent, part.file_name()?, 0x80, 7, false)
        } else {
            pin_scan_component(part)
        };
        let Ok(pin) = result else { break };
        pins.push((part, pin));
    }
    for (part, pin) in pins.iter().rev() {
        if !short(part) {
            continue;
        }
        if let Ok(full) = normalized_handle_path(pin.handle) {
            let suffix = path.strip_prefix(part).ok()?;
            return Some(ShortPathExpansion {
                // Joining an empty suffix adds a separator, even for a file.
                spelling: if suffix.as_os_str().is_empty() {
                    full
                } else {
                    Path::new(&full).join(suffix).to_string_lossy().into_owned()
                },
                uncertain_tail: if *part == last_short {
                    0
                } else {
                    suffix.components().count()
                },
            });
        }
    }
    None
}

/// long (expanded) form of an existing path — `GetLongPathNameW`
/// turns 8.3 components back into their long names so restore-target
/// comparisons can match a short-name request against the resolved form.
#[cfg(windows)]
pub fn long_path_form(p: &Path) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetLongPathNameW;
    let s = p.to_str()?;
    let wide = to_wide(s);
    unsafe {
        let need = GetLongPathNameW(PCWSTR(wide.as_ptr()), None);
        if need == 0 {
            return None;
        }
        let mut buf = vec![0u16; need as usize];
        let written = GetLongPathNameW(PCWSTR(wide.as_ptr()), Some(&mut buf));
        if written == 0 || written as usize > buf.len() {
            return None;
        }
        while buf.last().copied() == Some(0) {
            buf.pop();
        }
        Some(String::from_utf16_lossy(&buf))
    }
}

/// companion: short (8.3) form of an existing path, for tests that
/// exercise short-name handling (`None`/identity when the volume has 8.3
/// name generation disabled).
#[cfg(windows)]
pub fn short_path_form(p: &Path) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetShortPathNameW;
    let s = p.to_str()?;
    let wide = to_wide(s);
    unsafe {
        let need = GetShortPathNameW(PCWSTR(wide.as_ptr()), None);
        if need == 0 {
            return None;
        }
        let mut buf = vec![0u16; need as usize];
        let written = GetShortPathNameW(PCWSTR(wide.as_ptr()), Some(&mut buf));
        if written == 0 || written as usize > buf.len() {
            return None;
        }
        while buf.last().copied() == Some(0) {
            buf.pop();
        }
        Some(String::from_utf16_lossy(&buf))
    }
}

/// Delete a tree without following reparse points.
/// Every level is pinned (no-DELETE-share handle + by-handle reparse check)
/// before its children are cleared, so the path cannot be swapped for a
/// junction mid-recursion; child junctions are unlinked as links only.
pub fn remove_tree_no_reparse(p: &Path) -> std::io::Result<()> {
    let _parents = pin_existing_parents(p)?;
    remove_tree_pinned(p)
}

#[cfg(windows)]
#[cfg(test)]
pub(crate) fn remove_scanned_tree(path: &Path, expected: (u32, u64)) -> std::io::Result<()> {
    remove_scanned_object(path, expected, None)
}

#[cfg(windows)]
#[cfg(test)]
pub(crate) fn remove_scanned_object(
    path: &Path,
    expected: (u32, u64),
    directory: Option<bool>,
) -> std::io::Result<()> {
    pin_scanned_object(path, expected, directory)?.remove_scanned()
}

#[cfg(windows)]
pub(crate) fn pin_scanned_object(
    path: &Path,
    expected: (u32, u64),
    directory: Option<bool>,
) -> std::io::Result<PinnedLocalDeleteTree> {
    let tree = PinnedLocalDeleteTree::collect_with_root_access(
        path,
        crate::path_seal::MAX_PAYLOAD_NODES,
        0x10081,
        0x10081,
        &mut |_| Ok(()),
        true,
    )?;
    if tree.root_pin().file_identity()? != expected
        || directory.is_some_and(|directory| tree.is_dir() != directory)
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "scanned cleanup object changed",
        ));
    }
    Ok(tree)
}

pub(crate) fn is_plain_pinned_directory(pin: &DirPin) -> bool {
    #[cfg(windows)]
    {
        pin_metadata(pin).is_ok_and(|md| md.is_dir() && !is_reparse_metadata(&md))
    }
    #[cfg(not(windows))]
    {
        let _ = pin;
        false
    }
}

/// Remove ordinary contents relative to the admitted layout handle. A link,
/// changed directory, or unreadable subtree stays in place and is reported.
pub(crate) fn remove_regenerable_contents(
    root: &DirPin,
    layout: &Path,
    rules: &crate::ignore::IgnoreList,
    protected: &crate::protection::ProtectedRoots,
) -> std::io::Result<()> {
    if !is_plain_pinned_directory(root) {
        return Err(std::io::Error::other(
            "layout is no longer an ordinary directory",
        ));
    }
    let limit = crate::path_seal::MAX_PAYLOAD_NODES;
    let policy = crate::ignore::WriteRules::new(rules.clone());
    let mut libraries = crate::safety::libraries::PinnedLibraryCheck::new(
        layout
            .to_str()
            .ok_or_else(|| std::io::Error::other("invalid cache root"))?,
        Some(root.file_identity()?),
    );
    libraries.verify().map_err(std::io::Error::other)?;
    let mut first_error = None;
    for name in relative_names_with_limit(root, limit)? {
        if crate::executor::cleanup_cancelled() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "cleanup cancelled",
            ));
        }
        let removed = (|| {
            let child = open_relative(root, &name, 0x10081, true)?;
            #[cfg(windows)]
            if is_reparse_metadata(&pin_metadata(&child)?) {
                return Err(std::io::Error::other("link not followed, kept"));
            }
            let child_path = layout.join(&name);
            let target = child_path
                .to_str()
                .ok_or_else(|| std::io::Error::other("invalid cache name"))?;
            let mut check = || {
                if crate::executor::cleanup_cancelled() {
                    return Err(std::io::Error::other("cleanup cancelled"));
                }
                libraries.verify().map_err(std::io::Error::other)?;
                protected.verify(target).map_err(std::io::Error::other)?;
                policy.hold().map_err(std::io::Error::other)
            };
            drop(check()?);
            let tree = PinnedLocalDeleteTree::collect_pinned_root(
                &child_path,
                child,
                limit,
                0x10081,
                Vec::new(),
                &mut |_| Ok(()),
                false,
            )?;
            tree.remove_objects(false, false, check, |_| {})
        })();
        if let Err(error) = removed {
            first_error.get_or_insert(error);
        }
    }
    first_error.map_or(Ok(()), Err)
}

/// Hold every ancestor from the volume root before resolving a deletion path.
/// Do not create missing ancestors or follow junctions in the chain.
pub fn pin_existing_parents(p: &Path) -> std::io::Result<Vec<DirPin>> {
    if !p.is_absolute() {
        return Err(std::io::Error::other("deletion requires an absolute path"));
    }
    let mut pins = Vec::new();
    for ancestor in p
        .parent()
        .into_iter()
        .flat_map(Path::ancestors)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        let mut pin = pin_dir_with_access(ancestor, 0x0081)?;
        pin.guard_empty(false)?;
        pins.push(pin);
    }
    Ok(pins)
}

fn remove_tree_pinned(p: &Path) -> std::io::Result<()> {
    remove_tree_with_pin(p, pin_dir_no_reparse(p)?)
}

/// Consume the already verified deletion pin without reopening against its sharing mode.
pub(crate) fn remove_tree_with_pin(p: &Path, mut pin: DirPin) -> std::io::Result<()> {
    let is_dir = {
        let meta = std::fs::symlink_metadata(p)?;
        if meta.is_dir() {
            pin.guard_empty(true)?;
            for entry in std::fs::read_dir(p)? {
                let entry = entry?;
                #[cfg(windows)]
                if pin
                    .guard
                    .as_ref()
                    .is_some_and(|(name, _)| entry.file_name() == std::ffi::OsStr::new(name))
                {
                    continue;
                }
                let child = entry.path();
                if is_reparse_point(&child) {
                    // Unlink the reparse itself (file link / dir junction) without descending.
                    if remove_file_with_readonly_retry(&child).is_err() {
                        remove_dir_with_readonly_retry(&child)?;
                    }
                    continue;
                }
                let ty = entry.file_type()?;
                if ty.is_dir() {
                    remove_tree_pinned(&child)?;
                } else {
                    remove_file_with_readonly_retry(&child)?;
                }
            }
            true
        } else {
            false
        }
    };
    drop(pin);
    // Pin is dropped first: removing needs a DELETE-open, which our own
    // no-DELETE-share pin would otherwise block. The window left here is
    // benign — a swapped-in junction link or empty dir is removed as-is,
    // never followed.
    if is_dir {
        remove_dir_with_readonly_retry(p)
    } else {
        remove_file_with_readonly_retry(p)
    }
}

/// Maximum depth of any object relative to the root of a held tree.
pub(crate) const PINNED_TREE_MAX_DEPTH: usize = 128;

/// An immutable, non-following snapshot held from authorization through backup
/// and deletion. Unlike `remove_tree_with_pin` (whose final unlink is path based),
/// this consumes the exact verified objects by handle. Windows only: the Unix
/// DirPin implementation does not offer the required sharing/identity contract.
pub(crate) struct PinnedLocalDeleteTree {
    path: PathBuf,
    is_dir: bool,
    objects: Vec<(PathBuf, bool, DirPin)>,
    _parents: Vec<DirPin>,
}

/// Earlier members may have closed before the ownership change. This is
/// never a sharing violation and must not be retried on restart.
#[derive(Debug)]
pub(crate) struct RemovalInterrupted;
impl RemovalInterrupted {
    pub(crate) const MESSAGE: &'static str = "partial removal; cleanup interrupted";
}
impl std::fmt::Display for RemovalInterrupted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(Self::MESSAGE)
    }
}
impl std::error::Error for RemovalInterrupted {}

impl PinnedLocalDeleteTree {
    pub(crate) fn new(path: &Path) -> std::io::Result<Self> {
        Self::new_with(path, &mut |_| Ok(()))
    }

    fn new_with(
        path: &Path,
        after_open: &mut impl FnMut(&Path) -> std::io::Result<()>,
    ) -> std::io::Result<Self> {
        Self::collect_with(path, 20_000, 0x10081, after_open)
    }

    /// Read and copy only the preflight set through stable, non-following handles.
    pub(crate) fn copy_reviewed(
        path: &Path,
        dest: &Path,
        expected: &crate::protection::tree::Tree,
        mut before_copy: impl FnMut() -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        let tree = Self::collect_with(path, expected.members.len(), 0x81, &mut |_| {
            if crate::executor::cleanup_cancelled() {
                return Err(std::io::Error::other("cleanup cancelled"));
            }
            Ok(())
        })?;
        tree.check_reviewed(expected)?;
        for (current, dir, pin) in &tree.objects {
            if crate::executor::cleanup_cancelled() {
                return Err(std::io::Error::other("cleanup cancelled"));
            }
            pin.check_data_streams()?;
            let rel = current.strip_prefix(path).map_err(std::io::Error::other)?;
            let target = if rel.as_os_str().is_empty() {
                dest.to_path_buf()
            } else {
                dest.join(rel)
            };
            before_copy()?;
            if *dir {
                std::fs::create_dir_all(&target)?;
            } else {
                let parent = target
                    .parent()
                    .ok_or_else(|| std::io::Error::other("no copy parent"))?;
                let _dest_pins = create_dirs_pinned(parent)?;
                let source = clone_pinned_regular_file(pin)?;
                copy_checked_stream(source, &target, &mut before_copy, reject_named_data_streams)?;
            }
        }
        tree.check_reviewed(expected)
    }

    pub(crate) fn check_reviewed(
        &self,
        expected: &crate::protection::tree::Tree,
    ) -> std::io::Result<()> {
        use crate::protection::tree::{Mark, CHANGED};
        let rules = crate::ignore::load_checked().map_err(std::io::Error::other)?;
        expected
            .check_rules(&rules)
            .map_err(std::io::Error::other)?;
        if expected.blocked().is_some() || self.objects.len() != expected.members.len() {
            return Err(std::io::Error::other(CHANGED));
        }
        for (path, _, pin) in &self.objects {
            if expected.members.get(path) != Some(&Mark::read(pin)?) {
                return Err(std::io::Error::other(CHANGED));
            }
        }
        Ok(())
    }

    pub(crate) fn with_entry_limit(path: &Path, limit: usize) -> std::io::Result<Self> {
        #[cfg(test)]
        if let Some(kind) = TREE_OPEN_FAILURE.take() {
            return Err(std::io::Error::new(kind, "relative open"));
        }
        Self::collect_with(path, limit, 0x10081, &mut |_| Ok(()))
    }

    #[cfg(windows)]
    pub(crate) fn with_security(path: &Path, limit: usize) -> std::io::Result<Self> {
        Self::collect_with(path, limit, 0x30081, &mut |_| Ok(()))
    }

    #[cfg(windows)]
    pub(crate) fn with_rename_security(path: &Path, limit: usize) -> std::io::Result<Self> {
        // Rename only the held root. Descendants need read access for the
        // comparison and never need DELETE permission.
        Self::collect_with_root_access(path, limit, 0x30081, 0x20081, &mut |_| Ok(()), false)
    }

    fn collect_with(
        path: &Path,
        limit: usize,
        access: u32,
        after_open: &mut impl FnMut(&Path) -> std::io::Result<()>,
    ) -> std::io::Result<Self> {
        Self::collect_with_root_access(path, limit, access, access, after_open, false)
    }

    fn collect_with_root_access(
        path: &Path,
        limit: usize,
        root_access: u32,
        access: u32,
        after_open: &mut impl FnMut(&Path) -> std::io::Result<()>,
        allow_child_links: bool,
    ) -> std::io::Result<Self> {
        let _parents = pin_local_scan_path(
            path.parent()
                .ok_or_else(|| std::io::Error::other("cannot delete a volume root"))?,
        )?;
        let root = open_relative(
            _parents
                .last()
                .ok_or_else(|| std::io::Error::other("empty handle chain"))?,
            path.file_name()
                .ok_or_else(|| std::io::Error::other("invalid target"))?,
            root_access,
            false,
        )
        .inspect_err(|error| crate::locks::note_conflict(path, path, error))?;
        Self::collect_pinned_root(
            path,
            root,
            limit,
            access,
            _parents,
            after_open,
            allow_child_links,
        )
    }

    fn collect_pinned_root(
        path: &Path,
        root: DirPin,
        limit: usize,
        access: u32,
        _parents: Vec<DirPin>,
        after_open: &mut impl FnMut(&Path) -> std::io::Result<()>,
        allow_child_links: bool,
    ) -> std::io::Result<Self> {
        let mut objects = Vec::new();
        struct TreeBudget<'a> {
            root: &'a Path,
            remaining: usize,
            allow_child_links: bool,
        }
        fn collect(
            path: &Path,
            pin: DirPin,
            access: u32,
            depth: usize,
            budget: &mut TreeBudget<'_>,
            objects: &mut Vec<(PathBuf, bool, DirPin)>,
            after_open: &mut impl FnMut(&Path) -> std::io::Result<()>,
        ) -> std::io::Result<bool> {
            if depth > PINNED_TREE_MAX_DEPTH || budget.remaining == 0 {
                return Err(std::io::Error::other("tree snapshot budget exceeded"));
            }
            budget.remaining -= 1;
            let md = pin_metadata(&pin)?;
            let is_link = is_reparse_metadata(&md);
            if is_link && !budget.allow_child_links || !(md.is_dir() || md.is_file() || is_link) {
                return Err(std::io::Error::other(
                    "package snapshot refuses reparse/special entry",
                ));
            }
            let is_dir = md.is_dir();
            after_open(path)?;
            // An empty object may have become a junction at this exact point.
            // Enumeration and every child open still use that object handle.
            if is_dir && !is_link {
                for name in relative_names_with_limit(&pin, budget.remaining)? {
                    let entry = path.join(&name);
                    let child = open_relative(&pin, &name, access, budget.allow_child_links)
                        .inspect_err(|error| {
                            crate::locks::note_conflict(budget.root, &entry, error)
                        })?;
                    collect(
                        &entry,
                        child,
                        access,
                        depth + 1,
                        budget,
                        objects,
                        after_open,
                    )?;
                }
            }
            // Postorder storage; removal consumes children before their parents.
            objects.push((path.into(), is_dir, pin));
            Ok(is_dir)
        }
        let mut budget = TreeBudget {
            root: path,
            remaining: limit,
            allow_child_links,
        };
        let is_dir = collect(path, root, access, 0, &mut budget, &mut objects, after_open)?;
        objects.reverse();
        Ok(Self {
            path: path.into(),
            is_dir,
            objects,
            _parents,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
    pub(crate) fn is_dir(&self) -> bool {
        self.is_dir
    }

    #[cfg(windows)]
    pub(crate) fn root_pin(&self) -> &DirPin {
        &self.objects[0].2
    }

    /// Keep the root and its parent pinned but release child handles before
    /// an atomic sibling rename, which may be blocked by open descendants.
    #[cfg(windows)]
    pub(crate) fn release_children_for_rename(&mut self) -> &DirPin {
        self.objects.truncate(1);
        self.root_pin()
    }

    /// Read the renamed directory through its original held root, including
    /// when the path has changed and a second path-based open would race.
    #[cfg(windows)]
    pub(crate) fn resnapshot_renamed(&self, path: &Path, limit: usize) -> std::io::Result<Self> {
        use std::os::windows::io::{FromRawHandle, IntoRawHandle};
        let borrowed = std::mem::ManuallyDrop::new(unsafe {
            std::fs::File::from_raw_handle(self.root_pin().handle.0)
        });
        let root = DirPin {
            handle: windows::Win32::Foundation::HANDLE(borrowed.try_clone()?.into_raw_handle()),
            guard: None,
        };
        Self::collect_pinned_root(
            path,
            root,
            limit,
            0x30081,
            Vec::new(),
            &mut |_| Ok(()),
            false,
        )
    }

    #[cfg(windows)]
    pub(crate) fn relative_identities(
        &self,
    ) -> std::io::Result<std::collections::BTreeMap<PathBuf, (u32, u64)>> {
        self.objects
            .iter()
            .map(|(path, _, pin)| {
                let relative = path
                    .strip_prefix(&self.path)
                    .map_err(std::io::Error::other)?;
                Ok((relative.to_path_buf(), pin.file_identity()?))
            })
            .collect()
    }

    #[cfg(windows)]
    pub(crate) fn backup_shape(&self) -> (usize, usize) {
        let root_depth = self.path.components().count();
        let max_depth = self
            .objects
            .iter()
            .map(|(p, _, _)| p.components().count() - root_depth)
            .max()
            .unwrap_or(0);
        (self.objects.len(), max_depth)
    }

    #[cfg(windows)]
    pub(crate) fn directory_object_id(&self, path: &Path) -> std::io::Result<String> {
        self.objects
            .iter()
            .find(|(p, dir, _)| *dir && p == path)
            .ok_or_else(|| std::io::Error::other("directory missing from snapshot"))?
            .2
            .object_id()
    }

    pub(crate) fn contains_file(&self, path: &Path) -> bool {
        self.objects.iter().any(|(p, dir, _)| p == path && !dir)
    }

    #[cfg(windows)]
    pub(crate) fn content_fingerprint(&self, byte_limit: u64) -> Result<String, String> {
        self.content_fingerprint_and_size(byte_limit, 1)
            .map(|(digest, _)| digest)
    }

    #[cfg(windows)]
    pub(crate) fn content_fingerprint_and_size(
        &self,
        byte_limit: u64,
        allocation_unit: u64,
    ) -> Result<(String, u64), String> {
        use std::os::windows::fs::MetadataExt;
        use std::os::windows::io::FromRawHandle;
        use windows::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };
        let mut entries = std::collections::BTreeMap::new();
        let mut bytes = 0_u64;
        let mut allocated = 0_u64;
        let mut path_bytes = 0_usize;
        for (path, is_dir, pin) in &self.objects {
            let relative = path.strip_prefix(&self.path).map_err(|e| e.to_string())?;
            let name = relative
                .to_str()
                .ok_or("tree contains a non-Unicode name")?;
            path_bytes += name.len();
            if path_bytes > 4 * 1024 * 1024 {
                return Err("Yarn profile paths exceed the backup budget".into());
            }
            pin.check_data_streams().map_err(|e| e.to_string())?;
            let borrowed = std::mem::ManuallyDrop::new(unsafe {
                std::fs::File::from_raw_handle(pin.handle.0)
            });
            let mut file = borrowed.try_clone().map_err(|e| e.to_string())?;
            let metadata = file.metadata().map_err(|e| e.to_string())?;
            let attributes = metadata.file_attributes();
            // Copying an encrypted, compressed, sparse, read-only or special
            // file or directory is outside the plain Yarn profile contract.
            if attributes & !0xb0 != 0 {
                return Err("Yarn profile contains unsupported Windows file attributes".into());
            }
            let security =
                crate::migrate::security::object_security(&file).map_err(|e| e.to_string())?;
            let security = serde_json::to_vec(&security).map_err(|e| e.to_string())?;
            let security = crate::path_seal::publication_reader_digest(security.as_slice())?;
            let digest = if *is_dir {
                allocated = allocated.saturating_add(allocation_unit);
                None
            } else {
                let mut info = BY_HANDLE_FILE_INFORMATION::default();
                unsafe { GetFileInformationByHandle(pin.handle, &mut info) }
                    .map_err(|e| e.to_string())?;
                if info.nNumberOfLinks != 1 {
                    return Err("tree contains a hard-linked file".into());
                }
                let size = (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow);
                allocated = allocated.saturating_add(
                    size.div_ceil(allocation_unit)
                        .saturating_mul(allocation_unit),
                );
                bytes = bytes
                    .checked_add(size)
                    .ok_or("tree exceeds backup size limit")?;
                if bytes > byte_limit {
                    return Err("tree exceeds backup size limit".into());
                }
                std::io::Seek::rewind(&mut file).map_err(|e| e.to_string())?;
                Some(crate::path_seal::publication_reader_digest(file)?)
            };
            entries.insert(
                name,
                (
                    attributes,
                    metadata.creation_time(),
                    metadata.last_write_time(),
                    security,
                    digest,
                ),
            );
        }
        let encoded = serde_json::to_vec(&entries).map_err(|e| e.to_string())?;
        let digest = crate::path_seal::publication_reader_digest(encoded.as_slice())?;
        Ok((digest, allocated))
    }

    #[cfg(windows)]
    pub(crate) fn preserve_plain_profile_metadata(
        &self,
        destination: &Path,
    ) -> std::io::Result<()> {
        use std::os::windows::fs::{FileTimesExt, MetadataExt, OpenOptionsExt};
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_FLAGS_AND_ATTRIBUTES};

        for (path, _, pin) in self.objects.iter().rev() {
            let metadata = pin_metadata(pin)?;
            let relative = path
                .strip_prefix(&self.path)
                .map_err(std::io::Error::other)?;
            let path = destination.join(relative);
            let file = std::fs::OpenOptions::new()
                .access_mode(0x100) // FILE_WRITE_ATTRIBUTES
                .custom_flags(0x0220_0000) // BACKUP_SEMANTICS | OPEN_REPARSE_POINT
                .open(&path)?;
            file.set_times(
                std::fs::FileTimes::new()
                    .set_created(metadata.created()?)
                    .set_modified(metadata.modified()?),
            )?;
            let wide = wide_path_for_security(&path);
            let plain_flags = metadata.file_attributes() & 0x20;
            unsafe {
                SetFileAttributesW(
                    PCWSTR(wide.as_ptr()),
                    FILE_FLAGS_AND_ATTRIBUTES(if plain_flags == 0 { 0x80 } else { plain_flags }),
                )
            }
            .map_err(std::io::Error::other)?;
        }
        Ok(())
    }

    pub(crate) fn read_text(&self, path: &Path) -> std::io::Result<String> {
        let (_, _, pin) = self
            .objects
            .iter()
            .find(|(p, dir, _)| p == path && !dir)
            .ok_or_else(|| std::io::Error::other("file not in held snapshot"))?;
        read_pin_text(pin, SCAN_TEXT_LIMIT)
    }

    #[cfg(windows)]
    pub(crate) fn read_file_prefix(&self, path: &Path, limit: usize) -> std::io::Result<Vec<u8>> {
        use std::io::{Read, Seek};
        use std::os::windows::io::FromRawHandle;

        if !self.contains_file(path) || path != self.path {
            return Err(std::io::Error::other("expected a pinned root file"));
        }
        let borrowed = std::mem::ManuallyDrop::new(unsafe {
            std::fs::File::from_raw_handle(self.root_pin().handle.0)
        });
        let mut file = borrowed.try_clone()?;
        file.rewind()?;
        let mut bytes = Vec::new();
        file.take(limit as u64).read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    /// Verify the counterpart of each held object. The returned read pins
    /// keep the verified target files stable until the caller releases them.
    #[cfg(windows)]
    pub(crate) fn hold_verified_copy(
        &self,
        destination: &Path,
        exact: bool,
        mut compare: impl FnMut(std::fs::File, std::fs::File) -> std::io::Result<bool>,
    ) -> std::io::Result<Vec<DirPin>> {
        use std::os::windows::io::FromRawHandle;
        fn clone_file(pin: &DirPin) -> std::io::Result<std::fs::File> {
            let borrowed = std::mem::ManuallyDrop::new(unsafe {
                std::fs::File::from_raw_handle(pin.handle.0)
            });
            borrowed.try_clone()
        }

        let mut pins = pin_local_scan_path(
            destination
                .parent()
                .ok_or_else(|| std::io::Error::other("target cannot be a volume root"))?,
        )?;
        let target_root_index = pins.len();
        let root = open_relative(
            pins.last().expect("target has a pinned parent"),
            destination
                .file_name()
                .ok_or_else(|| std::io::Error::other("invalid target"))?,
            0x20081,
            false,
        )?;
        pins.push(root);
        let mut positions = std::collections::BTreeMap::new();
        let mut children = std::collections::BTreeMap::new();
        for (path, is_dir, backup) in &self.objects {
            if path != &self.path {
                let parent_path = path
                    .parent()
                    .ok_or_else(|| std::io::Error::other("missing snapshot parent"))?;
                if exact {
                    *children.entry(parent_path).or_insert(0) += 1;
                }
                let (parent, _) = positions
                    .get(parent_path)
                    .copied()
                    .ok_or_else(|| std::io::Error::other("missing snapshot parent"))?;
                let name = path
                    .file_name()
                    .ok_or_else(|| std::io::Error::other("missing entry name"))?;
                pins.push(
                    open_relative(&pins[parent], name, 0x20081, false).map_err(|err| {
                        std::io::Error::other(format!("{}: {err}", path.display()))
                    })?,
                );
            }
            let index = pins
                .len()
                .checked_sub(1)
                .ok_or_else(|| std::io::Error::other("missing target snapshot"))?;
            let target = &pins[index];
            let metadata = pin_metadata(target)?;
            let same_type = if *is_dir {
                metadata.is_dir()
            } else {
                metadata.is_file()
            };
            if is_reparse_metadata(&metadata)
                || !same_type
                || !compare(clone_file(backup)?, clone_file(target)?)?
            {
                return Err(std::io::Error::other(format!(
                    "{}: target entry differs",
                    path.display()
                )));
            }
            if *is_dir {
                positions.insert(path.clone(), (index, backup));
            }
        }
        if exact {
            for (directory, (index, backup)) in positions {
                let expected = children.get(directory.as_path()).copied().unwrap_or(0);
                let mut backup_names = relative_names_with_limit(backup, expected + 1)?;
                let mut target_names = relative_names_with_limit(&pins[index], expected + 1)?;
                backup_names.sort_unstable();
                target_names.sort_unstable();
                if backup_names.len() != expected || backup_names != target_names {
                    return Err(std::io::Error::other(format!(
                        "{}: target directory entries differ",
                        directory.display()
                    )));
                }
            }
        }
        // The target objects are still held. Release the ancestors above the
        // target so a sibling rename (migration rollback) can open its parent.
        pins.drain(..target_root_index);
        Ok(pins)
    }

    /// Copy the exact held file handles, never reopening a source pathname.
    pub(crate) fn copy_to(&self, destination: &Path) -> std::io::Result<()> {
        for (path, is_dir, pin) in &self.objects {
            #[cfg(windows)]
            pin.check_data_streams()
                .map_err(|error| std::io::Error::other(format!("{}: {error}", path.display())))?;
            let rel = path
                .strip_prefix(&self.path)
                .map_err(std::io::Error::other)?;
            let dest = if rel.as_os_str().is_empty() {
                destination.into()
            } else {
                destination.join(rel)
            };
            if *is_dir {
                std::fs::create_dir_all(&dest)?;
            } else {
                #[cfg(windows)]
                {
                    use std::os::windows::io::FromRawHandle;
                    // Borrow ownership only for try_clone; the DirPin owns the original.
                    let borrowed = std::mem::ManuallyDrop::new(unsafe {
                        std::fs::File::from_raw_handle(pin.handle.0)
                    });
                    let mut source = borrowed.try_clone()?;
                    use std::io::{Seek, SeekFrom};
                    source.seek(SeekFrom::Start(0))?;
                    let mut out = std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&dest)?;
                    std::io::copy(&mut source, &mut out)?;
                    reject_named_data_streams(&source)?;
                    out.sync_all()?;
                }
            }
        }
        Ok(())
    }

    pub(crate) fn remove(self) -> std::io::Result<()> {
        self.remove_objects(false, false, || Ok(()), |_| {})
    }

    #[cfg(test)]
    pub(crate) fn remove_scanned(self) -> std::io::Result<()> {
        self.remove_objects(false, true, || Ok(()), |_| {})
    }

    pub(crate) fn remove_scanned_checked<E: From<std::io::Error>, G>(
        self,
        check: impl FnMut() -> Result<G, E>,
    ) -> Result<(), E> {
        self.remove_objects(false, true, check, |_| {})
    }

    pub(crate) fn remove_backed_up(self) -> std::io::Result<()> {
        self.remove_backed_up_checked(|| Ok(()))
    }

    pub(crate) fn remove_backed_up_checked<E: From<std::io::Error>, G>(
        self,
        before_remove: impl FnMut() -> Result<G, E>,
    ) -> Result<(), E> {
        #[cfg(windows)]
        for (_, _, pin) in &self.objects {
            verify_backed_object(pin).map_err(E::from)?;
        }
        self.remove_objects(true, true, before_remove, |_| {})
    }

    /// Called only after a reviewed member has been closed. A partial
    /// failure must not erase the already committed members of the row.
    pub(crate) fn remove_cache_members<E: From<std::io::Error>, G>(
        self,
        check: impl FnMut() -> Result<G, E>,
        removed: impl FnMut(&Path),
        partial: impl Fn(E) -> E,
    ) -> Result<(), E> {
        for (_, dir, pin) in &self.objects {
            verify_backed_object(pin).map_err(E::from)?;
            if !dir && pin.file_link_count()? != 1 {
                return Err(std::io::Error::other("shared cache member").into());
            }
        }
        self.remove_recording(true, true, check, removed, partial)
    }

    fn remove_objects<E: From<std::io::Error>, G>(
        self,
        verify_streams: bool,
        ignore_readonly: bool,
        check: impl FnMut() -> Result<G, E>,
        removed: impl FnMut(&Path),
    ) -> Result<(), E> {
        self.remove_recording(verify_streams, ignore_readonly, check, removed, |_| {
            E::from(std::io::Error::other(RemovalInterrupted))
        })
    }

    fn remove_recording<E: From<std::io::Error>, G>(
        mut self,
        verify_streams: bool,
        ignore_readonly: bool,
        mut check: impl FnMut() -> Result<G, E>,
        mut removed: impl FnMut(&Path),
        partial: impl Fn(E) -> E,
    ) -> Result<(), E> {
        #[cfg(not(windows))]
        let _ = (verify_streams, ignore_readonly, partial);
        // Every removal, including package shims, staged profiles and expired
        // sessions, must keep the original target out of personal libraries.
        // Check before each mark and again while a pending mark can be undone.
        #[cfg(windows)]
        let mut check = {
            let mut libraries = crate::safety::libraries::PinnedLibraryCheck::new(
                self.path
                    .to_str()
                    .ok_or_else(|| std::io::Error::other("invalid removal path"))?,
                Some(self.root_pin().file_identity()?),
            );
            move || {
                let approval = check()?;
                libraries.verify().map_err(std::io::Error::other)?;
                Ok::<G, E>(approval)
            }
        };
        // Reject a newly owned tree before entering the member loop.
        check()?;
        let initial = self.objects.len();
        // Children close before their parents, which must be empty for disposition.
        while let Some((_path, _is_dir, pin)) = self.objects.pop() {
            #[cfg(test)]
            DELETE_OBSERVER.with_borrow_mut(|observer| {
                if let Some(observer) = observer {
                    observer(&_path, false);
                }
            });
            #[cfg(windows)]
            {
                let remove = (|| -> Result<G, E> {
                    if verify_streams && crate::executor::cleanup_cancelled() {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::Interrupted,
                            "cleanup cancelled",
                        )
                        .into());
                    }
                    let readonly = ignore_readonly && pin_metadata(&pin)?.permissions().readonly();
                    let approval = check()?;
                    set_file_disposition(&pin, true, readonly)?;
                    // Validation may read the rules itself. Release the first
                    // guard, then revalidate and protect the actual close.
                    drop(approval);
                    if verify_streams {
                        // A writer may have opened a different stream despite the
                        // default stream's sharing mode. Recheck with deletion
                        // pending, then undo the mark if the object is not backed up.
                        if let Err(error) = verify_backed_object(&pin) {
                            set_file_disposition(&pin, false, readonly)
                                .map_err(|_| E::from(std::io::Error::other(RemovalInterrupted)))?;
                            return Err(error.into());
                        }
                    }
                    match check() {
                        Ok(guard) => Ok(guard),
                        Err(error) => {
                            set_file_disposition(&pin, false, readonly)
                                .map_err(|_| E::from(std::io::Error::other(RemovalInterrupted)))?;
                            Err(error)
                        }
                    }
                })();
                // Every error path after a close is a partial operation,
                // including I/O errors, stream checks and cancellation.
                let approval = remove.map_err(|error| {
                    if self.objects.len() + 1 < initial {
                        partial(error)
                    } else {
                        error
                    }
                })?;
                drop(pin);
                drop(approval);
            }
            #[cfg(not(windows))]
            drop(pin);
            removed(&_path);
            #[cfg(test)]
            DELETE_OBSERVER.with_borrow_mut(|observer| {
                if let Some(observer) = observer {
                    observer(&_path, true);
                }
            });
        }
        Ok(())
    }
}

#[cfg(test)]
type DeleteObserver = Box<dyn FnMut(&Path, bool)>;

#[cfg(test)]
thread_local! {
    static TREE_OPEN_FAILURE: std::cell::Cell<Option<std::io::ErrorKind>> = const { std::cell::Cell::new(None) };
    static DISPOSITION_FAILURE: std::cell::Cell<Option<(usize,u32)>> = const { std::cell::Cell::new(None) };
    static DELETE_OBSERVER: std::cell::RefCell<Option<DeleteObserver>> = const { std::cell::RefCell::new(None) };
}

#[cfg(all(windows, test))]
pub(crate) fn with_tree_open_failure<T>(kind: std::io::ErrorKind, run: impl FnOnce() -> T) -> T {
    struct Reset(Option<std::io::ErrorKind>);
    impl Drop for Reset {
        fn drop(&mut self) {
            TREE_OPEN_FAILURE.set(self.0);
        }
    }
    let _reset = Reset(TREE_OPEN_FAILURE.replace(Some(kind)));
    run()
}

#[cfg(all(windows, test))]
pub(crate) fn with_disposition_failure<T>(after: usize, code: u32, run: impl FnOnce() -> T) -> T {
    struct Reset(Option<(usize, u32)>);
    impl Drop for Reset {
        fn drop(&mut self) {
            DISPOSITION_FAILURE.set(self.0);
        }
    }
    let _reset = Reset(DISPOSITION_FAILURE.replace(Some((after, code))));
    run()
}

#[cfg(test)]
pub(crate) fn with_delete_observer<T>(
    observer: impl FnMut(&Path, bool) + 'static,
    run: impl FnOnce() -> T,
) -> T {
    struct Reset(Option<DeleteObserver>);
    impl Drop for Reset {
        fn drop(&mut self) {
            DELETE_OBSERVER.with(|current| current.replace(self.0.take()));
        }
    }
    let _reset = Reset(DELETE_OBSERVER.with(|current| current.replace(Some(Box::new(observer)))));
    run()
}

#[cfg(windows)]
fn set_file_disposition(pin: &DirPin, delete: bool, readonly: bool) -> std::io::Result<()> {
    #[cfg(test)]
    if delete {
        if let Some((left, code)) = DISPOSITION_FAILURE.take() {
            if left == 0 {
                return Err(std::io::Error::other(windows::core::Error::from_hresult(
                    windows::core::HRESULT::from_win32(code),
                )));
            }
            DISPOSITION_FAILURE.set(Some((left - 1, code)));
        }
    }
    use windows::Win32::Storage::FileSystem::{
        FileDispositionInfo, FileDispositionInfoEx, SetFileInformationByHandle,
        FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_DO_NOT_DELETE,
        FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE, FILE_DISPOSITION_INFO,
        FILE_DISPOSITION_INFO_EX, FILE_DISPOSITION_INFO_EX_FLAGS,
    };
    if readonly {
        let info = FILE_DISPOSITION_INFO_EX {
            Flags: if delete {
                FILE_DISPOSITION_INFO_EX_FLAGS(
                    FILE_DISPOSITION_FLAG_DELETE.0
                        | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE.0,
                )
            } else {
                FILE_DISPOSITION_FLAG_DO_NOT_DELETE
            },
        };
        return unsafe {
            SetFileInformationByHandle(
                pin.handle,
                FileDispositionInfoEx,
                (&info as *const FILE_DISPOSITION_INFO_EX).cast(),
                std::mem::size_of_val(&info) as u32,
            )
        }
        .map_err(std::io::Error::other);
    }
    let info = FILE_DISPOSITION_INFO {
        DeleteFile: delete.into(),
    };
    unsafe {
        SetFileInformationByHandle(
            pin.handle,
            FileDispositionInfo,
            (&info as *const FILE_DISPOSITION_INFO).cast(),
            std::mem::size_of_val(&info) as u32,
        )
    }
    .map_err(std::io::Error::other)
}

#[cfg(windows)]
fn verify_backed_object(pin: &DirPin) -> std::io::Result<()> {
    if is_reparse_metadata(&pin_metadata(pin)?) {
        return Err(std::io::Error::other(
            "backup source became a reparse point",
        ));
    }
    pin.check_data_streams()
}

/// a READONLY attribute makes delete fail like a lock. Clear
/// READONLY/HIDDEN/SYSTEM on the target and retry once — never on a reparse
/// point, and never outside the tree being removed.
fn remove_file_with_readonly_retry(p: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(p) {
        Ok(()) => Ok(()),
        Err(first) => {
            if should_clear_attributes(&first, delete_blocking_attributes(p)) {
                clear_attributes_for_delete(p);
                std::fs::remove_file(p)
            } else {
                Err(first)
            }
        }
    }
}

fn remove_dir_with_readonly_retry(p: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir(p) {
        Ok(()) => Ok(()),
        Err(first) => {
            if should_clear_attributes(&first, delete_blocking_attributes(p)) {
                clear_attributes_for_delete(p);
                std::fs::remove_dir(p)
            } else {
                Err(first)
            }
        }
    }
}

/// Only an ACCESS_DENIED on an object that actually carries READONLY/HIDDEN/
/// SYSTEM is an attribute problem. Sharing violations (32/33) and ACL-only
/// failures must not silently strip attributes from a file we fail to delete.
fn should_clear_attributes(error: &std::io::Error, attributes: u32) -> bool {
    // Never rewrite a reparse link's attributes; the caller unlinks it as-is.
    error.raw_os_error() == Some(5) && attributes & 0x7 != 0 && attributes & 0x400 == 0
}

#[cfg(windows)]
fn delete_blocking_attributes(p: &Path) -> u32 {
    use std::os::windows::fs::MetadataExt;
    std::fs::symlink_metadata(p)
        .map(|m| m.file_attributes())
        .unwrap_or(0)
}

#[cfg(not(windows))]
fn delete_blocking_attributes(_p: &Path) -> u32 {
    0
}

#[cfg(windows)]
fn clear_attributes_for_delete(p: &Path) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_NORMAL};
    let Some(text) = p.to_str() else {
        return false;
    };
    let wide = to_wide(text);
    unsafe { SetFileAttributesW(PCWSTR(wide.as_ptr()), FILE_ATTRIBUTE_NORMAL).is_ok() }
}

#[cfg(not(windows))]
fn clear_attributes_for_delete(_p: &Path) -> bool {
    false
}

/// CSV field escape: wrap in quotes when needed; double internal quotes.
/// OWASP CSV injection: a leading `= + - @` (or tab) executes as a spreadsheet
/// formula when the export is opened in Excel — neutralize with a leading
/// apostrophe before any quoting so it stays part of the cell value.
pub fn csv_escape(s: &str) -> String {
    let safe = if matches!(
        s.chars().next(),
        Some('=' | '+' | '-' | '@' | '\t' | '\r' | '\n')
    ) {
        format!("'{s}")
    } else {
        s.to_string()
    };
    if safe.contains(',') || safe.contains('"') || safe.contains('\n') || safe.contains('\r') {
        format!("\"{}\"", safe.replace('"', "\"\""))
    } else {
        safe
    }
}

/// FNV-1a 64 — unique enough for cache/backup names (not crypto).
pub fn fnv1a64(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Strict UTF-8 path string (backslashes). `None` on non-UTF-8 — callers must fail closed.
pub fn path_utf8(p: &Path) -> Option<String> {
    Some(p.to_str()?.replace('/', "\\"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PathProbe {
    Safe,
    Missing,
    Reparse,
    Error,
}

pub(crate) fn local_drive_candidate(raw: &str) -> Option<String> {
    let s = raw.trim().trim_matches('"').replace('/', "\\");
    let b = s.as_bytes();
    if b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' || b[2] != b'\\' {
        return None;
    }
    if s.starts_with("\\\\") || s.starts_with("\\\\?\\") || s.starts_with("\\\\.\\") {
        return None;
    }
    if s.split('\\').any(|seg| seg == "..") {
        return None;
    }
    Some(s)
}

/// Injectable policy core: tests model drive classification and reparse probes
/// without querying mapped shares or touching any network.
fn is_local_drive_path_with(
    raw: &str,
    drive_is_local: impl FnOnce(&str) -> bool,
    mut probe: impl FnMut(&str) -> PathProbe,
) -> bool {
    let Some(path) = local_drive_candidate(raw) else {
        return false;
    };
    let root = &path[..3];
    if !drive_is_local(root) {
        return false;
    }

    // Inspect each existing prefix from the local root outward. Rejecting every
    // reparse point is conservative, and prevents opening a later component
    // through a junction that could target UNC/WebDAV without contacting it.
    let mut prefix = root.to_string();
    for component in path[3..].split('\\').filter(|part| !part.is_empty()) {
        prefix.push_str(component);
        match probe(&prefix) {
            PathProbe::Safe => {}
            PathProbe::Missing => return true,
            PathProbe::Reparse | PathProbe::Error => return false,
        }
        prefix.push('\\');
    }
    true
}

/// Per-thread drive-type cache for `is_local_drive_path`.
///
/// Batch scans classify thousands of candidate paths on the same handful of
/// drive roots, and each classification used to pay a `GetDriveTypeW` syscall.
/// A drive's shape rarely changes; 30s of staleness bounds USB hot-plug within
/// one scan run, mirroring the service-snapshot batch reuse. Thread-local so
/// scan workers never contend on it.
#[cfg(windows)]
mod drive_cache {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::time::{Duration, Instant};

    use windows::core::PCWSTR;
    use windows::Win32::Foundation::GetLastError;
    use windows::Win32::Storage::FileSystem::{
        GetFileAttributesW, FILE_ATTRIBUTE_REPARSE_POINT, INVALID_FILE_ATTRIBUTES,
    };

    const TTL: Duration = Duration::from_secs(30);

    thread_local! {
        static CACHE: RefCell<HashMap<String, (u32, Instant)>> =
            RefCell::new(HashMap::new());
    }

    /// Cache core, separated so the TTL is testable with a fake clock and a
    /// counting query instead of the real syscall.
    pub(super) fn get<F: FnMut(&str) -> u32>(
        cache: &mut HashMap<String, (u32, Instant)>,
        root: &str,
        now: Instant,
        mut query: F,
    ) -> u32 {
        let key = root.to_lowercase();
        if let Some(&(ty, stamped)) = cache.get(&key) {
            if now.duration_since(stamped) < TTL {
                return ty;
            }
        }
        let ty = query(&key);
        cache.insert(key, (ty, now));
        ty
    }

    pub(super) fn drive_type(root: &str) -> u32 {
        CACHE.with(|c| {
            let mut map = c.borrow_mut();
            get(&mut map, root, Instant::now(), |key| {
                let wide = super::to_wide(key);
                unsafe {
                    windows::Win32::Storage::FileSystem::GetDriveTypeW(windows::core::PCWSTR(
                        wide.as_ptr(),
                    ))
                }
            })
        })
    }

    // Prefix-probe cache: same batch-reuse rationale as the drive type — a
    // batch scan probes the same directory prefixes thousands of times, and
    // each miss was a `GetFileAttributesW`. Only stable topology outcomes
    // (Safe/Reparse/Missing) are cached; `Error` is transient by nature and
    // always re-queried. 30s TTL bounds a reparse-point created mid-batch.
    // These probes gate read-side classification, never the delete path.
    thread_local! {
        static PROBE_CACHE: RefCell<HashMap<String, (super::PathProbe, Instant)>> =
            RefCell::new(HashMap::new());
    }

    /// Testable core of the probe cache. `None` from the query means a
    /// transient error: not cached.
    pub(super) fn cached_probe<F: FnOnce(&str) -> Option<super::PathProbe>>(
        cache: &mut HashMap<String, (super::PathProbe, Instant)>,
        prefix: &str,
        now: Instant,
        query: F,
    ) -> super::PathProbe {
        let key = prefix.to_lowercase();
        if let Some(&(probe, stamped)) = cache.get(&key) {
            if now.duration_since(stamped) < TTL {
                return probe;
            }
        }
        let Some(probe) = query(&key) else {
            return super::PathProbe::Error;
        };
        cache.insert(key, (probe, now));
        probe
    }

    pub(super) fn probe(prefix: &str) -> super::PathProbe {
        PROBE_CACHE.with(|c| {
            let mut map = c.borrow_mut();
            cached_probe(&mut map, prefix, Instant::now(), |key| {
                let wide = super::to_wide(key);
                let attrs = unsafe { GetFileAttributesW(PCWSTR(wide.as_ptr())) };
                if attrs != INVALID_FILE_ATTRIBUTES {
                    if attrs & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
                        Some(super::PathProbe::Reparse)
                    } else {
                        Some(super::PathProbe::Safe)
                    }
                } else {
                    match unsafe { GetLastError().0 } {
                        2 | 3 => Some(super::PathProbe::Missing),
                        _ => None,
                    }
                }
            })
        })
    }
}

/// True only for an absolute path on a local volume with no reparse point in
/// its existing prefix chain. Registry-controlled read probes (icons, sizes,
/// Explorer) must not touch UNC/device/verbatim shares or mapped drives,
/// otherwise rendering a list can trigger SMB/WebDAV authentication. Local
/// junctions are conservatively refused too, so a later component is never
/// opened through a redirection whose target could be remote.
pub fn is_local_drive_path(raw: &str) -> bool {
    #[cfg(windows)]
    {
        const DRIVE_REMOVABLE: u32 = 2;
        const DRIVE_FIXED: u32 = 3;
        const DRIVE_REMOTE: u32 = 4;
        const DRIVE_CDROM: u32 = 5;
        const DRIVE_RAMDISK: u32 = 6;

        is_local_drive_path_with(
            raw,
            |root| {
                let drive_type = drive_cache::drive_type(root);
                drive_type != DRIVE_REMOTE
                    && matches!(
                        drive_type,
                        DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_RAMDISK | DRIVE_CDROM
                    )
            },
            drive_cache::probe,
        )
    }
    #[cfg(not(windows))]
    {
        is_local_drive_path_with(raw, |_| true, |_| PathProbe::Safe)
    }
}

/// The single definition of "these two paths name the same thing".
///
/// Four call sites used to carry their own copy of this logic
/// (`scan_allow::normalize`, `orphans::normalize_orphan_key`,
/// `regops::normalize_path_entry`, `safety::path_utf8_lower`). Three of them were
/// byte-for-byte identical, and none of those three stripped Win32's per-segment
/// trailing dots and spaces — the one property that decides whether
/// `C:\Windows.`, `C:\Windows ` and `c:\windows` collide.
///
/// The consequence was fail-closed by luck rather than by design: a scan that
/// reported `C:\Foo\Bar.` authorized the key `c:\foo\bar.`, so the delete request
/// for `C:\Foo\Bar` was refused — the user is told an item exists and then cannot
/// remove it. The reverse direction is worse to reason about, because the red-line
/// checks in `safety` *do* strip those characters while the allow-list did not, so
/// the two halves of the gate disagreed about what a path even was. Unifying them
/// makes that agreement intentional.
///
/// `None` on non-UTF-8 input: a path we cannot name is a path we must not match.
pub fn path_key(p: &Path) -> Option<String> {
    let raw = p.to_str()?;
    let slashed = raw.replace('/', "\\");
    let unquoted = slashed.trim().trim_matches('"');
    let lowered = unquoted.to_lowercase();
    let body = lowered.trim_end_matches('\\');
    // `.` and `..` are kept verbatim so traversal checks still see them; every
    // other segment is trimmed the way Win32 trims it when resolving.
    let key = body
        .split('\\')
        .map(|seg| {
            if seg == "." || seg == ".." {
                seg
            } else {
                seg.trim_end_matches(['.', ' '])
            }
        })
        .collect::<Vec<_>>()
        .join("\\");
    if key.is_empty() {
        None
    } else {
        Some(key)
    }
}

/// Cluster size on the local drive containing a pinned ordinary path.
#[cfg(windows)]
pub(crate) fn local_allocation_unit(path: &Path) -> Option<u64> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceW;

    let root = to_wide(path.ancestors().last()?.to_str()?);
    let mut sectors = 0;
    let mut bytes = 0;
    unsafe {
        GetDiskFreeSpaceW(
            PCWSTR(root.as_ptr()),
            Some(&mut sectors),
            Some(&mut bytes),
            None,
            None,
        )
    }
    .ok()?;
    let unit = u64::from(sectors) * u64::from(bytes);
    (unit > 0).then_some(unit)
}

/// Bytes currently available to the calling user on this path's volume.
#[cfg(windows)]
pub(crate) fn available_space_bytes(path: &Path) -> Option<u64> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let wide = to_wide(path.to_str()?);
    let mut free = 0;
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut free), None, None) }
        .ok()
        .map(|_| free)
}

/// Shared `to_wide` for Windows APIs.
#[cfg(windows)]
pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Names passed as PCWSTR must have exactly the same extent as policy input.
pub fn validate_native_name(name: &str) -> Result<(), String> {
    if name.contains('\0') {
        return Err(crate::error::safety_err("native name contains NUL").to_ipc());
    }
    Ok(())
}

#[cfg(windows)]
pub fn to_wide_name(name: &str) -> Result<Vec<u16>, String> {
    validate_native_name(name)?;
    Ok(to_wide(name))
}

/// Decode a REG_SZ / REG_EXPAND_SZ UTF-16LE blob, trimming the trailing NUL.
#[cfg(windows)]
pub fn wstring_from_reg_data(data: &[u8]) -> String {
    if data.len() < 2 {
        return String::new();
    }
    let mut u16s: Vec<u16> = Vec::with_capacity(data.len() / 2);
    let mut i = 0;
    while i + 1 < data.len() {
        u16s.push(u16::from_le_bytes([data[i], data[i + 1]]));
        i += 2;
    }
    while u16s.last().copied() == Some(0) {
        u16s.pop();
    }
    String::from_utf16_lossy(&u16s)
}

/// Whether a candidate directory holds any payload worth cleaning.
///
/// Registry-driven cache scanners select directories by *name* (e.g. any
/// `*-updater` under LocalAppData). An updater leaves its directory behind as an
/// empty shell once it has applied its update, so a name match alone reports
/// dozens of 0 KB rows the user cannot act on. A directory counts as non-empty
/// only when it contains a regular file, directly or in a descendant subtree —
/// empty subdirectories are still an empty shell.
///
/// Keep uncertain rows for the normal ownership and deletion checks. Bound
/// the entire tree as well as each directory, including queued empty shells.
pub fn dir_has_payload(root: &Path, max_entries: usize, max_depth: usize) -> bool {
    payload_with_budget(
        root,
        max_entries,
        max_depth,
        crate::dirsize::SIZE_WALK_ENTRY_BUDGET as usize,
    )
}

fn payload_with_budget(
    root: &Path,
    max_entries: usize,
    max_depth: usize,
    mut remaining: usize,
) -> bool {
    let stopped = || {
        crate::scan_task::cancelled() || crate::executor::scoped_cleanup_cancelled() == Some(true)
    };
    let mut level = vec![root.to_path_buf()];
    for _ in 0..=max_depth {
        let mut next = Vec::new();
        for dir in level {
            if stopped() {
                return true;
            }
            let Ok(mut rd) = std::fs::read_dir(&dir) else {
                return true;
            };
            #[cfg(test)]
            crate::scan_task::enumeration_probe::observed("directory");
            for seen in 0.. {
                if stopped() {
                    return true;
                }
                let Some(entry) = rd.next() else {
                    break;
                };
                #[cfg(test)]
                crate::scan_task::enumeration_probe::observed("payload");
                if stopped() || seen >= max_entries || remaining == 0 {
                    return true;
                }
                remaining -= 1;
                let Ok(entry) = entry else {
                    return true;
                };
                let Ok(meta) = entry.metadata() else {
                    return true;
                };
                if is_reparse_metadata(&meta) {
                    continue;
                }
                if meta.is_dir() {
                    next.push(entry.path());
                } else if meta.is_file() && meta.len() > 0 {
                    return true;
                }
            }
        }
        if next.is_empty() {
            return false;
        }
        level = next;
    }
    true
}

/// Sibling temp name for an atomic replace.
///
/// The name deliberately does **not** embed the destination file name: Windows
/// caps one path component at 255 UTF-16 units, and appending
/// `.<pid>.<nonce>.tmp` to an already-truncated 255-unit backup name made the
/// temp component invalid — the exact failure this naming rule prevents.
/// pid + counter keeps the name unique across processes and threads, and it
/// stays in the destination directory so the rename remains atomic.
pub fn atomic_tmp_path(p: &Path) -> PathBuf {
    static NONCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nonce = NONCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    p.with_file_name(format!(".remova-tmp-{}-{nonce}", std::process::id()))
}

pub(crate) fn create_atomic_tmp(p: &Path) -> std::io::Result<(PathBuf, std::fs::File)> {
    create_atomic_tmp_with(|| atomic_tmp_path(p))
}

fn create_atomic_tmp_with(
    mut next_path: impl FnMut() -> PathBuf,
) -> std::io::Result<(PathBuf, std::fs::File)> {
    for _ in 0..32 {
        let tmp = next_path();
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(file) => return Ok((tmp, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "temporary file collisions",
    ))
}

/// Rename over an existing file, retrying the two transient Windows failures.
///
/// Antivirus/indexers open a just-written file for a moment, and `rename` then
/// fails with `ERROR_SHARING_VIOLATION` (32) or `ERROR_ACCESS_DENIED` (5) even
/// though nothing in this process holds it. The bounded retry keeps the atomic
/// replace atomic while surviving that scan window; every other error is
/// returned immediately.
fn rename_with_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    retry_file_operation(true, || std::fs::rename(from, to))
}

fn retry_file_operation<T>(
    retry_access_denied: bool,
    mut operation: impl FnMut() -> std::io::Result<T>,
) -> std::io::Result<T> {
    for delay in [5, 10, 20, 40, 80, 160, 320] {
        match operation() {
            Err(error)
                if cfg!(windows)
                    && (error.raw_os_error() == Some(32)
                        || (retry_access_denied && error.raw_os_error() == Some(5))) =>
            {
                std::thread::sleep(std::time::Duration::from_millis(delay));
            }
            result => return result,
        }
    }
    operation()
}

/// Write bytes to a unique tmp sibling, fsync, then rename over `p` — a
/// crash mid-write never tears `p`, and a failed write leaves no tmp.
pub fn write_bytes_atomic(p: &Path, bytes: &[u8]) -> std::io::Result<()> {
    publish_bytes(p, p, bytes, rename_with_retry)
}

/// The caller holds the index and its ancestors. Stage next to the index
/// on the same volume, so even a crash after sync cannot consume another
/// entry in the bounded record set. Never replace a concurrent first claim.
pub(crate) fn write_index_record(p: &Path, bytes: &[u8], replace: bool) -> std::io::Result<()> {
    let index = p
        .parent()
        .ok_or_else(|| std::io::Error::other("missing record directory"))?;
    if replace {
        return publish_bytes(p, index, bytes, rename_with_retry);
    }
    publish_bytes(p, index, bytes, |from, to| {
        #[cfg(windows)]
        {
            use windows::core::PCWSTR;
            use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH};
            let from = wide_path_for_security(from);
            let to = wide_path_for_security(to);
            unsafe {
                MoveFileExW(
                    PCWSTR(from.as_ptr()),
                    PCWSTR(to.as_ptr()),
                    MOVEFILE_WRITE_THROUGH,
                )
            }
            .map_err(std::io::Error::from)
        }
        #[cfg(not(windows))]
        {
            std::fs::hard_link(from, to)?;
            std::fs::remove_file(from)
        }
    })
}

#[cfg(all(test, windows))]
thread_local! {
    static INTERRUPT_RENAME: std::cell::Cell<bool> = const {std::cell::Cell::new(false)};
}

#[cfg(all(test, windows))]
pub(crate) fn interrupt_publication(operation: impl FnOnce() + std::panic::UnwindSafe) -> PathBuf {
    INTERRUPT_RENAME.set(true);
    let result = std::panic::catch_unwind(operation);
    INTERRUPT_RENAME.set(false);
    let failure = result.expect_err("the write never reached the publication point");
    *failure
        .downcast::<PathBuf>()
        .unwrap_or_else(|other| std::panic::resume_unwind(other))
}

fn publish_bytes(
    p: &Path,
    temporary_sibling_of: &Path,
    bytes: &[u8],
    publish: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    use std::io::Write as _;
    let (tmp, mut f) = create_atomic_tmp(temporary_sibling_of)?;
    let result = (|| -> std::io::Result<()> {
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        #[cfg(all(test, windows))]
        if INTERRUPT_RENAME.replace(false) {
            std::panic::panic_any(tmp.clone());
        }
        publish(&tmp, p)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests;
