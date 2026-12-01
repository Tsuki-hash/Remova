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
    use serde::{Deserialize, Serialize};
    use std::io::Write;
    use std::path::{Path, PathBuf};

    const CAP: usize = 10_000;
    const BYTES: u64 = 128 * 1024 * 1024;

    #[derive(Deserialize, Serialize)]
    #[serde(deny_unknown_fields)]
    struct Receipt {
        before: String,
        after: String,
        before_id: (u32, u64),
        after_id: (u32, u64),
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
            let before = live.content_fingerprint(BYTES)?;
            let plan = layout::plan(&live, name)?;
            crate::backup::create_private_session_dir(&self.stage).map_err(|e| e.to_string())?;
            let stage_id = fsutil::local_directory_id(&self.stage).map_err(|e| e.to_string())?;
            let staged = (|| {
                {
                    let _stage_root = pin_stage(&self.stage, stage_id)?;
                    live.copy_to(&self.stage).map_err(|e| e.to_string())?;
                }
                same(&tree(&self.stage)?, stage_id, &before)?;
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
                        Ok(()) => Err(error),
                        Err(cleanup) => Err(format!("{error}; Yarn staging kept: {cleanup}")),
                    };
                }
            };
            let receipt = Receipt {
                before,
                after,
                before_id,
                after_id: stage_id,
            };
            let bytes = serde_json::to_vec(&receipt).map_err(|e| e.to_string())?;
            let mut file = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&self.receipt)
                .map_err(|e| e.to_string())?;
            file.write_all(&bytes)
                .and_then(|()| file.sync_all())
                .map_err(|e| e.to_string())?;
            drop(file);

            rename(&mut live, &self.live, &self.archive)?;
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
            same(&active, receipt.after_id, &receipt.after)
        }

        fn load_receipt(&self) -> Result<(Receipt, Tree), String> {
            let file = Tree::new(&self.receipt).map_err(|e| e.to_string())?;
            let text = file.read_text(&self.receipt).map_err(|e| e.to_string())?;
            let receipt = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            Ok((receipt, file))
        }

        fn restore(&self) -> Result<(), String> {
            let (receipt, receipt_file) = self.load_receipt()?;
            if exists(&self.stage)? {
                let staged = tree(&self.stage)?;
                same(&staged, receipt.after_id, &receipt.after)?;
            }
            if exists(&self.archive)? {
                let mut backup = tree(&self.archive)?;
                same(&backup, receipt.before_id, &receipt.before)?;
                if exists(&self.live)? {
                    let mut live = tree(&self.live)?;
                    same(&live, receipt.after_id, &receipt.after)?;
                    rename(&mut live, &self.live, &self.stage)?;
                    let check = live
                        .resnapshot_renamed(&self.stage, CAP)
                        .map_err(|e| e.to_string())
                        .and_then(|moved| same(&moved, receipt.after_id, &receipt.after));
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
                let staged = tree(&self.stage)?;
                same(&staged, receipt.after_id, &receipt.after)?;
                drop(staged);
                remove_own_stage(&self.stage, receipt.after_id)?;
            }
            receipt_file.remove().map_err(|e| e.to_string())
        }

        fn discard(&self) -> Result<(), String> {
            if !matches!(self.status()?, YarnState::Backup) {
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
                || leaf.file_identity().map_err(|e| e.to_string())? != receipt.after_id
            {
                return Err("Yarn live profile was replaced".into());
            }
            let old = Tree::with_entry_limit(&self.archive, CAP).map_err(|e| e.to_string())?;
            same(&old, receipt.before_id, &receipt.before)?;
            old.remove().map_err(|e| e.to_string())?;
            receipt_file.remove().map_err(|e| e.to_string())
        }
    }

    fn uses_default_configuration(global: &Path) -> bool {
        let configured = crate::cliglobals::roots_from_env().yarn_global;
        if configured.as_deref() != Some(global)
            || [
                "YARN_PREFIX",
                "PREFIX",
                "YARN_RC_FILENAME",
                "NPM_CONFIG_PREFIX",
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
        std::iter::once(user.as_path())
            .chain(cwd.ancestors())
            .all(|dir| {
                [".yarnrc", ".npmrc"].iter().all(|name| {
                    let path = dir.join(name);
                    match std::fs::OpenOptions::new().read(true).open(path) {
                        Ok(file) => {
                            use std::io::Read;
                            let mut text = String::new();
                            file.take(32 * 1024 + 1).read_to_string(&mut text).is_ok()
                                && text.len() <= 32 * 1024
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
            })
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
            write(&profile.live, "Cache/user-note.txt", "later changes");
            assert!(profile.restore().unwrap_err().contains("changed"));
            assert_eq!(
                fs::read_to_string(profile.live.join("Cache/user-note.txt")).unwrap(),
                "later changes"
            );
            assert_eq!(digest(&profile.archive), before);
            write(&profile.live, "Cache/user-note.txt", "untouched");
            fs::rename(&profile.live, &profile.stage).unwrap();
            assert!(matches!(profile.status().unwrap(), YarnState::Recovery));
            profile.restore().unwrap();
            assert_eq!(digest(&profile.live), before);
            assert!(!profile.stage.exists());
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
