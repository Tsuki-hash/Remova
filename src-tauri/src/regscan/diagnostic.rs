//! Prefix-preserving reads for diagnostics only. Destructive preflights and
//! snapshots continue to require a complete result.
use super::*;

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub(crate) struct Stop {
    pub(crate) at: u32,
    pub(crate) reason: &'static str,
}
pub(crate) struct Reading<T> {
    pub(crate) items: Vec<T>,
    pub(crate) stop: Option<Stop>,
}
impl<T> Reading<T> {
    pub(crate) fn failed(reason: &'static str) -> Self {
        Self {
            items: vec![],
            stop: Some(Stop { at: 0, reason }),
        }
    }
}
pub(crate) fn diagnostic_read<T>(
    limit: u32,
    mut next: impl FnMut(u32) -> Result<Option<T>, &'static str>,
) -> Reading<T> {
    let mut items = vec![];
    for at in 0..limit {
        let result = if crate::scan_task::cancelled() {
            Err("cancelled")
        } else {
            next(at)
        };
        match result {
            Ok(Some(item)) => items.push(item),
            Ok(None) => return Reading { items, stop: None },
            Err(reason) => {
                return Reading {
                    items,
                    stop: Some(Stop { at, reason }),
                }
            }
        }
    }
    Reading {
        items,
        stop: Some(Stop {
            at: limit,
            reason: "limit",
        }),
    }
}

/// Map the original error without confusing a disappeared entry, an
/// oversized field or a failed read with an access check.
pub(crate) fn read_failure(error: WIN32_ERROR) -> &'static str {
    use windows::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_CANCELLED, ERROR_INSUFFICIENT_BUFFER, ERROR_KEY_DELETED,
    };
    match error {
        ERROR_ACCESS_DENIED => "denied",
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND | ERROR_KEY_DELETED => "changed",
        ERROR_MORE_DATA | ERROR_INSUFFICIENT_BUFFER => "limit",
        ERROR_CANCELLED => "cancelled",
        _ => "unreadable",
    }
}

fn open(key: &str) -> Result<Option<HKEY>, &'static str> {
    let (hive, sub, access) = if let Some(sub) = key.strip_prefix("HKCU32\\") {
        (HKEY_CURRENT_USER, sub.to_owned(), KEY_WOW64_32KEY)
    } else {
        parse_alias(key).ok_or("invalid")?
    };
    let sub = crate::fsutil::to_wide_name(&sub).map_err(|_| "invalid")?;
    let mut handle = HKEY::default();
    let opened = unsafe {
        RegOpenKeyExW(
            hive,
            PCWSTR(sub.as_ptr()),
            0,
            KEY_READ | access,
            &mut handle,
        )
    };
    match opened {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(None),
        ERROR_SUCCESS => Ok(Some(handle)),
        error => Err(read_failure(error)),
    }
}

pub(crate) fn diagnostic_names(
    key: &str,
    values: bool,
    limit: u32,
    stopped: impl Fn() -> bool,
) -> Reading<String> {
    let root = match open(key) {
        Ok(Some(handle)) => handle,
        Ok(None) => {
            return Reading {
                items: vec![],
                stop: None,
            }
        }
        Err(reason) => return Reading::failed(reason),
    };
    let mut buf = vec![0u16; if values { 16_384 } else { 256 }];
    let result = diagnostic_read(limit.min(10_000), |i| {
        if stopped() {
            return Err("timeout");
        }
        let mut len = buf.len() as u32;
        let name = windows::core::PWSTR(buf.as_mut_ptr());
        let status = unsafe {
            if values {
                RegEnumValueW(root, i, name, &mut len, None, None, None, None)
            } else {
                RegEnumKeyExW(
                    root,
                    i,
                    name,
                    &mut len,
                    None,
                    windows::core::PWSTR::null(),
                    None,
                    None,
                )
            }
        };
        match status {
            ERROR_NO_MORE_ITEMS => Ok(None),
            ERROR_SUCCESS => String::from_utf16(&buf[..len as usize])
                .map(Some)
                .map_err(|_| "invalid"),
            error => Err(read_failure(error)),
        }
    });
    unsafe {
        let _ = RegCloseKey(root);
    }
    result
}

#[derive(Clone)]
pub(crate) struct DiagnosticValue {
    pub(crate) text: String,
    pub(crate) identity: Option<String>,
}

