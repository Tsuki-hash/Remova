//! The window flow has one writable source: a direct current-user Run value.
//! Keep complete bytes natively; never infer an identity from ManageItem.detail.
use crate::{fsutil, inventory, regops, regscan, scan_task};
use serde::Serialize;
use std::path::Path;

const RUN: &str = r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
type Raw = (Vec<u8>, u32);
type Identity = (u64, [u8; 16]);
type Read = Result<Option<Raw>, &'static str>;
#[derive(Clone, Debug, PartialEq, Eq)]
struct Snapshot {
    name: String,
    command: Raw,
    approved: Option<Raw>,
    enabled: bool,
}
pub(crate) struct Permit {
    expected: Snapshot,
    pub id: String,
}
#[derive(Serialize)]
pub(crate) struct Entry {
    id: Option<String>,
    label: String,
    enabled: Option<bool>,
    reason: Option<&'static str>,
}
#[derive(Serialize, Default)]
pub(crate) struct Listing {
    entries: Vec<Entry>,
    limited: bool,
    missing: usize,
    denied: usize,
    invalid: usize,
    legacy: usize,
}
trait Source {
    fn names(&self) -> Result<Vec<String>, ()>;
    fn read(&self, key: &str, name: &str) -> Read;
    fn write(&self, name: &str, enabled: bool) -> Result<(), ()>;
}
struct Registry;
impl Source for Registry {
    fn names(&self) -> Result<Vec<String>, ()> {
        regscan::snapshot_names(RUN).map(|v| v.1).map_err(|_| ())
    }
    fn read(&self, key: &str, name: &str) -> Read {
        regops::read_reg_value_bytes(key, name).map_err(|_| "denied")
    }
    fn write(&self, name: &str, enabled: bool) -> Result<(), ()> {
        super::write_startup_approved(RUN, name, enabled).map_err(|_| ())
    }
}
fn command(raw: &Raw) -> Result<String, &'static str> {
    if !matches!(raw.1, 1 | 2) || raw.0.len() > 65534 || !raw.0.len().is_multiple_of(2) {
        return Err("invalid");
    }
    let mut data = raw
        .0
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .collect::<Vec<_>>();
    if data.last() == Some(&0) {
        data.pop();
    }
    if data.contains(&0) || data.is_empty() {
        return Err("invalid");
    }
    let text = String::from_utf16(&data).map_err(|_| "invalid")?;
    let text = if raw.1 == 2 {
        regops::expand_env_string(&text)
    } else {
        text
    };
    let text = text.trim();
    let exe = if let Some(t) = text.strip_prefix('"') {
        let (path, args) = t.split_once('"').ok_or("invalid")?;
        if !args.is_empty() && !args.starts_with([' ', '\t']) {
            return Err("invalid");
        }
        path
    } else {
        text.split([' ', '\t']).next().ok_or("invalid")?
    };
    if exe.contains(['"', '%', '\r', '\n']) || !exe.to_ascii_lowercase().ends_with(".exe") {
        return Err("invalid");
    }
    Ok(exe.into())
}
fn direct(raw: &Raw, path: &str, file: Identity) -> Result<bool, &'static str> {
    let exe = command(raw)?;
    if inventory::normalized(&exe) != inventory::normalized(path) {
        return Ok(false);
    }
    let pins = fsutil::pin_local_scan_path(Path::new(&exe)).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "missing"
        } else {
            "denied"
        }
    })?;
    let pin = pins.last().ok_or("invalid")?;
    Ok(fsutil::object_identity(pin).map_err(|_| "denied")? == file)
}
fn read_approval(source: &impl Source, name: &str, command: Raw) -> Result<Snapshot, &'static str> {
    let approved = source.read(super::startup_approved_key_for(RUN).ok_or("invalid")?, name)?;
    let enabled = match &approved {
        None => true,
        Some((bytes, 3)) if bytes.len() == 12 && bytes[1..4] == [0, 0, 0] => match bytes[0] {
            2 => true,
            3 => false,
            _ => return Err("invalid"),
        },
        _ => return Err("invalid"),
    };
    Ok(Snapshot {
        name: name.into(),
        command,
        approved,
        enabled,
    })
}
fn query(
    source: &impl Source,
    path: &str,
    file: Identity,
) -> Result<(Listing, Vec<Permit>), String> {
    let mut result = Listing::default();
    let mut permits = Vec::new();
    let Ok(names) = source.names() else {
        result.denied = 1;
        return Ok((result, permits));
    };
    result.limited = names.len() > 1024;
    for name in names.into_iter().take(1024) {
        if scan_task::cancelled() {
            return Err("scan:cancelled".into());
        }
        let raw = match source.read(RUN, &name) {
            Ok(Some(raw)) => raw,
            Ok(None) => {
                result.missing += 1;
                continue;
            }
            Err(_) => {
                result.denied += 1;
                continue;
            }
        };
        match direct(&raw, path, file) {
            Ok(false) => continue,
            Ok(true) => {}
            Err("denied") => {
                result.denied += 1;
                continue;
            }
            Err("missing") => {
                result.missing += 1;
                continue;
            }
            Err(_) => {
                result.invalid += 1;
                continue;
            }
        }
        if name.to_ascii_lowercase().ends_with(".remova-disabled") {
            result.legacy += 1;
            continue;
        }
        if name.trim().is_empty() || name.chars().any(char::is_control) {
            result.invalid += 1;
            continue;
        }
        match read_approval(source, &name, raw) {
            Ok(expected) => {
                let id = inventory::token()?;
                result.entries.push(Entry {
                    id: Some(id.clone()),
                    label: name,
                    enabled: Some(expected.enabled),
                    reason: None,
                });
                permits.push(Permit { expected, id });
            }
            Err(reason) => {
                if reason == "denied" {
                    result.denied += 1;
                } else {
                    result.invalid += 1;
                }
                result.entries.push(Entry {
                    id: None,
                    label: name,
                    enabled: None,
                    reason: Some(reason),
                });
            }
        }
    }
    Ok((result, permits))
}
pub(crate) fn lookup(path: &str, file: Identity) -> Result<(Listing, Vec<Permit>), String> {
    query(&Registry, path, file)
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outcome {
    Verified,
    Changed,
    Denied,
    Missing,
    Invalid,
    Unchanged,
    Unconfirmed,
}
fn read_exact(source: &impl Source, prior: &Snapshot) -> Result<Snapshot, &'static str> {
    let command = source.read(RUN, &prior.name)?.ok_or("missing")?;
    read_approval(source, &prior.name, command)
}
fn change(
    source: &impl Source,
    permit: Permit,
    enabled: bool,
    valid: impl Fn() -> bool,
) -> Outcome {
    // Serialize with all other management writes. No nested call to set_startup_enabled.
    let _guard = super::lock_manage();
    let expected = permit.expected;
    if enabled == expected.enabled || super::allow_manage_reg_write(RUN, false).is_err() {
        return Outcome::Invalid;
    }
    let before = match read_exact(source, &expected) {
        Err("denied") => return Outcome::Denied,
        Err("missing") => return Outcome::Missing,
        Err(_) => return Outcome::Invalid,
        Ok(before) => before,
    };
    if before != expected || !valid() || super::ensure_writable().is_err() {
        return Outcome::Changed;
    }
    let written = source.write(&expected.name, enabled);
    let Ok(after) = read_exact(source, &expected) else {
        return Outcome::Unconfirmed;
    };
    if after.command != expected.command || !valid() {
        return Outcome::Unconfirmed;
    }
    if written.is_ok() && after.enabled == enabled && after.approved.is_some() {
        Outcome::Verified
    } else if written.is_err() && after == expected {
        Outcome::Unchanged
    } else {
        Outcome::Unconfirmed
    }
}
pub(crate) fn apply(permit: Permit, enabled: bool, valid: impl Fn() -> bool) -> Outcome {
    change(&Registry, permit, enabled, valid)
}

#[cfg(test)]
mod tests;
