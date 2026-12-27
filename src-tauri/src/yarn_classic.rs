//! Back up and replace a bounded, default per-user Yarn Classic installation.
//! Live files are never removed individually. The original directory is kept
//! under a verified sibling name until the user restores or discards it.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const STAGING: &str = "Yarn.Remova-staging";
const BACKUP: &str = "Yarn.Remova-backup";
const RECEIPT: &str = "Yarn.Remova-receipt.json";
const OPERATION_LOCK: &str = "Yarn.Remova-operation.lock";

pub(crate) fn state_parent() -> Option<&'static Path> {
    static PARENT: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    PARENT
        .get_or_init(|| {
            #[cfg(windows)]
            return crate::sysops::known_folder(
                &::windows::Win32::UI::Shell::FOLDERID_LocalAppData,
            );
            #[cfg(not(windows))]
            return None;
        })
        .as_deref()
}

pub(crate) fn is_state_path(path: &Path, parent: &Path, include_ancestors: bool) -> bool {
    if state_path_key(path, parent, include_ancestors) {
        return true;
    }
    #[cfg(windows)]
    if include_ancestors
        && path.to_str().is_some_and(|name| name.contains('~'))
        && crate::fsutil::is_local_drive_path(&path.to_string_lossy())
    {
        for ancestor in path.ancestors() {
            if let Some(expanded) = crate::fsutil::long_path_form(ancestor) {
                // Test the expanded leaf. An expanded ordinary ancestor only
                // protects its descendants when it is itself Yarn state.
                return state_path_key(Path::new(&expanded), parent, ancestor == path);
            }
        }
    }
    false
}

fn state_path_key(path: &Path, parent: &Path, include_ancestors: bool) -> bool {
    let (Some(path), Some(parent)) = (
        crate::fsutil::path_key(path),
        crate::fsutil::path_key(parent),
    ) else {
        return false;
    };
    if include_ancestors
        && (path == parent
            || parent
                .strip_prefix(&path)
                .is_some_and(|rest| rest.starts_with('\\')))
    {
        return true;
    }
    let Some(child) = path
        .strip_prefix(&parent)
        .and_then(|rest| rest.strip_prefix('\\'))
    else {
        return false;
    };
    let name = child.split('\\').next().unwrap_or_default();
    [STAGING, BACKUP, RECEIPT, OPERATION_LOCK]
        .iter()
        .any(|fixed| name.eq_ignore_ascii_case(fixed))
        || [STAGING, RECEIPT].iter().any(|prefix| {
            name.strip_prefix(&prefix.to_ascii_lowercase())
                .and_then(|rest| rest.strip_prefix('-'))
                .is_some_and(valid_transaction_id)
        })
}

fn valid_transaction_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum YarnState {
    Unavailable,
    Ready,
    Backup,
    Recovery,
    DiscardPending,
}

#[derive(Clone, Deserialize)]
pub struct YarnSelection {
    pub name: String,
    pub path: String,
    pub object_id: String,
    pub version: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum YarnAction {
    Status,
    Remove(YarnSelection),
    Restore,
    Discard,
}

#[cfg(not(windows))]
pub fn manage(_: YarnAction) -> Result<YarnState, String> {
    Ok(YarnState::Unavailable)
}

#[cfg(windows)]
mod layout;

#[cfg(windows)]
mod windows {
    use super::{
        layout, valid_transaction_id, YarnAction, YarnState, BACKUP, OPERATION_LOCK, RECEIPT,
        STAGING,
    };
    use crate::fsutil::{self, PinnedLocalDeleteTree as Tree};
    use crate::migrate::finishing::rename_to_sibling;
    use base64::{engine::general_purpose::STANDARD, Engine};
    use serde::{Deserialize, Serialize};
    use std::collections::BTreeSet;
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::{Path, PathBuf};

    const CAP: usize = 10_000;
    const BYTES: u64 = 128 * 1024 * 1024;
    const RECEIPT_LIMIT: usize = 1_048_576;

    #[derive(Deserialize, Serialize)]
    #[serde(deny_unknown_fields)]
    struct Receipt {
        before: String,
        after: Option<String>,
        before_id: (u32, u64),
        after_id: Option<(u32, u64)>,
        #[serde(default)]
        cleanup: Option<Cleanup>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transaction: Option<String>,
    }

    #[derive(Deserialize, Serialize)]
    #[serde(deny_unknown_fields)]
    struct Cleanup {
        archive: bool,
        objects: BTreeSet<String>,
    }

    fn cleanup_objects(tree: &Tree) -> Result<BTreeSet<String>, String> {
        tree.relative_identities()
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|object| {
                // Bound journal size independently of path length, while binding
                // every deletion to both the relative path and file identity.
                let encoded = serde_json::to_vec(&object).map_err(|e| e.to_string())?;
                crate::path_seal::publication_reader_digest(encoded.as_slice())
            })
            .collect()
    }

    fn decode_receipt(line: &[u8]) -> Option<Receipt> {
        STANDARD
            .decode(line.strip_suffix(b"\n").unwrap_or(line))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
    }

    impl Receipt {
        fn staging_path(&self, legacy: &Path) -> Result<PathBuf, String> {
            match self.transaction.as_deref() {
                None => Ok(legacy.to_owned()),
                Some(transaction) if valid_transaction_id(transaction) => {
                    Ok(legacy.with_file_name(format!("{STAGING}-{transaction}")))
                }
                Some(_) => Err("Invalid Yarn recovery transaction".into()),
            }
        }
        fn after_id(&self) -> Result<(u32, u64), String> {
            self.after_id
                .ok_or_else(|| "Yarn staging identity is unavailable".into())
        }

        fn check_after(&self, tree: &Tree) -> Result<(), String> {
            same(
                tree,
                self.after_id()?,
                self.after.as_deref().ok_or("Yarn stage was not prepared")?,
            )
        }
    }

    struct Profile {
        live: PathBuf,
        stage: PathBuf,
        archive: PathBuf,
        receipt: PathBuf,
    }

