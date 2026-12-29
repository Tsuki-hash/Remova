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
        _ => Err("denied"),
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
            _ => Err("denied"),
        }
    });
    unsafe {
        let _ = RegCloseKey(root);
    }
    result
}
