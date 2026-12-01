//! Back up and replace a bounded, default per-user Yarn Classic installation.
//! Live files are never removed individually. The original directory is kept
//! under a verified sibling name until the user restores or discards it.

use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum YarnState {
    Unavailable,
    Ready,
    Backup,
    Recovery,
    DiscardPending,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum YarnAction {
    Status,
    Remove { name: String },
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
    use super::{layout, YarnAction, YarnState};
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
                stage: parent.join("Yarn.Remova-staging"),
                archive: parent.join("Yarn.Remova-backup"),
                receipt: parent.join("Yarn.Remova-receipt.json"),
            }
        }

        fn status(&self) -> Result<YarnState, String> {
            let live = exists(&self.live)?;
            let stage = exists(&self.stage)?;
            let archive = exists(&self.archive)?;
            let receipt = exists(&self.receipt)?;
            if receipt
                && live
                && !stage
                && self
                    .load_receipt()
                    .is_ok_and(|(r, _)| r.cleanup.is_some_and(|c| c.archive))
            {
                return Ok(YarnState::DiscardPending);
            }
            Ok(match (live, stage, archive, receipt) {
                (true, false, false, false) => YarnState::Ready,
                (false, false, false, false) => YarnState::Unavailable,
                (true, false, true, true) => YarnState::Backup,
                _ => YarnState::Recovery,
            })
        }

        fn remove(&self, name: &str) -> Result<(), String> {
            if !matches!(self.status()?, YarnState::Ready) {
                return Err(
                    "Resolve the existing Yarn backup before removing another package".into(),
                );
            }
            let mut live = tree(&self.live)?;
            let before_id = id(&live)?;
            let plan = layout::plan(&live, name)?;
            let before = live.content_fingerprint(BYTES)?;
            let mut receipt = Receipt {
                before,
                before_id,
                after: None,
                after_id: None,
                cleanup: None,
            };
            self.save_receipt(&receipt, true)
                .map_err(|e| format!("create Yarn recovery record: {e}"))?;
            std::fs::create_dir(&self.stage)
                .map_err(|e| format!("create Yarn staging directory: {e}"))?;
            let stage_id = fsutil::local_directory_id(&self.stage).map_err(|e| e.to_string())?;
            receipt.after_id = Some(stage_id);
            self.save_receipt(&receipt, false)
                .map_err(|e| format!("record Yarn staging identity: {e}"))?;
            let staged = (|| {
                {
                    let _stage_root = pin_stage(&self.stage, stage_id)?;
                    live.copy_to(&self.stage)
                        .map_err(|e| format!("copy Yarn profile: {e}"))?;
                    live.preserve_plain_profile_metadata(&self.stage)
                        .map_err(|e| format!("preserve Yarn profile metadata: {e}"))?;
                }
                same(&tree(&self.stage)?, stage_id, &receipt.before)?;
                let stage_root = pin_stage(&self.stage, stage_id)?;
                for path in plan.files {
                    Tree::with_entry_limit(&self.stage.join(path), CAP)
                        .and_then(Tree::remove)
                        .map_err(|e| e.to_string())?;
                }
                for (path, text) in plan.metadata {
                    fsutil::write_bytes_atomic(&self.stage.join(path), text.as_bytes())
                        .map_err(|e| e.to_string())?;
                }
                drop(stage_root);
                let stage = tree(&self.stage)?;
                if id(&stage)? != stage_id {
                    return Err("Yarn staging directory changed".into());
                }
                let after = stage.content_fingerprint(BYTES)?;
                Ok((stage, after))
            })();
            let (mut stage, after) = match staged {
                Ok(result) => result,
                Err(error) => {
                    return match remove_own_stage(&self.stage, stage_id) {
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
            receipt.after = Some(after);
            self.save_receipt(&receipt, false)
                .map_err(|e| format!("record prepared Yarn backup: {e}"))?;

            rename(&mut live, &self.live, &self.archive)
                .map_err(|e| format!("keep original Yarn profile: {e}"))?;
            let verify_and_publish = (|| {
                let backup = live
                    .resnapshot_renamed(&self.archive, CAP)
                    .map_err(|e| e.to_string())?;
                same(&backup, receipt.before_id, &receipt.before)?;
                rename(&mut stage, &self.stage, &self.live)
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
            receipt.check_after(&active)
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
            let temp = fsutil::atomic_tmp_path(&self.receipt);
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
                if exists(&self.stage)? {
                    let staged =
                        Tree::with_entry_limit(&self.stage, CAP).map_err(|e| e.to_string())?;
                    let owned = receipt.after_id == Some(id(&staged)?);
                    if !staged.is_dir() || !owned {
                        return Err("Yarn staging directory changed".into());
                    }
                    return self.start_cleanup(receipt, receipt_file, staged, false);
                }
                return receipt_file.remove().map_err(|e| e.to_string());
            }
            if exists(&self.stage)? {
                let staged = tree(&self.stage)?;
                receipt.check_after(&staged)?;
            }
            if exists(&self.archive)? {
                let mut backup = tree(&self.archive)?;
                same(&backup, receipt.before_id, &receipt.before)?;
                if exists(&self.live)? {
                    let mut live = tree(&self.live)?;
                    receipt.check_after(&live)?;
                    rename(&mut live, &self.live, &self.stage)?;
                    let check = live
                        .resnapshot_renamed(&self.stage, CAP)
                        .map_err(|e| e.to_string())
                        .and_then(|moved| receipt.check_after(&moved));
                    if let Err(error) =
                        check.and_then(|()| rename(&mut backup, &self.archive, &self.live))
                    {
                        return match rename(&mut live, &self.stage, &self.live) {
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
            if exists(&self.stage)? {
                let staged = Tree::with_security(&self.stage, CAP).map_err(|e| e.to_string())?;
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
                &self.archive
            } else {
                &self.stage
            };
            let tree = match owned {
                Some(tree) => Some(tree),
                None if exists(path)? => {
                    Some(Tree::with_entry_limit(path, CAP).map_err(|e| e.to_string())?)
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

    pub(super) fn manage(action: YarnAction) -> Result<YarnState, String> {
        if crate::is_elevated()? {
            return if matches!(action, YarnAction::Status) {
                Ok(YarnState::Unavailable)
            } else {
                Err("Run Remova without administrator rights to manage Yarn".into())
            };
        }
        let home = crate::sysops::known_folder(&::windows::Win32::UI::Shell::FOLDERID_LocalAppData)
            .ok_or("Local app data is unavailable")?;
        let profile = Profile::new(&home);
        let status = profile.status()?;
        let global = profile.live.join("Data/global");
        if matches!(action, YarnAction::Status) {
            return if matches!(status, YarnState::Ready) && !uses_default_configuration(&global) {
                Ok(YarnState::Unavailable)
            } else {
                Ok(status)
            };
        }
        let _guard = crate::executor::CLEANUP_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _parents = fsutil::pin_local_scan_path(&home).map_err(|e| e.to_string())?;
        let operation = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .custom_flags(0x0020_0000) // FILE_FLAG_OPEN_REPARSE_POINT
            .open(home.join("Yarn.Remova-operation.lock"))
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
        if crate::executor::reboot::any_pending() {
            return Err(crate::executor::reboot::PENDING_MESSAGE.into());
        }
        match action {
            YarnAction::Status => unreachable!(),
            YarnAction::Remove { name } => {
                if !uses_default_configuration(&global) {
                    return Err(
                        "Yarn removal requires the default per-user global and bin directories"
                            .into(),
                    );
                }
                profile.remove(&name)?;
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
            fs::rename(&profile.live, &profile.stage).unwrap();
            assert!(matches!(profile.status().unwrap(), YarnState::Recovery));
            profile.restore().unwrap();
            assert_eq!(digest(&profile.live), before);
            assert!(!profile.stage.exists());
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
            };
            drop(live);
            profile.save_receipt(&receipt, true).unwrap();
            profile.restore().unwrap();
            assert!(matches!(profile.status().unwrap(), YarnState::Ready));

            profile.save_receipt(&receipt, true).unwrap();
            fs::create_dir(&profile.stage).unwrap();
            receipt.after_id = Some(fsutil::local_directory_id(&profile.stage).unwrap());
            profile.save_receipt(&receipt, false).unwrap();
            write(&profile.stage, "partial.txt", "partially copied data");
            fs::OpenOptions::new()
                .append(true)
                .open(&profile.receipt)
                .unwrap()
                .write_all(b"e30")
                .unwrap();
            profile.restore().unwrap();
            assert_eq!(digest(&profile.live), before);
            assert!(matches!(profile.status().unwrap(), YarnState::Ready));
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
        #[ignore = "requires a local Yarn Classic installation fixture"]
        fn round_trip_actual_yarn_layout() {
            let source = PathBuf::from(std::env::var_os("REMOVA_YARN_FIXTURE_ROOT").unwrap());
            let temp = TempDir::new("yarn_real_layout");
            let profile = Profile::new(temp.path());
            tree(&source).unwrap().copy_to(&profile.live).unwrap();
            let before = digest(&profile.live);
            profile.remove("remova-fixture-a").unwrap();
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
            profile.restore().unwrap();
            assert_eq!(digest(&profile.live), before);
        }
    }
}

#[cfg(windows)]
pub fn manage(action: YarnAction) -> Result<YarnState, String> {
    windows::manage(action)
}
