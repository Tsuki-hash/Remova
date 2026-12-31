use crate::scanner::CleanupItem;
use std::collections::BTreeMap;
use std::io;
use std::path::Path;

#[cfg(windows)]
use crate::scanner::ItemKind;

pub(super) enum FilesystemDeleteError {
    Inspection(io::Error),
    Unverified(String),
    ScanChanged,
    PartialRemoval(Option<Box<Self>>),
    Refused(&'static str),
    BackupUnavailable(io::Error),
    Io(io::Error),
}

// File handles can surface either std::io errors or wrapped Windows HRESULTs.
// Read the original code for diagnostics without changing deletion or retry policy.
pub(super) fn file_error_code(error: &io::Error) -> Option<i32> {
    if let Some(code) = error.raw_os_error() {
        return Some(code);
    }
    #[cfg(windows)]
    if let Some(win) = error.get_ref()?.downcast_ref::<windows::core::Error>() {
        let code = win.code().0 as u32;
        return match code {
            0xD000_0022 => Some(5),                // STATUS_ACCESS_DENIED
            0xD000_0043 => Some(32),               // STATUS_SHARING_VIOLATION
            0xD000_0054 | 0xD000_0055 => Some(33), // File lock conflict or lock not granted
            _ if code >> 16 == 0x8007 => Some((code & 0xffff) as i32),
            _ => None,
        };
    }
    None
}

impl FilesystemDeleteError {
    pub(super) fn partial(self) -> Self {
        Self::PartialRemoval(Some(Box::new(self)))
    }
}

impl From<io::Error> for FilesystemDeleteError {
    fn from(error: io::Error) -> Self {
        if error
            .get_ref()
            .is_some_and(|e| e.is::<crate::fsutil::RemovalInterrupted>())
        {
            Self::PartialRemoval(None)
        } else {
            Self::Io(error)
        }
    }
}

#[derive(Default)]
pub(super) struct BackupReceipt {
    #[cfg(windows)]
    identities: BTreeMap<String, Result<crate::fsutil::CleanupTreeIdentity, String>>,
    #[cfg(windows)]
    files: Option<crate::backup::PublishedFiles>,
    #[cfg(windows)]
    metadata_pins: Vec<std::fs::File>,
    #[cfg(windows)]
    paths_selected: bool,
    #[cfg(all(windows, not(test)))]
    registry: BTreeMap<String, Result<crate::regops::RegistrySource, String>>,
    path_plan: Option<crate::regops::BackedPathPlan>,
}

#[cfg(test)]
thread_local! {pub(super) static CAPTURES:std::cell::Cell<usize>=const{std::cell::Cell::new(0)};}

impl BackupReceipt {
    // An interrupted capture must never be usable as a partial receipt.
    pub(super) fn capture(items: &[CleanupItem]) -> Option<Self> {
        let mut receipt = Self::default();
        for item in items {
            if crate::executor::cleanup_cancelled() {
                return None;
            }
            #[cfg(windows)]
            match item.kind {
                ItemKind::File | ItemKind::Dir => {
                    #[cfg(test)]
                    {
                        CAPTURES.set(CAPTURES.get() + 1);
                        crate::test_support::io_failure::check("identity").unwrap();
                    }
                    let identity = crate::fsutil::CleanupTreeIdentity::capture(
                        Path::new(&item.path),
                        crate::path_seal::MAX_PAYLOAD_NODES,
                    )
                    .map_err(|error| error.to_string());
                    receipt.identities.insert(item.path.clone(), identity);
                }
                ItemKind::Path => receipt.paths_selected = true,
                #[cfg(not(test))]
                ItemKind::Registry => {
                    let source =
                        crate::regops::RegistrySource::capture(&item.path).and_then(|source| {
                            source.ok_or("registry source was missing before backup".into())
                        });
                    receipt.registry.insert(item.path.clone(), source);
                }
                #[cfg(test)]
                ItemKind::Registry => {}
            }
        }
        (!crate::executor::cleanup_cancelled()).then_some(receipt)
    }

