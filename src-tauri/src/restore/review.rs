//! A whole-session confirmation stays independent of the expiring member index.
//! Recompute its version on the pinned object after acquiring the writer lock.
//! Idle previews neither retain handles nor prevent automatic retention.
use crate::{
    fsutil::{self, DirPin},
    path_seal,
};
use std::{fs::File, path::Path, sync::OnceLock};

pub(super) const CHANGED: &str = "restore:changed";

fn version(
    path: &Path,
    root: &DirPin,
    sealed: Option<(&path_seal::PathMapSeal, &File)>,
) -> Result<String, String> {
    static EPOCH: OnceLock<String> = OnceLock::new();
    if EPOCH.get().is_none() {
        let _ = EPOCH.set(crate::inventory::token()?);
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or(CHANGED)?;
    let sid = crate::sysops::current_user_sid().ok_or(CHANGED)?;
    let folder = fsutil::object_identity(root).map_err(|_| CHANGED)?;
    let proof = match sealed {
        Some((seal, file)) => Some((fsutil::object_identity(file).map_err(|_| CHANGED)?, seal)),
        None => None,
    };
    let bytes = serde_json::to_vec(&(EPOCH.get().ok_or(CHANGED)?, sid, name, folder, proof))
        .map_err(|_| CHANGED)?;
    let stamp = path_seal::map_digest(&bytes);
    if stamp.is_empty() {
        return Err(CHANGED.into());
    }
    Ok(stamp)
}

pub(super) fn empty(path: &Path, root: &DirPin) -> Result<String, String> {
    version(path, root, None)
}

pub(super) fn empty_listing(path: &Path) -> Option<String> {
    let pins = fsutil::pin_local_scan_path(path).ok()?;
    if super::session_status(path) != super::SessionStatus::Unsealed {
        return None;
    }
    empty(path, pins.last()?).ok()
}

/// Hold the same authenticated seal through the operation, including the
/// interval in which the deletion code reopens the root for DELETE access.
pub(super) fn sealed(
    path: &Path,
    root: &DirPin,
    verified: &path_seal::PathMapSeal,
    expected: Option<&str>,
) -> Result<(String, File), String> {
    let (seal, file) = path_seal::hold_verified_seal(path).map_err(|_| CHANGED)?;
    if &seal != verified {
        return Err(CHANGED.into());
    }
    let stamp = version(path, root, Some((&seal, &file)))?;
    if expected.is_some_and(|value| value != stamp) {
        return Err(CHANGED.into());
    }
    Ok((stamp, file))
}
