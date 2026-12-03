//! Compare the native backup streams through already-open file handles.
//! https://learn.microsoft.com/windows/win32/api/winbase/nf-winbase-backupread

use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use windows::Win32::Foundation::{
    ERROR_HANDLE_EOF, ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER,
    ERROR_MORE_DATA, ERROR_NOT_SUPPORTED, HANDLE,
};
use windows::Win32::Storage::FileSystem::{
    BackupRead, BackupWrite, FileBasicInfo, FileStreamInfo, GetFileInformationByHandleEx,
    GetVolumeInformationByHandleW, SetFileInformationByHandle, FILE_BASIC_INFO,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_STREAM_INFO,
};

pub(super) fn is_compressed(metadata: &std::fs::Metadata) -> bool {
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_COMPRESSED;
    metadata.file_attributes() & FILE_ATTRIBUTE_COMPRESSED.0 != 0
}

pub(super) fn case_sensitive(handle: std::os::windows::io::RawHandle) -> io::Result<bool> {
    use windows::Win32::Storage::FileSystem::FileCaseSensitiveInfo;
    // FILE_CASE_SENSITIVE_INFO contains a single ULONG flags field.
    let mut flags = 0u32;
    match unsafe {
        GetFileInformationByHandleEx(
            HANDLE(handle),
            FileCaseSensitiveInfo,
            std::ptr::from_mut(&mut flags).cast(),
            std::mem::size_of_val(&flags) as u32,
        )
    } {
        Ok(()) => Ok(flags != 0),
        Err(error) if error.code() == ERROR_INVALID_PARAMETER.to_hresult() => Ok(false),
        Err(error) => Err(io::Error::other(error)),
    }
}

pub(super) fn open(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(1) // FILE_SHARE_READ
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    if super::meta_is_reparse(&file.metadata()?) {
        return Err(io::Error::other(
            "migration comparison refused a reparse point",
        ));
    }
    Ok(file)
}

struct BackupReader {
    file: File,
    context: *mut std::ffi::c_void,
}

impl BackupReader {
    fn new(file: File) -> Self {
        Self {
            file,
            context: std::ptr::null_mut(),
        }
    }

    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let mut read = 0;
        // A synchronous file handle is held by this reader. Its context is
        // initialized once and released with the documented abort call.
        unsafe {
            BackupRead(
                HANDLE(self.file.as_raw_handle()),
                buffer,
                &mut read,
                false,
                false,
                &mut self.context,
            )
        }
        .map_err(|err| io::Error::other(err.to_string()))?;
        Ok(read as usize)
    }
}

impl Drop for BackupReader {
    fn drop(&mut self) {
        if !self.context.is_null() {
            let mut read = 0;
            let _ = unsafe {
                BackupRead(
                    HANDLE(self.file.as_raw_handle()),
                    &mut [],
                    &mut read,
                    true,
                    false,
                    &mut self.context,
                )
            };
        }
    }
}

// Archive and timestamps may change independently of the user-visible attributes.
const STABLE_ATTRIBUTES: u32 = {
    use windows::Win32::Storage::FileSystem::*;
    FILE_ATTRIBUTE_HIDDEN.0
        | FILE_ATTRIBUTE_SYSTEM.0
        | FILE_ATTRIBUTE_READONLY.0
        | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED.0
};

pub(super) fn copy_directory_attributes(
    source: &File,
    target: &File,
    target_path: &Path,
) -> io::Result<()> {
    use windows::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_NORMAL, FILE_WRITE_ATTRIBUTES,
    };
    let source_attrs = source.metadata()?.file_attributes() & STABLE_ATTRIBUTES;
    let target_attrs = target.metadata()?.file_attributes();
    if source_attrs == target_attrs & STABLE_ATTRIBUTES {
        return Ok(());
    }
    // The comparison handle stays open without delete sharing through the update.
    let writer = OpenOptions::new()
        .access_mode(FILE_WRITE_ATTRIBUTES.0)
        .share_mode(1)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(target_path)?;
    let attrs = source_attrs | (target_attrs & FILE_ATTRIBUTE_ARCHIVE.0);
    let basic = FILE_BASIC_INFO {
        FileAttributes: if attrs == 0 {
            FILE_ATTRIBUTE_NORMAL.0
        } else {
            attrs
        },
        ..Default::default()
    };
    unsafe {
        SetFileInformationByHandle(
            HANDLE(writer.as_raw_handle()),
            FileBasicInfo,
            std::ptr::from_ref(&basic).cast(),
            std::mem::size_of_val(&basic) as u32,
        )
    }
    .map_err(io::Error::other)?;
    if target.metadata()?.file_attributes() & STABLE_ATTRIBUTES != source_attrs {
        return Err(io::Error::other("migration directory attributes differ"));
    }
    Ok(())
}

pub(super) fn equal(left: File, right: File) -> io::Result<bool> {
    let left_metadata = left.metadata()?;
    let right_metadata = right.metadata()?;
    if left_metadata.file_attributes() & STABLE_ATTRIBUTES
        != right_metadata.file_attributes() & STABLE_ATTRIBUTES
        || is_compressed(&left_metadata) != is_compressed(&right_metadata)
        || (left_metadata.is_dir()
            && case_sensitive(left.as_raw_handle())? != case_sensitive(right.as_raw_handle())?)
    {
        return Ok(false);
    }
    contents_equal(left, right)
}