    #[cfg(windows)]
    pub(super) fn authenticate(mut self, session: &Path) -> Result<Self, String> {
        use std::io::Read;

        #[cfg(test)]
        crate::test_support::io_failure::check("authenticate").map_err(|e| e.to_string())?;
        let (seal, seal_pin) = crate::path_seal::hold_verified_seal(session)?;
        self.metadata_pins.push(seal_pin);
        if self.paths_selected {
            let (bytes, file) = crate::backup::read_backup_metadata(
                &session.join("path.json"),
                "seal:path_snapshot_too_large",
                crate::executor::cleanup_cancelled,
            )?;
            if !crate::path_seal::snapshot_matches(&seal, "path.json", &bytes) {
                return Err("seal:path_snapshot_mismatch".into());
            }
            let snapshot: crate::backup::PathSnapshot =
                serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
            self.path_plan = Some(
                snapshot
                    .cleanup_plan
                    .ok_or("seal:missing_path_cleanup_plan")?
                    .bind(&seal, true)?,
            );
            self.metadata_pins.push(file);
        }
        // Restore preflight also needs the registry snapshots in a mixed
        // session, even when the item being removed is a filesystem object.
        let mut budget = crate::restore::RegistryRestoreBudget::default();
        for (relative, digest) in seal
            .reg_digests
            .iter()
            .filter(|(key, _)| key.starts_with("registry/"))
        {
            if relative.contains(['\\', ':'])
                || relative
                    .split('/')
                    .any(|part| matches!(part, "" | "." | ".."))
            {
                return Err("seal:bad_export_name".into());
            }
            let file = crate::fsutil::open_local_regular_file(&session.join(relative))
                .map_err(|error| error.to_string())?;
            let size = file.metadata().map_err(|error| error.to_string())?.len();
            budget.add(relative, size)?;
            if crate::path_seal::publication_reader_digest((&file).take(size + 1))? != *digest {
                return Err(format!("seal:registry_snapshot_mismatch: {relative}"));
            }
            self.metadata_pins.push(file);
        }
        #[cfg(not(test))]
        for (target, receipt) in &mut self.registry {
            if let Ok(source) = receipt {
                let relative =
                    crate::backup::registry_restore_snapshot(target, target.contains('|'));
                if !seal
                    .reg_digests
                    .get(&relative)
                    .is_some_and(|digest| source.matches_backup(digest))
                {
                    *receipt = Err("registry source could not be bound to its backup".into());
                }
            }
        }
        self.files = Some(crate::backup::PublishedFiles::open(session, &seal)?);
        Ok(self)
    }

    #[cfg(not(windows))]
    pub(super) fn authenticate(self, _: &Path) -> Result<Self, String> {
        Err("seal:windows_required".into())
    }

    pub(super) fn scrub_paths(
        &self,
        items: &[crate::scanner::CleanupItem],
    ) -> BTreeMap<String, crate::regops::BackedPathResult> {
        self.path_plan
            .clone()
            .map(|mut plan| {
                plan.limit_to(items);
                plan.scrub()
            })
            .unwrap_or_default()
    }

    #[cfg(all(windows, not(test)))]
    pub(super) fn verify_registry(&self, path: &str) -> Result<bool, String> {
        self.registry
            .get(path)
            .ok_or("no registry backup receipt")?
            .as_ref()
            .map_err(Clone::clone)?
            .verify()
    }

    #[cfg(any(not(windows), test))]
    pub(super) fn verify_registry(&self, _: &str) -> Result<bool, String> {
        Err("no registry backup receipt".into())
    }

    pub(super) fn delete_registry_value(&self, path: &str) -> Option<Result<bool, String>> {
        #[cfg(all(windows, not(test)))]
        if let Some(Ok(source)) = self.registry.get(path) {
            return source.delete_value(path);
        }
        let _ = path;
        None
    }

    #[cfg(windows)]
    pub(super) fn delete<G>(
        &self,
        path: &Path,
        scanned_id: Option<(u32, u64)>,
        directory: bool,
        reviewed: Option<&crate::protection::tree::Tree>,
        before_remove: impl FnMut() -> Result<G, FilesystemDeleteError>,
    ) -> Result<(), FilesystemDeleteError> {
        self.delete_recording(path, scanned_id, directory, reviewed, before_remove, None)
    }