// Query the opened key, not just its requested alias. The internal NT key
// name (which may include a SID) never crosses the IPC boundary.
fn key_identity(key: HKEY) -> Option<String> {
    use windows::Wdk::System::Registry::{KeyNameInformation, NtQueryKey};
    use windows::Win32::Foundation::HANDLE;
    let mut words = [0u32; 1024];
    let mut bytes = 0;
    let status = unsafe {
        NtQueryKey(
            HANDLE(key.0),
            KeyNameInformation,
            Some(words.as_mut_ptr().cast()),
            std::mem::size_of_val(&words) as u32,
            &mut bytes,
        )
    };
    if status.is_err()
        || bytes < 4
        || words[0] == 0
        || !words[0].is_multiple_of(2)
        || words[0] > bytes - 4
    {
        return None;
    }
    let raw = unsafe {
        std::slice::from_raw_parts(words[1..].as_ptr().cast::<u16>(), (words.len() - 1) * 2)
    };
    String::from_utf16(raw.get(..(words[0] / 2) as usize)?)
        .ok()
        .map(|s| s.to_lowercase())
}

pub(crate) fn diagnostic_value(
    key: &str,
    name: &str,
) -> Result<Option<DiagnosticValue>, &'static str> {
    use windows::Win32::System::Registry::RegQueryValueExW;
    let name = crate::fsutil::to_wide_name(name).map_err(|_| "invalid")?;
    if crate::scan_task::cancelled() {
        return Err("cancelled");
    }
    let Some(root) = open(key)? else {
        return Ok(None);
    };
    let result = query_value(|data, len, ty| unsafe {
        RegQueryValueExW(
            root,
            PCWSTR(name.as_ptr()),
            None,
            Some(ty),
            Some(data.as_mut_ptr().cast()),
            Some(len),
        )
    })
    .map(|value| {
        value.map(|text| DiagnosticValue {
            text,
            identity: if crate::scan_task::cancelled() {
                None
            } else {
                key_identity(root)
            },
        })
    });
    unsafe {
        let _ = RegCloseKey(root);
    }
    result
}

use windows::Win32::{Foundation::WIN32_ERROR, System::Registry::REG_VALUE_TYPE};
fn query_value(
    mut query: impl FnMut(&mut [u16], &mut u32, &mut REG_VALUE_TYPE) -> WIN32_ERROR,
) -> Result<Option<String>, &'static str> {
    let mut text = vec![0u16; 512];
    let mut size = (text.len() * 2) as u32;
    let mut ty = REG_VALUE_TYPE(0);
    if crate::scan_task::cancelled() {
        return Err("cancelled");
    }
    let mut status = query(&mut text, &mut size, &mut ty);
    if crate::scan_task::cancelled() {
        return Err("cancelled");
    }
    if status == ERROR_MORE_DATA && size <= 65_536 {
        text.resize((size as usize).div_ceil(2), 0);
        if crate::scan_task::cancelled() {
            return Err("cancelled");
        }
        status = query(&mut text, &mut size, &mut ty);
        if crate::scan_task::cancelled() {
            return Err("cancelled");
        }
    }
    if status == ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND {
        return Ok(None);
    }
    if status != ERROR_SUCCESS {
        return Err(read_failure(status));
    }
    if !matches!(ty, REG_SZ | REG_EXPAND_SZ) || !size.is_multiple_of(2) {
        return Err("invalid");
    }
    let raw = text.get(..size as usize / 2).ok_or("invalid")?;
    let raw = raw.strip_suffix(&[0]).unwrap_or(raw);
    if raw.contains(&0) {
        return Err("invalid");
    }
    String::from_utf16(raw).map(Some).map_err(|_| "invalid")
}

#[test]
fn diagnostic_value_retains_the_read_failure_and_stops_before_retry() {
    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_INVALID_DATA, ERROR_KEY_DELETED};
    for (error, expected) in [
        (ERROR_ACCESS_DENIED, "denied"),
        (ERROR_MORE_DATA, "limit"),
        (ERROR_KEY_DELETED, "changed"),
        (ERROR_INVALID_DATA, "unreadable"),
    ] {
        assert_eq!(query_value(|_, _, _| error), Err(expected));
    }
}

#[test]
fn diagnostic_query_rechecks_cancellation_before_resizing() {
    for stop in [false, true] {
        let id = crate::scan_task::begin().unwrap();
        let mut calls = 0;
        let result = crate::scan_task::run_scoped(id, "diagnostic-retry", || {
            query_value(|data, size, ty| {
                calls += 1;
                if calls == 1 {
                    *size = 4096;
                    if stop {
                        assert!(crate::scan_task::cancel(id).unwrap());
                    }
                    return ERROR_MORE_DATA;
                }
                assert_eq!(data.len(), 2048);
                data[0] = 65;
                *size = 2;
                *ty = REG_SZ;
                ERROR_SUCCESS
            })
        });
        if stop {
            assert_eq!(result.unwrap_err(), "scan:cancelled");
            assert_eq!(calls, 1);
        } else {
            assert_eq!(result.unwrap().unwrap().as_deref(), Some("A"));
            assert_eq!(calls, 2);
        }
        assert!(crate::scan_task::progress(id).is_none());
    }
}