    fn transaction_id() -> Result<String, String> {
        use ::windows::Win32::Security::Cryptography::{
            BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        };
        let mut bytes = [0_u8; 16];
        unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }
            .ok()
            .map_err(|e| e.to_string())?;
        Ok(format!("{:032x}", u128::from_le_bytes(bytes)))
    }

    fn exists(path: &Path) -> Result<bool, String> {
        fsutil::local_scan_exists(path).map_err(|e| e.to_string())
    }

    fn tree(path: &Path) -> Result<Tree, String> {
        let tree = Tree::with_rename_security(path, CAP).map_err(|e| e.to_string())?;
        if !tree.is_dir() {
            return Err("Yarn profile must be an ordinary directory".into());
        }
        Ok(tree)
    }

    fn id(tree: &Tree) -> Result<(u32, u64), String> {
        tree.root_pin().file_identity().map_err(|e| e.to_string())
    }

    fn same(tree: &Tree, identity: (u32, u64), fingerprint: &str) -> Result<(), String> {
        if id(tree)? != identity || tree.content_fingerprint(BYTES)? != fingerprint {
            return Err("Yarn profile changed since the backup".into());
        }
        Ok(())
    }

    fn rename(tree: &mut Tree, from: &Path, to: &Path) -> Result<(), String> {
        rename_to_sibling(tree.release_children_for_rename(), from, to).map_err(|e| e.to_string())
    }

    fn remove_own_stage(path: &Path, identity: (u32, u64)) -> Result<(), String> {
        let tree = Tree::with_entry_limit(path, CAP).map_err(|e| e.to_string())?;
        if !tree.is_dir() || id(&tree)? != identity {
            return Err("Yarn staging directory changed".into());
        }
        tree.remove().map_err(|e| e.to_string())
    }

    fn pin_stage(path: &Path, identity: (u32, u64)) -> Result<fsutil::DirPin, String> {
        let pin = fsutil::pin_target_readonly(path).map_err(|e| e.to_string())?;
        if pin.file_identity().map_err(|e| e.to_string())? != identity {
            return Err("Yarn staging directory changed".into());
        }
        Ok(pin)
    }

    impl Profile {
        fn new(parent: &Path) -> Self {
            Self {
                live: parent.join("Yarn"),
                stage: parent.join(STAGING),
                archive: parent.join(BACKUP),
                receipt: parent.join(RECEIPT),
            }
        }

        fn status(&self) -> Result<YarnState, String> {
            let live = exists(&self.live)?;
            let archive = exists(&self.archive)?;
            if !exists(&self.receipt)? {
                return Ok(if archive {
                    YarnState::Recovery
                } else if live {
                    YarnState::Ready
                } else {
                    YarnState::Unavailable
                });
            }
            let Ok((receipt, _)) = self.load_receipt() else {
                return Ok(YarnState::Recovery);
            };
            let stage = exists(&receipt.staging_path(&self.stage)?)?;
            Ok(
                if live && !stage && receipt.cleanup.is_some_and(|cleanup| cleanup.archive) {
                    YarnState::DiscardPending
                } else if live && !stage && archive {
                    YarnState::Backup
                } else {
                    YarnState::Recovery
                },
            )
        }

        #[cfg(test)]
        fn selection(&self, name: &str) -> super::YarnSelection {
            let path = self.live.join("Data/global/node_modules").join(name);
            let object_id = fsutil::pin_target_readonly(&path)
                .unwrap()
                .object_id()
                .unwrap();
            let manifest: serde_json::Value =
                serde_json::from_slice(&std::fs::read(path.join("package.json")).unwrap()).unwrap();
            super::YarnSelection {
                name: name.into(),
                path: path.to_string_lossy().into_owned(),
                object_id,
                version: manifest["version"].as_str().map(str::to_owned),
            }
        }

        #[cfg(test)]
        fn remove(&self, name: &str) -> Result<(), String> {
            self.remove_selection(&self.selection(name))
        }

        fn check_profile_paths(&self, stage: &Path) -> Result<(), String> {
            let libraries = crate::safety::libraries::Guard::new();
            for path in [self.live.as_path(), &self.archive, stage, &self.receipt] {
                libraries.check_path(path).map_err(|e| e.to_string())?;
            }
            Ok(())
        }

        fn remove_selection(&self, selected: &super::YarnSelection) -> Result<(), String> {
            let mut phase_start = std::time::Instant::now();
            if !matches!(self.status()?, YarnState::Ready) {
                return Err(
                    "Resolve the existing Yarn backup before removing another package".into(),
                );
            }
            let mut live = tree(&self.live)?;
            crate::safety::libraries::Guard::new()
                .check_pin(&self.live, live.root_pin())
                .map_err(|e| e.to_string())?;
            let before_id = id(&live)?;
            let plan = layout::plan(&live, selected)?;
            let allocation_unit =
                fsutil::local_allocation_unit(&self.live).ok_or("yarn:space_unavailable")?;
            let (before, copy_bytes) = live.content_fingerprint_and_size(BYTES, allocation_unit)?;
            // Reserve a cluster each for the recovery record and its temporary sibling.
            ensure_copy_space(
                copy_bytes.saturating_add(2 * allocation_unit),
                fsutil::available_space_bytes(&self.live),
            )?;
            log_timing("profile preflight", phase_start);
            phase_start = std::time::Instant::now();
            let mut receipt = Receipt {
                before,
                before_id,
                after: None,
                after_id: None,
                cleanup: None,
                transaction: Some(transaction_id()?),
            };
            let stage_path = receipt.staging_path(&self.stage)?;
            self.check_profile_paths(&stage_path)?;
            self.save_receipt(&receipt, true)
                .map_err(|e| format!("create Yarn recovery record: {e}"))?;
            std::fs::create_dir(&stage_path)
                .map_err(|e| format!("create Yarn staging directory: {e}"))?;
            let stage_id = fsutil::local_directory_id(&stage_path).map_err(|e| e.to_string())?;
            receipt.after_id = Some(stage_id);
            self.save_receipt(&receipt, false)
                .map_err(|e| format!("record Yarn staging identity: {e}"))?;
            let staged = (|| {
                {
                    let _stage_root = pin_stage(&stage_path, stage_id)?;
                    live.copy_to(&stage_path)
                        .map_err(|e| format!("copy Yarn profile: {e}"))?;
                    live.preserve_plain_profile_metadata(&stage_path)
                        .map_err(|e| format!("preserve Yarn profile metadata: {e}"))?;
                }
                same(&tree(&stage_path)?, stage_id, &receipt.before)?;
                log_timing("backup copy and verification", phase_start);
                phase_start = std::time::Instant::now();
                let stage_root = pin_stage(&stage_path, stage_id)?;
                for path in plan.files {
                    Tree::with_entry_limit(&stage_path.join(path), CAP)
                        .and_then(Tree::remove)
                        .map_err(|e| e.to_string())?;
                }
                for (path, text) in plan.metadata {
                    fsutil::write_bytes_atomic(&stage_path.join(path), text.as_bytes())
                        .map_err(|e| e.to_string())?;
                }
                drop(stage_root);
                let stage = tree(&stage_path)?;
                if id(&stage)? != stage_id {
                    return Err("Yarn staging directory changed".into());
                }
                let after = stage.content_fingerprint(BYTES)?;
                Ok((stage, after))
            })();
            let (mut stage, after) = match staged {
                Ok(result) => result,
                Err(error) => {
                    return match remove_own_stage(&stage_path, stage_id) {
                        Ok(()) => match self
                            .load_receipt()
                            .and_then(|(_, file)| file.remove().map_err(|e| e.to_string()))
                        {
                            Ok(()) => Err(error),
                            Err(cleanup) => Err(format!("{error}; Yarn receipt kept: {cleanup}")),
                        },
                        Err(cleanup) => Err(format!("{error}; Yarn staging kept: {cleanup}")),
                    };
                }
            };
            log_timing("staging package changes", phase_start);
            phase_start = std::time::Instant::now();
            receipt.after = Some(after);
            self.save_receipt(&receipt, false)
                .map_err(|e| format!("record prepared Yarn backup: {e}"))?;

            self.check_profile_paths(&stage_path)?;
            rename(&mut live, &self.live, &self.archive)
                .map_err(|e| format!("keep original Yarn profile: {e}"))?;
            let verify_and_publish = (|| {
                let backup = live
                    .resnapshot_renamed(&self.archive, CAP)
                    .map_err(|e| e.to_string())?;
                same(&backup, receipt.before_id, &receipt.before)?;
                rename(&mut stage, &stage_path, &self.live)
            })();
            if let Err(error) = verify_and_publish {
                if let Err(rollback) = rename(&mut live, &self.archive, &self.live) {
                    return Err(format!("{error}; Yarn backup awaits recovery: {rollback}"));
                }
                return Err(error);
            }
            let active = stage
                .resnapshot_renamed(&self.live, CAP)
                .map_err(|e| e.to_string())?;
            let outcome = receipt.check_after(&active);
            log_timing("profile switch and verification", phase_start);
            outcome
        }

        fn save_receipt(&self, receipt: &Receipt, create: bool) -> Result<(), String> {
            let payload = serde_json::to_vec(receipt).map_err(|e| e.to_string())?;
            let bytes = STANDARD.encode(payload).into_bytes();
            if bytes.len() > RECEIPT_LIMIT {
                return Err("Yarn recovery record exceeds the size limit".into());
            }
            if !create {
                let mut file = std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .share_mode(0)
                    .custom_flags(0x0020_0000) // FILE_FLAG_OPEN_REPARSE_POINT
                    .open(&self.receipt)
                    .map_err(|e| e.to_string())?;
                use std::os::windows::fs::MetadataExt;
                let metadata = file.metadata().map_err(|e| e.to_string())?;
                if !metadata.is_file()
                    || metadata.file_attributes() & 0x400 != 0
                    || metadata.len() > RECEIPT_LIMIT as u64
                {
                    return Err("Yarn recovery record is invalid or exceeds the size limit".into());
                }
                let mut previous = Vec::new();
                Read::by_ref(&mut file)
                    .take(RECEIPT_LIMIT as u64 + 1)
                    .read_to_end(&mut previous)
                    .map_err(|e| e.to_string())?;
                let mut end = 0;
                let mut valid_end = 0;
                for line in previous.split_inclusive(|&byte| byte == b'\n') {
                    end += line.len();
                    if decode_receipt(line).is_some() {
                        valid_end = end;
                    }
                }
                if valid_end == 0 || valid_end + bytes.len() + 2 > RECEIPT_LIMIT {
                    return Err("Yarn recovery record is invalid or exceeds the size limit".into());
                }
                // Remove only an incomplete tail. The durable prior entry
                // remains readable if there is another interruption.
                file.set_len(valid_end as u64)
                    .and_then(|()| file.seek(SeekFrom::End(0)))
                    .map_err(|e| e.to_string())?;
                return file
                    .write_all(b"\n")
                    .and_then(|()| file.write_all(&bytes))
                    .and_then(|()| file.write_all(b"\n"))
                    .and_then(|()| file.sync_all())
                    .map_err(|e| e.to_string());
            }
            let temp = self
                .receipt
                .with_file_name(format!("{RECEIPT}-{}", transaction_id()?));
            let mut file = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&temp)
                .map_err(|e| e.to_string())?;
            file.write_all(&bytes)
                .and_then(|()| file.sync_all())
                .map_err(|e| e.to_string())?;
            drop(file);
            let mut tree = Tree::new(&temp).map_err(|e| e.to_string())?;
            rename(&mut tree, &temp, &self.receipt)
        }

        fn load_receipt(&self) -> Result<(Receipt, Tree), String> {
            let file = Tree::new(&self.receipt).map_err(|e| e.to_string())?;
            let text = file.read_text(&self.receipt).map_err(|e| e.to_string())?;
            let receipt = text
                .lines()
                .rev()
                .find_map(|line| decode_receipt(line.as_bytes()))
                .ok_or("Yarn recovery record contains no complete entry")?;
            Ok((receipt, file))
        }

        fn restore(&self) -> Result<(), String> {
            let (receipt, receipt_file) = self.load_receipt()?;
            let stage_path = receipt.staging_path(&self.stage)?;
            self.check_profile_paths(&stage_path)?;
            if receipt
                .cleanup
                .as_ref()
                .is_some_and(|cleanup| cleanup.archive)
            {
                return Err("Resume the confirmed Yarn backup discard".into());
            }
            if receipt.cleanup.is_some() {
                same(&tree(&self.live)?, receipt.before_id, &receipt.before)?;
                return self.finish_cleanup(&receipt, receipt_file, None);
            }
            if receipt.after.is_none() {
                same(&tree(&self.live)?, receipt.before_id, &receipt.before)?;
                if exists(&self.archive)? {
                    return Err("Unexpected Yarn backup before the cutover".into());
                }
                // The original tree is intact. An unbound directory is never
                // ours to delete. Retire only the receipt and use another name
                // for the next operation.
                if receipt.after_id.is_some() && exists(&stage_path)? {
                    let staged =
                        Tree::with_entry_limit(&stage_path, CAP).map_err(|e| e.to_string())?;
                    let owned = receipt.after_id == Some(id(&staged)?);
                    if !staged.is_dir() || !owned {
                        return Err("Yarn staging directory changed".into());
                    }
                    return self.start_cleanup(receipt, receipt_file, staged, false);
                }
                return receipt_file.remove().map_err(|e| e.to_string());
            }
            if exists(&stage_path)? {
                let staged = tree(&stage_path)?;
                receipt.check_after(&staged)?;
            }
            if exists(&self.archive)? {
                let mut backup = tree(&self.archive)?;
                same(&backup, receipt.before_id, &receipt.before)?;
                if exists(&self.live)? {
                    let mut live = tree(&self.live)?;
                    receipt.check_after(&live)?;
                    rename(&mut live, &self.live, &stage_path)?;
                    let check = live
                        .resnapshot_renamed(&stage_path, CAP)
                        .map_err(|e| e.to_string())
                        .and_then(|moved| receipt.check_after(&moved));
                    if let Err(error) =
                        check.and_then(|()| rename(&mut backup, &self.archive, &self.live))
                    {
                        return match rename(&mut live, &stage_path, &self.live) {
                            Ok(()) => Err(error),
                            Err(rollback) => {
                                Err(format!("{error}; Yarn backup awaits recovery: {rollback}"))
                            }
                        };
                    }
                } else {
                    rename(&mut backup, &self.archive, &self.live)?;
                }
            }
            let live = tree(&self.live)?;
            same(&live, receipt.before_id, &receipt.before)?;
            if exists(&stage_path)? {
                let staged = Tree::with_security(&stage_path, CAP).map_err(|e| e.to_string())?;
                receipt.check_after(&staged)?;
                return self.start_cleanup(receipt, receipt_file, staged, false);
            }
            receipt_file.remove().map_err(|e| e.to_string())
        }

        fn discard(&self) -> Result<(), String> {
            if !matches!(
                self.status()?,
                YarnState::Backup | YarnState::DiscardPending
            ) {
                return Err(
                    "Recover the interrupted Yarn operation before discarding its backup".into(),
                );
            }
            let (receipt, receipt_file) = self.load_receipt()?;
            let live = fsutil::pin_local_scan_path(&self.live).map_err(|e| e.to_string())?;
            let leaf = live.last().ok_or("Yarn live profile missing")?;
            if !fsutil::pin_metadata(leaf)
                .map_err(|e| e.to_string())?
                .is_dir()
                || leaf.file_identity().map_err(|e| e.to_string())? != receipt.after_id()?
            {
                return Err("Yarn live profile was replaced".into());
            }
            if receipt.cleanup.is_some() {
                return self.finish_cleanup(&receipt, receipt_file, None);
            }
            let old = Tree::with_security(&self.archive, CAP).map_err(|e| e.to_string())?;
            same(&old, receipt.before_id, &receipt.before)?;
            self.start_cleanup(receipt, receipt_file, old, true)
        }

        fn start_cleanup(
            &self,
            mut receipt: Receipt,
            receipt_file: Tree,
            owned: Tree,
            archive: bool,
        ) -> Result<(), String> {
            crate::safety::libraries::Guard::new()
                .check_pin(owned.path(), owned.root_pin())
                .map_err(|e| e.to_string())?;
            receipt.cleanup = Some(Cleanup {
                archive,
                objects: cleanup_objects(&owned)?,
            });
            drop(receipt_file);
            self.save_receipt(&receipt, false)?;
            let (_, file) = self.load_receipt()?;
            self.finish_cleanup(&receipt, file, Some(owned))
        }

        fn finish_cleanup(
            &self,
            receipt: &Receipt,
            receipt_file: Tree,
            owned: Option<Tree>,
        ) -> Result<(), String> {
            let cleanup = receipt
                .cleanup
                .as_ref()
                .ok_or("Yarn cleanup was not confirmed")?;
            let path = if cleanup.archive {
                self.archive.clone()
            } else {
                receipt.staging_path(&self.stage)?
            };
            let tree = match owned {
                Some(tree) => Some(tree),
                None if exists(&path)? => {
                    Some(Tree::with_entry_limit(&path, CAP).map_err(|e| e.to_string())?)
                }
                None => None,
            };
            if let Some(tree) = tree {
                if !tree.is_dir() || !cleanup_objects(&tree)?.is_subset(&cleanup.objects) {
                    return Err(
                        "Yarn cleanup contains objects outside the recorded operation".into(),
                    );
                }
                tree.remove().map_err(|e| e.to_string())?;
            }
            receipt_file.remove().map_err(|e| e.to_string())
        }
    }

    fn directory_allows_default_config(dir: &Path) -> bool {
        if !fsutil::local_scan_exists(&dir.join(".yarnrc.yml")).is_ok_and(|exists| !exists) {
            return false;
        }
        [".yarnrc", ".npmrc", "yarnrc", "npmrc"].iter().all(|name| {
            match fsutil::read_local_scan_text(&dir.join(name)) {
                Ok(text) => {
                    text.len() <= 32 * 1024
                        && !text
                            .lines()
                            .map(str::trim)
                            .filter(|line| !line.starts_with(['#', ';']))
                            .any(|line| {
                                let lower = line.to_ascii_lowercase();
                                [
                                    "prefix",
                                    "global-folder",
                                    "yarn-path",
                                    "yarnpath",
                                    "--cwd",
                                    "userconfig",
                                    "globalconfig",
                                ]
                                .iter()
                                .any(|key| lower.contains(key))
                            })
                }
                Err(error) => error.kind() == std::io::ErrorKind::NotFound,
            }
        })
    }

    fn uses_default_configuration(global: &Path) -> bool {
        let default_from_env =
            std::env::var_os("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join("Yarn/Data/global"));
        if default_from_env.as_deref() != Some(global)
            || [
                "YARN_PREFIX",
                "YARN_GLOBAL_FOLDER",
                "PREFIX",
                "YARN_RC_FILENAME",
                "YARN_CONFIG",
                "NPM_CONFIG_PREFIX",
                "NPM_CONFIG_GLOBAL_FOLDER",
                "NPM_CONFIG_USERCONFIG",
                "NPM_CONFIG_GLOBALCONFIG",
            ]
            .iter()
            .any(|key| std::env::var_os(key).is_some())
        {
            return false;
        }
        let Some(user) =
            crate::sysops::known_folder(&::windows::Win32::UI::Shell::FOLDERID_Profile)
        else {
            return false;
        };
        let Ok(cwd) = std::env::current_dir() else {
            return false;
        };
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let node_prefixes = std::env::var_os("PATH")
            .map(|paths| {
                std::env::split_paths(&paths)
                    .filter(|path| {
                        fsutil::local_scan_exists(&path.join("node.exe")).is_ok_and(|found| found)
                    })
                    .map(|path| path.join("etc"))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        std::iter::once(user.as_path())
            .chain(cwd.ancestors())
            .chain(home.as_deref())
            .chain(node_prefixes.iter().map(PathBuf::as_path))
            .all(directory_allows_default_config)
    }

    fn log_timing(phase: &str, start: std::time::Instant) {
        let message = format!(
            "Remova: Yarn Classic {phase} took {} ms",
            start.elapsed().as_millis()
        );
        #[cfg(test)]
        eprintln!("{message}");
        let wide: Vec<u16> = message.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: the buffer is null-terminated and lives through the call.
        unsafe {
            windows::Win32::System::Diagnostics::Debug::OutputDebugStringW(windows::core::PCWSTR(
                wide.as_ptr(),
            ));
        }
    }

    struct CleanupLockTiming(std::time::Instant);

    impl Drop for CleanupLockTiming {
        fn drop(&mut self) {
            log_timing("cleanup lock held", self.0);
        }
    }

    fn ensure_copy_space(copy_bytes: u64, available: Option<u64>) -> Result<(), String> {
        match available {
            Some(bytes) if bytes >= copy_bytes => Ok(()),
            Some(_) => Err("yarn:insufficient_space".into()),
            None => Err("yarn:space_unavailable".into()),
        }
    }

    pub(super) fn manage(action: YarnAction) -> Result<YarnState, String> {
        manage_at(
            action,
            super::state_parent(),
            crate::is_elevated()?,
            uses_default_configuration,
            crate::executor::reboot::any_pending,
        )
    }

    fn manage_at(
        action: YarnAction,
        home: Option<&Path>,
        elevated: bool,
        default_configuration: impl Fn(&Path) -> bool,
        reboot_pending: impl FnOnce() -> bool,
    ) -> Result<YarnState, String> {
        if elevated {
            return if matches!(action, YarnAction::Status) {
                Ok(YarnState::Unavailable)
            } else {
                Err("Run Remova without administrator rights to manage Yarn".into())
            };
        }
        let home = home.ok_or("Local app data is unavailable")?;
        let profile = Profile::new(home);
        let status = profile.status()?;
        let global = profile.live.join("Data/global");
        if matches!(action, YarnAction::Status) {
            return if matches!(status, YarnState::Ready) && !default_configuration(&global) {
                Ok(YarnState::Unavailable)
            } else {
                Ok(status)
            };
        }
        let waiting_since = std::time::Instant::now();
        let _guard = crate::executor::CLEANUP_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _timing = CleanupLockTiming(std::time::Instant::now());
        log_timing("cleanup lock wait", waiting_since);
        let _parents = fsutil::pin_local_scan_path(home).map_err(|e| e.to_string())?;
        let operation = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .custom_flags(0x0020_0000) // FILE_FLAG_OPEN_REPARSE_POINT
            .open(home.join(OPERATION_LOCK))
            .map_err(|e| e.to_string())?;
        use std::os::windows::fs::MetadataExt;
        if operation
            .metadata()
            .map_err(|e| e.to_string())?
            .file_attributes()
            & 0x400
            != 0
        {
            return Err("Yarn operation lock must be an ordinary local file".into());
        }
        if reboot_pending() {
            return Err(crate::executor::reboot::PENDING_MESSAGE.into());
        }
        match action {
            YarnAction::Status => unreachable!(),
            YarnAction::Remove(selected) => {
                if !default_configuration(&global) {
                    return Err(
                        "Yarn removal requires the default per-user global and bin directories"
                            .into(),
                    );
                }
                profile.remove_selection(&selected)?;
            }
            YarnAction::Restore => profile.restore()?,
            YarnAction::Discard => profile.discard()?,
        }
        profile.status()
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::test_support::TempDir;
        use std::fs;

        #[test]
        fn copy_space_requires_a_known_capacity_covering_the_fingerprint_size() {
            assert!(ensure_copy_space(4096, Some(4096)).is_ok());
            assert_eq!(
                ensure_copy_space(4096, Some(4095)).unwrap_err(),
                "yarn:insufficient_space"
            );
            assert_eq!(
                ensure_copy_space(4096, None).unwrap_err(),
                "yarn:space_unavailable"
            );
        }

        #[test]
        fn staging_estimate_rounds_each_file_to_its_own_allocation_unit() {
            let temp = TempDir::new("yarn_cluster_allocation");
            let profile = temp.subdir("Yarn");
            fs::write(profile.join("first"), [0; 4097]).unwrap();
            fs::write(profile.join("second"), [0; 1]).unwrap();
            let (_, required) = tree(&profile)
                .unwrap()
                .content_fingerprint_and_size(BYTES, 4096)
                .unwrap();
            assert_eq!(required, 16_384); // root directory and independently rounded files
            assert!(ensure_copy_space(required, Some(12_288)).is_err());
        }

        fn write(root: &Path, relative: &str, bytes: &str) {
            let path = root.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }

        fn seed(parent: &Path) -> Profile {
            let profile = Profile::new(parent);
            let live = &profile.live;
            write(
                live,
                "Data/global/package.json",
                r#"{"dependencies":{"@team/tool":"1.0.0","other":"1.0.0"}}"#,
            );
            write(live, "Data/global/yarn.lock", "# yarn lockfile v1\n\n\"@team/tool@1.0.0\":\n  version \"1.0.0\"\n\nother@1.0.0:\n  version \"1.0.0\"\n");
            write(
                live,
                "Data/global/node_modules/.yarn-integrity",
                r#"{"topLevelPatterns":["@team/tool@1.0.0","other@1.0.0"],"lockfileEntries":{"@team/tool@1.0.0":"","other@1.0.0":""}}"#,
            );
            write(
                live,
                "Data/global/node_modules/@team/tool/package.json",
                r#"{"name":"@team/tool","version":"1.0.0"}"#,
            );
            write(
                live,
                "Data/global/node_modules/other/package.json",
                r#"{"name":"other","version":"1.0.0"}"#,
            );
            write(live, "Cache/user-note.txt", "untouched");
            profile
        }

        #[test]
        fn yarn_handles_a_tool_named_like_a_personal_folder() {
            let tmp = TempDir::new("tool-directory-name");
            let home = tmp.subdir("Users").join("Sample");
            let library = home.join("Music");
            std::fs::create_dir_all(&library).unwrap();
            let profile = seed(&home.join("AppData/Local"));
            let root = profile.live.join("Data/global");
            for name in [
                "package.json",
                "yarn.lock",
                "node_modules/.yarn-integrity",
                "node_modules/other/package.json",
            ] {
                let path = root.join(name);
                let data = fs::read_to_string(&path).unwrap().replace("other", "music");
                fs::write(path, data).unwrap();
            }
            let tool = root.join("node_modules/music");
            fs::rename(root.join("node_modules/other"), &tool).unwrap();
            fs::write(library.join("personal.txt"), b"safe").unwrap();
            let before = digest(&profile.live);
            crate::safety::with_test_libraries(vec![library.clone()], || {
                profile.remove("music").unwrap();
                assert!(!tool.exists());
                assert_eq!(fs::read(library.join("personal.txt")).unwrap(), b"safe");
                profile.restore().unwrap();
                assert_eq!(before, digest(&profile.live));
            });
        }

        #[test]
        fn yarn_rechecks_personal_libraries_before_profile_switch() {
            for during_copy_cleanup in [true, false] {
                let tmp = TempDir::new("yarn-switch");
                let profile = seed(tmp.path());
                let selected = profile.selection("other");
                let protected = PathBuf::from(&selected.path);
                let before = digest(&profile.live);
                let original = id(&tree(&profile.live).unwrap()).unwrap();
                let writes = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
                let seen = writes.clone();
                let triggered = std::rc::Rc::new(std::cell::Cell::new(false));
                let changed = triggered.clone();
                crate::safety::with_test_libraries(vec![], || {
                    let result = fsutil::with_delete_observer(
                        move |p, done| {
                            if done {
                                let mut removed = seen.borrow_mut();
                                removed.push(p.to_owned());
                                if (during_copy_cleanup && removed.len() == 1)
                                    || (!during_copy_cleanup && p.ends_with("node_modules/other"))
                                {
                                    changed.set(true);
                                    crate::safety::replace_test_libraries(vec![protected.clone()]);
                                }
                            }
                        },
                        || profile.remove_selection(&selected),
                    );
                    assert!(triggered.get());
                    assert!(result.is_err());
                    assert!(!writes.borrow().is_empty());
                    assert!(writes
                        .borrow()
                        .iter()
                        .all(|p| !p.starts_with(&profile.live)));
                    assert_eq!(original, id(&tree(&profile.live).unwrap()).unwrap());
                    assert_eq!(before, digest(&profile.live));
                    assert!(!profile.archive.exists());
                    if during_copy_cleanup {
                        // A change between two staged members aborts and removes the private copy.
                        assert!(matches!(profile.status().unwrap(), YarnState::Ready));
                        assert!(!profile.receipt.exists());
                    } else {
                        // The stage is already prepared. Keep it recoverable, without publishing it.
                        assert!(matches!(profile.status().unwrap(), YarnState::Recovery));
                        crate::safety::replace_test_libraries(vec![]);
                        profile.restore().unwrap();
                        assert!(matches!(profile.status().unwrap(), YarnState::Ready));
                    }
                    assert_eq!(before, digest(&profile.live));
                });
            }
        }

        #[test]
        fn yarn_preserves_personal_libraries_during_switch_and_recovery() {
            let mut unexpected = vec![];
            for mode in ["package", "parent", "archive", "restore", "separate"] {
                let tmp = TempDir::new("yarn-library");
                let profile = seed(tmp.path());
                let selected = profile.selection("other");
                let pkg = Path::new(&selected.path);
                let personal = pkg.join("personal");
                fs::create_dir_all(&personal).unwrap();
                fs::write(personal.join("note.txt"), b"keep").unwrap();
                let before = digest(&profile.live);
                let original_id = id(&tree(&profile.live).unwrap()).unwrap();
                let archive = profile
                    .archive
                    .join(personal.strip_prefix(&profile.live).unwrap());
                let library = match mode {
                    "parent" => pkg.to_owned(),
                    "package" => personal.clone(),
                    "archive" => archive.clone(),
                    "restore" => profile.live.join("Cache"),
                    _ => tmp.subdir("elsewhere"),
                };
                let recovery = matches!(mode, "archive" | "restore");
                if recovery {
                    profile.remove_selection(&selected).unwrap();
                }
                let stable = digest(&profile.live);
                let live_id = id(&tree(&profile.live).unwrap()).unwrap();
                crate::safety::with_test_libraries(vec![library], || {
                    let result = match mode {
                        "archive" => profile.discard(),
                        "restore" => profile.restore(),
                        _ => profile.remove_selection(&selected),
                    };
                    let exists = |p: &Path| {
                        fs::read(p.join("note.txt")).ok().as_deref() == Some(&b"keep"[..])
                    };
                    eprintln!(
                        "yarn {mode} accepted={} live={} archive={}",
                        result.is_ok(),
                        exists(&personal),
                        exists(&archive)
                    );
                    if mode == "separate" {
                        result.unwrap();
                        assert!(!exists(&personal) && exists(&archive));
                        profile.restore().unwrap();
                        assert_eq!(digest(&profile.live), before);
                        assert_eq!(id(&tree(&profile.live).unwrap()).unwrap(), original_id);
                    } else if result.is_ok()
                        || digest(&profile.live) != stable
                        || id(&tree(&profile.live).unwrap()).unwrap() != live_id
                    {
                        unexpected.push(mode);
                    } else if recovery {
                        assert!(exists(&archive));
                        assert_eq!(digest(&profile.archive), before);
                        assert!(matches!(profile.status().unwrap(), YarnState::Backup));
                    } else {
                        assert!(exists(&personal));
                        assert!(!profile.receipt.exists() && !profile.archive.exists());
                    }
                });
            }
            assert!(
                unexpected.is_empty(),
                "protected profiles affected: {unexpected:?}"
            );
        }

        #[test]
        fn remove_checks_the_reviewed_directory_and_version_before_staging() {
            let tmp = TempDir::new("yarn-reviewed-object");
            let profile = seed(tmp.path());
            let selected = profile.selection("other");
            let dir = Path::new(&selected.path);
            let manifest = dir.join("package.json");
            let original = fs::read(&manifest).unwrap();
            fs::write(&manifest, r#"{"name":"other","version":"2.0.0"}"#).unwrap();
            assert_eq!(
                profile.remove_selection(&selected).unwrap_err(),
                "yarn:package_changed"
            );
            fs::rename(dir, tmp.path().join("previous")).unwrap();
            fs::create_dir(dir).unwrap();
            fs::write(&manifest, original).unwrap();
            assert_eq!(
                profile.remove_selection(&selected).unwrap_err(),
                "yarn:package_changed"
            );
            assert!(!profile.receipt.exists());
            let fresh = profile.selection("other");
            profile.remove_selection(&fresh).unwrap();
            profile.restore().unwrap();
            assert!(manifest.is_file());
        }

        fn digest(path: &Path) -> String {
            tree(path).unwrap().content_fingerprint(BYTES).unwrap()
        }

        #[test]
        fn refuses_both_system_and_user_config_redirects() {
            let temp = TempDir::new("yarn_rc");
            let etc = temp.path().join("etc");
            assert!(directory_allows_default_config(&etc));
            write(
                &etc,
                "npmrc",
                "# prefix is not active\nignore-scripts=true\n",
            );
            assert!(directory_allows_default_config(&etc));
            write(&etc, "npmrc", "PREFIX=C:\\custom\\bin\n");
            assert!(!directory_allows_default_config(&etc));
            write(
                temp.path(),
                ".yarnrc",
                "global-folder \"C:\\custom\\global\"\n",
            );
            assert!(!directory_allows_default_config(temp.path()));
            write(temp.path(), ".yarnrc", "yarnPath C:\\custom\\yarn.js\n");
            assert!(!directory_allows_default_config(temp.path()));
            write(temp.path(), ".yarnrc", "ignore-scripts true\n");
            write(
                temp.path(),
                ".yarnrc.yml",
                "yarnPath: .yarn/releases/yarn.cjs\n",
            );
            assert!(!directory_allows_default_config(temp.path()));
        }

        #[test]
        fn removes_scoped_package_and_restores_original_profile() {
            let temp = TempDir::new("yarn_profile");
            let profile = seed(temp.path());
            let before = digest(&profile.live);
            profile.remove("@team/tool").unwrap();
            assert!(matches!(profile.status().unwrap(), YarnState::Backup));
            assert!(!profile.live.join("Data/global/node_modules/@team").exists());
            assert!(
                !fs::read_to_string(profile.live.join("Data/global/yarn.lock"))
                    .unwrap()
                    .contains("@team/tool")
            );
            assert_eq!(
                fs::read_to_string(profile.live.join("Cache/user-note.txt")).unwrap(),
                "untouched"
            );
            assert_eq!(digest(&profile.archive), before);
            profile.restore().unwrap();
            assert_eq!(digest(&profile.live), before);
            assert!(matches!(profile.status().unwrap(), YarnState::Ready));
            profile.remove("@team/tool").unwrap();
            profile.discard().unwrap();
            profile.remove("other").unwrap();
            profile.restore().unwrap();
            assert!(profile.live.join("Data/global/node_modules/other").exists());
        }

        #[test]
        fn preserves_changes_and_can_recover_an_interrupted_swap() {
            let temp = TempDir::new("yarn_interrupted");
            let profile = seed(temp.path());
            let before = digest(&profile.live);
            profile.remove("other").unwrap();
            let note = profile.live.join("Cache/user-note.txt");
            let modified = fs::metadata(&note).unwrap().modified().unwrap();
            write(&profile.live, "Cache/user-note.txt", "later changes");
            assert!(profile.restore().unwrap_err().contains("changed"));
            assert_eq!(
                fs::read_to_string(profile.live.join("Cache/user-note.txt")).unwrap(),
                "later changes"
            );
            assert_eq!(digest(&profile.archive), before);
            write(&profile.live, "Cache/user-note.txt", "untouched");
            fs::OpenOptions::new()
                .write(true)
                .open(&note)
                .unwrap()
                .set_times(fs::FileTimes::new().set_modified(modified))
                .unwrap();
            let (receipt, file) = profile.load_receipt().unwrap();
            drop(file);
            let stage = receipt.staging_path(&profile.stage).unwrap();
            fs::rename(&profile.live, &stage).unwrap();
            assert!(matches!(profile.status().unwrap(), YarnState::Recovery));
            profile.restore().unwrap();
            assert_eq!(digest(&profile.live), before);
            assert!(!stage.exists());
        }

        #[test]
        fn rejects_special_attributes_and_custom_acl_before_replacing_the_original() {
            let temp = TempDir::new("yarn_profile_metadata");
            let profile = seed(temp.path());
            let note = profile.live.join("Cache/user-note.txt");
            let original = fs::metadata(&note).unwrap().permissions();
            let mut readonly = original.clone();
            readonly.set_readonly(true);
            fs::set_permissions(&note, readonly).unwrap();
            assert!(profile
                .remove("other")
                .unwrap_err()
                .contains("unsupported Windows file attributes"));
            assert!(fs::metadata(&note).unwrap().permissions().readonly());
            fs::set_permissions(&note, original).unwrap();

            crate::backup::secure_private_path(&note).unwrap();
            let before = digest(&profile.live);
            assert!(profile
                .remove("other")
                .unwrap_err()
                .contains("changed since the backup"));
            assert_eq!(digest(&profile.live), before);
            assert!(matches!(profile.status().unwrap(), YarnState::Ready));
        }

        #[test]
        fn refuses_to_change_an_explicit_windows_integrity_label() {
            let temp = TempDir::new("yarn_profile_integrity_label");
            let profile = seed(temp.path());
            let note = profile.live.join("Cache/user-note.txt");
            let result = std::process::Command::new(crate::regops::sys_tool("icacls.exe"))
                .arg(&note)
                .args(["/setintegritylevel", "L"])
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "icacls exit: {:?}",
                result.status.code()
            );
            let before = digest(&profile.live);
            assert!(profile
                .remove("other")
                .unwrap_err()
                .contains("changed since the backup"));
            assert_eq!(digest(&profile.live), before);
            assert!(matches!(profile.status().unwrap(), YarnState::Ready));
        }

        #[test]
        fn recovers_incomplete_preparation_and_ignores_a_torn_record() {
            let temp = TempDir::new("yarn_preparing");
            let profile = seed(temp.path());
            let live = tree(&profile.live).unwrap();
            let before = live.content_fingerprint(BYTES).unwrap();
            let mut receipt = Receipt {
                before: before.clone(),
                before_id: id(&live).unwrap(),
                after: None,
                after_id: None,
                cleanup: None,
                transaction: None,
            };
            drop(live);
            profile.save_receipt(&receipt, true).unwrap();
            profile.restore().unwrap();
            assert!(matches!(profile.status().unwrap(), YarnState::Ready));

            // Simulate the interruption between directory creation and identity
            // persistence. Both journal formats must preserve unknown objects.
            for transaction in [None, Some(transaction_id().unwrap())] {
                receipt.transaction = transaction;
                let stage = receipt.staging_path(&profile.stage).unwrap();
                profile.save_receipt(&receipt, true).unwrap();
                write(&stage, "foreign.txt", "preserve");
                profile.restore().unwrap();
                assert_eq!(
                    fs::read_to_string(stage.join("foreign.txt")).unwrap(),
                    "preserve"
                );
                assert!(matches!(profile.status().unwrap(), YarnState::Ready));
            }
            receipt.transaction = Some(transaction_id().unwrap());
            let stage = receipt.staging_path(&profile.stage).unwrap();
            profile.save_receipt(&receipt, true).unwrap();
            fs::create_dir(&stage).unwrap();
            receipt.after_id = Some(fsutil::local_directory_id(&stage).unwrap());
            profile.save_receipt(&receipt, false).unwrap();
            write(&stage, "partial.txt", "partially copied data");
            fs::OpenOptions::new()
                .append(true)
                .open(&profile.receipt)
                .unwrap()
                .write_all(b"e30")
                .unwrap();
            profile.restore().unwrap();
            assert_eq!(digest(&profile.live), before);
            assert!(matches!(profile.status().unwrap(), YarnState::Ready));
            profile.remove("other").unwrap();
            profile.restore().unwrap();
            assert_eq!(digest(&profile.live), before);
            assert!(profile.stage.join("foreign.txt").is_file());
        }

        #[test]
        fn resumes_a_confirmed_discard_without_removing_foreign_objects() {
            let temp = TempDir::new("yarn_discard");
            let profile = seed(temp.path());
            profile.remove("other").unwrap();
            let (mut receipt, receipt_file) = profile.load_receipt().unwrap();
            drop(receipt_file);
            let old = tree(&profile.archive).unwrap();
            receipt.cleanup = Some(Cleanup {
                archive: true,
                objects: cleanup_objects(&old).unwrap(),
            });
            drop(old);
            profile.save_receipt(&receipt, false).unwrap();
            fs::remove_file(profile.archive.join("Cache/user-note.txt")).unwrap();
            write(&profile.archive, "Cache/foreign.txt", "keep");
            assert!(matches!(
                profile.status().unwrap(),
                YarnState::DiscardPending
            ));
            assert!(profile.restore().unwrap_err().contains("confirmed"));
            assert!(profile
                .discard()
                .unwrap_err()
                .contains("outside the recorded operation"));
            let foreign = profile.archive.join("Cache/foreign.txt");
            assert_eq!(fs::read_to_string(&foreign).unwrap(), "keep");
            fs::remove_file(foreign).unwrap();
            profile.discard().unwrap();
            assert!(matches!(profile.status().unwrap(), YarnState::Ready));
        }

        #[test]
        fn cleanup_records_fit_with_the_full_object_budget() {
            let temp = TempDir::new("yarn_cleanup_budget");
            let profile = Profile::new(temp.path());
            let mut receipt = Receipt {
                before: "f".repeat(64),
                before_id: (u32::MAX, u64::MAX),
                after: None,
                after_id: None,
                cleanup: None,
                transaction: None,
            };
            profile.save_receipt(&receipt, true).unwrap();
            receipt.after_id = Some((u32::MAX, u64::MAX));
            profile.save_receipt(&receipt, false).unwrap();
            receipt.after = Some("f".repeat(64));
            profile.save_receipt(&receipt, false).unwrap();
            receipt.cleanup = Some(Cleanup {
                archive: true,
                objects: (0..CAP).map(|n| format!("{n:064x}")).collect(),
            });
            let torn = vec![b'A'; 700_000];
            fs::OpenOptions::new()
                .append(true)
                .open(&profile.receipt)
                .unwrap()
                .write_all(&torn)
                .unwrap();
            profile.save_receipt(&receipt, false).unwrap();
            assert_eq!(
                profile
                    .load_receipt()
                    .unwrap()
                    .0
                    .cleanup
                    .unwrap()
                    .objects
                    .len(),
                CAP
            );
        }

        #[test]
        fn leaves_dependent_layout_unchanged() {
            let temp = TempDir::new("yarn_dependencies");
            let profile = seed(temp.path());
            write(
                &profile.live,
                "Data/global/node_modules/other/package.json",
                r#"{"name":"other","dependencies":{"@team/tool":"1.0.0"}}"#,
            );
            let before = digest(&profile.live);
            assert!(profile
                .remove("@team/tool")
                .unwrap_err()
                .contains("standalone"));
            assert_eq!(digest(&profile.live), before);
            assert!(matches!(profile.status().unwrap(), YarnState::Ready));
        }

        #[test]
        fn refuses_packages_with_a_shared_command_name() {
            let temp = TempDir::new("yarn_shared_command");
            let profile = seed(temp.path());
            write(
                &profile.live,
                "Data/global/node_modules/@team/tool/package.json",
                r#"{"name":"@team/tool","bin":{"tool":"index.js"}}"#,
            );
            write(
                &profile.live,
                "Data/global/node_modules/other/package.json",
                r#"{"name":"other","bin":{"Tool":"index.js"}}"#,
            );
            let before = digest(&profile.live);
            assert!(profile
                .remove("@team/tool")
                .unwrap_err()
                .contains("share the command name"));
            assert_eq!(digest(&profile.live), before);
        }

        #[test]
        fn command_round_trips_yarn_classic_1_22_22_layout() {
            round_trip_yarn_classic_profile(0);
        }

        #[test]
        #[ignore = "writes a near-limit synthetic Yarn profile for manual timing"]
        fn near_limit_yarn_classic_profile_round_trip() {
            round_trip_yarn_classic_profile(BYTES - 1024 * 1024);
        }

        fn round_trip_yarn_classic_profile(payload_bytes: u64) {
            let temp = TempDir::new("yarn_real_layout");
            let profile = Profile::new(temp.path());
            let fixture: std::collections::BTreeMap<String, String> = serde_json::from_str(
                include_str!("../../tests/fixtures/yarn-classic-1.22.22.json"),
            )
            .unwrap();
            for (path, data) in fixture {
                write(&profile.live, &path, &data);
            }
            if payload_bytes > 0 {
                use std::io::Write;
                let payload = vec![42; 1024 * 1024];
                let mut file =
                    fs::File::create(profile.live.join("Data/global/timing-fixture.bin")).unwrap();
                for _ in 0..payload_bytes / payload.len() as u64 {
                    file.write_all(&payload).unwrap();
                }
                file.sync_all().unwrap();
            }
            let home = Some(temp.path());
            let selected = profile.selection("remova-fixture-a");
            let action = || YarnAction::Remove(selected.clone());
            let before = digest(&profile.live);
            assert!(matches!(
                manage_at(YarnAction::Status, home, true, |_| true, || false).unwrap(),
                YarnState::Unavailable
            ));
            assert!(manage_at(action(), home, true, |_| true, || false).is_err());
            assert!(manage_at(action(), home, false, |_| false, || false).is_err());
            assert!(manage_at(action(), home, false, |_| true, || true).is_err());

            let other_operation = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .share_mode(0)
                .open(temp.path().join(OPERATION_LOCK))
                .unwrap();
            assert!(manage_at(action(), home, false, |_| true, || false).is_err());
            drop(other_operation);
            assert_eq!(digest(&profile.live), before);
            assert!(matches!(
                manage_at(action(), home, false, |_| true, || false).unwrap(),
                YarnState::Backup
            ));
            for dir in ["bin", "Data/global/node_modules/.bin"] {
                for suffix in ["", ".cmd"] {
                    assert!(!profile
                        .live
                        .join(dir)
                        .join(format!("remova-fixture-a{suffix}"))
                        .exists());
                    assert!(profile
                        .live
                        .join(dir)
                        .join(format!("remova-fixture-b{suffix}"))
                        .exists());
                }
            }
            for metadata in ["package.json", "yarn.lock", "node_modules/.yarn-integrity"] {
                let contents =
                    fs::read_to_string(profile.live.join("Data/global").join(metadata)).unwrap();
                assert!(!contents.contains("remova-fixture-a"));
                assert!(contents.contains("remova-fixture-b"));
            }
            assert!(matches!(
                manage_at(YarnAction::Status, home, false, |_| true, || false).unwrap(),
                YarnState::Backup
            ));
            assert!(matches!(
                manage_at(YarnAction::Restore, home, false, |_| false, || false).unwrap(),
                YarnState::Ready
            ));
            assert_eq!(digest(&profile.live), before);
        }
    }
}

#[cfg(all(test, windows))]
#[test]
fn recovery_paths_and_ancestors_are_protected_without_matching_live_packages() {
    let parent = Path::new(r"C:\Users\Example\AppData\Local");
    let stage = parent.join(format!("{STAGING}-{}", "a".repeat(32)));
    let receipt = parent.join(format!("{RECEIPT}-{}", "0".repeat(32)));
    for path in [
        parent.join(BACKUP).join("node_modules"),
        parent.join(STAGING),
        parent.join(RECEIPT),
        parent.join(OPERATION_LOCK),
        stage,
        receipt,
    ] {
        assert!(is_state_path(&path, parent, false), "{path:?}");
        assert!(is_state_path(&path, parent, true), "{path:?}");
    }
    assert!(is_state_path(parent, parent, true));
    assert!(!is_state_path(parent, parent, false));
    assert!(!is_state_path(&parent.join("Yarn"), parent, true));
    assert!(!is_state_path(
        &parent.join(format!("{BACKUP}Extra")),
        parent,
        true
    ));
    assert!(!is_state_path(
        &parent.join("Vendor").join(BACKUP),
        parent,
        true
    ));
}

#[cfg(windows)]
pub fn manage(action: YarnAction) -> Result<YarnState, String> {
    windows::manage(action)
}