    pub(super) fn delete_recording<G>(
        &self,
        path: &Path,
        scanned_id: Option<(u32, u64)>,
        directory: bool,
        reviewed: Option<&crate::protection::tree::Tree>,
        before_remove: impl FnMut() -> Result<G, FilesystemDeleteError>,
        removed: Option<&mut dyn FnMut(&Path)>,
    ) -> Result<(), FilesystemDeleteError> {
        let unverified = FilesystemDeleteError::Unverified;
        let source = path
            .to_str()
            .ok_or_else(|| unverified("invalid source path".into()))?;
        let files = self
            .files
            .as_ref()
            .ok_or_else(|| unverified("no authenticated file manifest".into()))?;
        let root_key = files
            .key_for(path)
            .map_err(|error| unverified(error.to_string()))?;
        let identities = self
            .identities
            .get(source)
            .ok_or_else(|| unverified("source identity was not captured".into()))?
            .as_ref()
            .map_err(|error| unverified(error.clone()))?;
        let tree = crate::fsutil::PinnedLocalDeleteTree::with_entry_limit(
            path,
            if removed.is_some() {
                reviewed.map_or(crate::path_seal::MAX_PAYLOAD_NODES, |tree| {
                    tree.members.len()
                })
            } else {
                crate::path_seal::MAX_PAYLOAD_NODES
            },
        )
        .map_err(|error| {
            // Cache reports distinguish failure to open the source from a
            // failed backup. Preserve the ordinary deletion policy, where
            // only sharing conflicts are reported as inspection failures.
            if removed.is_some() || matches!(file_error_code(&error), Some(32 | 33)) {
                FilesystemDeleteError::Inspection(error)
            } else {
                unverified(error.to_string())
            }
        })?;
        if let Some(expected) = scanned_id {
            if tree.root_pin().file_identity().ok() != Some(expected) || tree.is_dir() != directory
            {
                return Err(FilesystemDeleteError::ScanChanged);
            }
        }
        tree.check_reviewed(reviewed.ok_or(FilesystemDeleteError::ScanChanged)?)
            .map_err(|_| FilesystemDeleteError::Refused(crate::protection::tree::CHANGED))?;
        tree.verify_cleanup_backup(identities, &files.manifest, root_key)
            .map_err(|error| unverified(error.to_string()))?;
        let _backup = files
            .hold(root_key)
            .map_err(FilesystemDeleteError::BackupUnavailable)?;
        if let Some(removed) = removed {
            tree.remove_cache_members(before_remove, removed, FilesystemDeleteError::partial)
        } else {
            tree.remove_backed_up_checked(before_remove)
        }
    }

    #[cfg(not(windows))]
    pub(super) fn delete<G>(
        &self,
        _: &Path,
        _: Option<(u32, u64)>,
        _: bool,
        _: Option<&crate::protection::tree::Tree>,
        _: impl FnOnce() -> Result<G, FilesystemDeleteError>,
    ) -> Result<(), FilesystemDeleteError> {
        Err(FilesystemDeleteError::Unverified(
            "backup verification requires Windows".into(),
        ))
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn cleanup_receipt_keeps_the_registry_exports_needed_for_restore() {
        let root = crate::test_support::TempDir::new("backup-registry-receipt");
        let _store = crate::path_seal::TestStore::new(root.join("seals"));
        let stage = root.subdir("stage");
        std::fs::create_dir(stage.join("files")).unwrap();
        std::fs::create_dir_all(stage.join("registry/App")).unwrap();
        let relative = "registry/App/export.reg";
        std::fs::write(
            stage.join(relative),
            crate::restore::encode_reg_text(
                "Windows Registry Editor Version 5.00\r\n\r\n[HKEY_CURRENT_USER\\Software\\ReceiptFixture]\r\n\"Example\"=\"fixture\"\r\n",
            ),
        )
        .unwrap();
        let digests = crate::path_seal::collect_reg_digests(&stage).unwrap();
        let session = root.subdir("1700000000_receipt");
        crate::backup::publish_verified_stage(&stage, &session, &BTreeMap::new(), &digests, |_| {
            Ok(())
        })
        .unwrap();
        let receipt = BackupReceipt::default().authenticate(&session).unwrap();
        let exported = session.join(relative);
        assert!(std::fs::remove_file(&exported).is_err());
        assert!(std::fs::write(&exported, b"replacement").is_err());
        drop(receipt);
        std::fs::remove_file(exported).unwrap();
        assert!(BackupReceipt::default().authenticate(&session).is_err());
    }
}