pub(super) fn contents_equal(left: File, right: File) -> io::Result<bool> {
    if !super::security::objects_equal(&left, &right)? {
        return Ok(false);
    }
    let mut left = BackupReader::new(left);
    let mut right = BackupReader::new(right);
    let mut left_buffer = [0; 64 * 1024];
    let mut right_buffer = [0; 64 * 1024];
    loop {
        if super::copy_cancelled() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "migrate:cancelled",
            ));
        }
        let a = left.read(&mut left_buffer)?;
        let b = right.read(&mut right_buffer)?;
        if left_buffer[..a] != right_buffer[..b] {
            return Ok(false);
        }
        if a == 0 {
            return Ok(true);
        }
    }
}

pub(super) fn sizes(file: &File, unit: u64) -> io::Result<(u64, u64)> {
    let handle = HANDLE(file.as_raw_handle());
    let allocated = |bytes: u64| bytes.div_ceil(unit).saturating_mul(unit);
    // FILE_STREAM_INFO needs eight-byte alignment. Most files fit one buffer.
    let mut buffer = vec![0u64; 128];
    loop {
        let result = unsafe {
            GetFileInformationByHandleEx(
                handle,
                FileStreamInfo,
                buffer.as_mut_ptr().cast(),
                std::mem::size_of_val(buffer.as_slice()) as u32,
            )
        };
        match result {
            Ok(()) => break,
            Err(error) if error.code() == ERROR_HANDLE_EOF.to_hresult() => return Ok((0, 0)),
            Err(error)
                if [ERROR_MORE_DATA, ERROR_INSUFFICIENT_BUFFER]
                    .iter()
                    .any(|code| error.code() == code.to_hresult())
                    && buffer.len() < 8192 =>
            {
                buffer.resize(buffer.len() * 2, 0);
            }
            Err(error)
                if [
                    ERROR_INVALID_FUNCTION,
                    ERROR_INVALID_PARAMETER,
                    ERROR_NOT_SUPPORTED,
                ]
                .iter()
                .any(|code| error.code() == code.to_hresult()) =>
            {
                let mut flags = 0;
                unsafe {
                    GetVolumeInformationByHandleW(handle, None, None, None, Some(&mut flags), None)
                }
                .map_err(io::Error::other)?;
                const FILE_NAMED_STREAMS: u32 = 0x0004_0000;
                if flags & FILE_NAMED_STREAMS != 0 {
                    return Err(io::Error::other(error));
                }
                let size = file.metadata()?.len();
                return Ok((size, allocated(size)));
            }
            Err(error) => return Err(io::Error::other(error)),
        }
    }

    let mut logical = 0u64;
    let mut allocation = 0u64;
    let mut offset = 0usize;
    loop {
        let entry = unsafe { &*buffer.as_ptr().add(offset).cast::<FILE_STREAM_INFO>() };
        let bytes = u64::try_from(entry.StreamSize).map_err(io::Error::other)?;
        logical = logical.saturating_add(bytes);
        allocation = allocation.saturating_add(allocated(bytes));
        let next = entry.NextEntryOffset as usize;
        if next == 0 {
            return Ok((logical, allocation));
        }
        let header_words = std::mem::size_of::<FILE_STREAM_INFO>() / 8;
        if !next.is_multiple_of(8)
            || next / 8 < header_words
            || offset + next / 8 + header_words > buffer.len()
        {
            return Err(io::Error::other("invalid file stream inventory"));
        }
        offset += next / 8;
    }
}

struct BackupWriter<'a> {
    file: &'a File,
    context: *mut std::ffi::c_void,
}

impl Drop for BackupWriter<'_> {
    fn drop(&mut self) {
        if !self.context.is_null() {
            let _ = unsafe {
                BackupWrite(
                    HANDLE(self.file.as_raw_handle()),
                    &[],
                    &mut 0,
                    true,
                    false,
                    &mut self.context,
                )
            };
        }
    }
}

pub(super) fn copy(source: File, target: &File, cancelled: impl Fn(i64) -> bool) -> io::Result<()> {
    let mut metadata = FILE_BASIC_INFO::default();
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(source.as_raw_handle()),
            FileBasicInfo,
            std::ptr::from_mut(&mut metadata).cast(),
            std::mem::size_of_val(&metadata) as u32,
        )
    }
    .map_err(io::Error::other)?;
    let mut reader = BackupReader::new(source);
    let mut writer = BackupWriter {
        file: target,
        context: std::ptr::null_mut(),
    };
    let mut buffer = [0; 64 * 1024];
    let mut transferred = 0i64;
    loop {
        if cancelled(transferred) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "migrate:cancelled",
            ));
        }
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        let mut written = 0;
        unsafe {
            BackupWrite(
                HANDLE(target.as_raw_handle()),
                &buffer[..count],
                &mut written,
                false,
                false,
                &mut writer.context,
            )
        }
        .map_err(io::Error::other)?;
        if written as usize != count {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "incomplete backup stream write",
            ));
        }
        transferred = transferred.saturating_add(i64::from(written));
    }
    drop(writer);
    unsafe {
        SetFileInformationByHandle(
            HANDLE(target.as_raw_handle()),
            FileBasicInfo,
            std::ptr::from_ref(&metadata).cast(),
            std::mem::size_of_val(&metadata) as u32,
        )
    }
    .map_err(io::Error::other)?;
    Ok(())
}
