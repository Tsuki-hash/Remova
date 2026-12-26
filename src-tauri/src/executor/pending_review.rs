//! Per-user restart reminders. Only live uninstall receipts can arm a cleanup.

use super::reboot::{self, GateStatus};
use super::uninstall::{check_registration, RegistrationState};
use super::uninstall_review::replacement_state;
use crate::apps::{scan_install_registrations, InstalledApp, ScannedApp};
use crate::fsutil;
use serde::{Deserialize, Serialize};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const MAX_RECORDS: usize = 32;
const MAX_BYTES: usize = 512 * 1024;
const UNAVAILABLE: &str = "pending_review:unavailable";
const CORRUPT: &str = "pending_review:corrupt";
static FILE: Mutex<()> = Mutex::new(());

#[derive(Deserialize, Serialize)]
struct Reminder {
    id: u32,
    boot: Option<String>,
    name: String,
    version: String,
    publisher: String,
    source: String,
    registry_key: String,
    install_location: String,
    aliases: Vec<String>,
}

impl Reminder {
    fn scanned(&self) -> ScannedApp {
        ScannedApp {
            app: InstalledApp {
                name: self.name.clone(),
                version: self.version.clone(),
                publisher: self.publisher.clone(),
                source: self.source.clone(),
                registry_key: self.registry_key.clone(),
                install_location: self.install_location.clone(),
                uninstall_string: String::new(),
                quiet_uninstall_string: String::new(),
                estimated_size_kb: 0,
                install_date: String::new(),
                display_icon: String::new(),
            },
            registration_aliases: self.aliases.clone(),
        }
    }
}

#[derive(Default, Deserialize, Serialize)]
struct Reminders {
    sequence: u32,
    rows: Vec<Reminder>,
}

#[derive(Serialize)]
pub(crate) struct PendingReview {
    hidden: bool,
    id: u32,
    name: String,
    version: String,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ReviewStatus {
    AwaitingRestart,
    Installed,
    Removed,
    Unverified,
}

fn profile_file() -> Result<PathBuf, String> {
    #[cfg(windows)]
    if let Some(root) =
        crate::sysops::lookup_known_folder(&windows::Win32::UI::Shell::FOLDERID_LocalAppData)
    {
        return Ok(root
            .join("Remova")
            .join("pending-uninstall-reviews.v1.json"));
    }
    Err(UNAVAILABLE.into())
}

fn load(path: &Path) -> Result<Reminders, String> {
    #[cfg(windows)]
    let opened = fsutil::open_local_regular_file(path);
    #[cfg(not(windows))]
    let opened = std::fs::File::open(path);
    let file = match opened {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Reminders::default()),
        Err(_) => return Err(UNAVAILABLE.into()),
    };
    let mut bytes = Vec::new();
    file.take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| UNAVAILABLE)?;
    decode(&bytes)
}

fn decode(bytes: &[u8]) -> Result<Reminders, String> {
    if bytes.len() > MAX_BYTES {
        return Err(CORRUPT.into());
    }
    let saved: Reminders = serde_json::from_slice(bytes).map_err(|_| CORRUPT)?;
    if saved.rows.len() > MAX_RECORDS {
        return Err(CORRUPT.into());
    }
    Ok(saved)
}

#[cfg(windows)]
fn quarantine_corrupt(path: &Path) -> Result<bool, String> {
    let _lock = FILE.lock().map_err(|_| UNAVAILABLE)?;
    let mut snapshot = match fsutil::PinnedLocalDeleteTree::with_rename_security(path, 1) {
        Ok(snapshot) => snapshot,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
        Err(_) => return Err(UNAVAILABLE.into()),
    };
    let bytes = snapshot
        .read_file_prefix(path, MAX_BYTES + 1)
        .map_err(|_| UNAVAILABLE)?;
    if decode(&bytes).is_ok() {
        return Ok(false);
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| UNAVAILABLE)?
        .as_nanos();
    let archive = path.with_file_name(format!("pending-uninstall-reviews.corrupt-{now}.json"));
    crate::migrate::finishing::rename_to_sibling(
        snapshot.release_children_for_rename(),
        path,
        &archive,
    )
    .map_err(|_| UNAVAILABLE)?;
    Ok(true)
}

pub(crate) fn reset_corrupt(approved: bool) -> Result<bool, String> {
    if !approved {
        return Ok(false);
    }
    #[cfg(windows)]
    return quarantine_corrupt(&profile_file()?);
    #[cfg(not(windows))]
    return Err(UNAVAILABLE.into());
}

fn transact(
    path: &Path,
    change: impl FnOnce(&mut Reminders) -> Result<(), String>,
) -> Result<(), String> {
    let _lock = FILE.lock().map_err(|_| UNAVAILABLE)?;
    let parent = path.parent().ok_or(UNAVAILABLE)?;
    let _pins = fsutil::create_dirs_pinned(parent).map_err(|_| UNAVAILABLE)?;
    let mut state = load(path)?;
    change(&mut state)?;
    let json = serde_json::to_vec(&state).map_err(|_| UNAVAILABLE)?;
    if json.len() > MAX_BYTES {
        return Err(UNAVAILABLE.into());
    }
    fsutil::write_bytes_atomic(path, &json).map_err(|_| UNAVAILABLE.into())
}

fn save(path: &Path, scanned: &ScannedApp, boot: Option<String>) -> Result<(), String> {
    let app = &scanned.app;
    transact(path, |state| {
        state.sequence = state.sequence.checked_add(1).ok_or(UNAVAILABLE)?;
        state.rows.retain(|row| {
            (
                row.source.as_str(),
                row.registry_key.as_str(),
                row.name.as_str(),
            ) != (
                app.source.as_str(),
                app.registry_key.as_str(),
                app.name.as_str(),
            )
        });
        state.rows.insert(
            0,
            Reminder {
                id: state.sequence,
                boot,
                name: app.name.clone(),
                version: app.version.clone(),
                publisher: app.publisher.clone(),
                source: app.source.clone(),
                registry_key: app.registry_key.clone(),
                install_location: app.install_location.clone(),
                aliases: scanned.registration_aliases.clone(),
            },
        );
        state.rows.truncate(MAX_RECORDS);
        Ok(())
    })
}

#[cfg(not(test))]
pub(super) fn remember(scanned: &ScannedApp) -> Result<(), String> {
    save(&profile_file()?, scanned, reboot::system_boot_id())
}

pub(crate) fn list() -> Result<Vec<PendingReview>, String> {
    let _lock = FILE.lock().map_err(|_| UNAVAILABLE)?;
    Ok(public_rows(
        load(&profile_file()?)?,
        &crate::ignore::load_checked()?,
    ))
}

fn public_rows(reminders: Reminders, rules: &crate::ignore::IgnoreList) -> Vec<PendingReview> {
    reminders
        .rows
        .into_iter()
        .map(|row| {
            let hidden = crate::ignore::is_app_ignored(
                rules,
                &row.name,
                &row.publisher,
                &row.install_location,
            );
            PendingReview {
                id: row.id,
                hidden,
                name: if hidden { String::new() } else { row.name },
                version: if hidden { String::new() } else { row.version },
            }
        })
        .collect()
}

pub(crate) fn dismiss(id: u32) -> Result<(), String> {
    transact(&profile_file()?, |state| {
        state.rows.retain(|row| row.id != id);
        Ok(())
    })
}

fn inspect(
    saved_boot: Option<&str>,
    current_boot: Option<&str>,
    gate: GateStatus,
    registration: impl FnOnce() -> RegistrationState,
) -> ReviewStatus {
    match (saved_boot, current_boot, gate) {
        (_, _, GateStatus::Corrupt) | (None, _, _) | (_, None, _) => ReviewStatus::Unverified,
        (saved, current, gate) if saved == current || gate == GateStatus::Pending => {
            ReviewStatus::AwaitingRestart
        }
        _ => match registration() {
            RegistrationState::Present => ReviewStatus::Installed,
            RegistrationState::Removed => ReviewStatus::Removed,
            RegistrationState::Unverified => ReviewStatus::Unverified,
        },
    }
}

fn review_registration(scanned: &ScannedApp) -> RegistrationState {
    // The review store grants no authority. Only read canonical uninstall
    // records or package families, even if a local reminder was edited.
    fn allowed_key(key: &str) -> bool {
        let Some((view, subkey)) = key.split_once('\\') else {
            return false;
        };
        match view {
            "Store" => !subkey.is_empty() && !subkey.contains('\\'),
            "HKCU" | "HKLM64" | "HKLM32" => subkey
                .strip_prefix("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\")
                .is_some_and(|leaf| !leaf.is_empty() && !leaf.contains('\\')),
            _ => false,
        }
    }
    let app = &scanned.app;
    if !std::iter::once(&app.registry_key)
        .chain(&scanned.registration_aliases)
        .all(|key| allowed_key(key))
    {
        return RegistrationState::Unverified;
    }
    let result = check_registration(scanned, &[]);
    if result != RegistrationState::Removed {
        return result;
    }
    let (rows, completeness) = scan_install_registrations();
    let state = replacement_state(app, &rows);
    if state != RegistrationState::Present
        && (completeness.status != crate::scan_contract::ScanStatus::Complete
            || !completeness.failed_roots.is_empty())
    {
        return RegistrationState::Unverified;
    }
    state
}

pub(crate) fn check(id: u32) -> Result<ReviewStatus, String> {
    let saved = {
        let _lock = FILE.lock().map_err(|_| UNAVAILABLE)?;
        load(&profile_file()?)?
            .rows
            .into_iter()
            .find(|row| row.id == id)
            .ok_or(UNAVAILABLE)?
    };
    Ok(inspect(
        saved.boot.as_deref(),
        reboot::system_boot_id().as_deref(),
        reboot::gate_status(),
        || review_registration(&saved.scanned()),
    ))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn quarantine_preserves_invalid_bytes_and_the_next_reminder_can_be_saved() {
        let temp = crate::test_support::TempDir::new("pending_review_quarantine");
        let path = temp.path().join("reviews.json");
        let valid = br#"{"sequence":0,"rows":[]}"#;
        std::fs::write(&path, valid).unwrap();
        assert!(!quarantine_corrupt(&path).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), valid);

        for data in [b"broken JSON".to_vec(), vec![b'X'; MAX_BYTES + 10]] {
            std::fs::write(&path, &data).unwrap();
            assert_eq!(load(&path).err().as_deref(), Some(CORRUPT));
            assert!(quarantine_corrupt(&path).unwrap());
            assert!(!path.exists());
            assert!(std::fs::read_dir(temp.path()).unwrap().any(|entry| {
                std::fs::read(entry.unwrap().path()).is_ok_and(|bytes| bytes == data)
            }));
            transact(&path, |state| {
                state.sequence = 1;
                Ok(())
            })
            .unwrap();
            assert_eq!(load(&path).unwrap().sequence, 1);
        }
    }

    #[test]
    fn review_after_restart_finds_new_product_codes_at_equivalent_locations() {
        let _lock = crate::test_support::EnvLock::new();
        let dir = crate::test_support::TempDir::new("restart-reinstall");
        let fixture = dir.subdir("New Product");
        let _env = crate::test_support::EnvVar::set("REMOVA_RESTART_TEST", dir.path().as_os_str());
        let old=Reminder{id:1,boot:Some("previous".into()),name:"Restart Fixture".into(),version:"1".into(),
          publisher:"Fixture".into(),source:"HKCU".into(),
          registry_key:r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\RemovaReviewFixtureNeverInstalled".into(),
          install_location:fixture.display().to_string(),aliases:vec![]}.scanned();
        let get = |location: &str, unnamed: bool| {
            let mut live = old.app.clone();
            live.registry_key.push_str("-reinstalled");
            live.uninstall_string = "inert.exe --new-product".into();
            live.install_location = location.into();
            if unnamed {
                live.name.clear();
            }
            let _source = crate::apps::inventory_test_support::use_source(move || {
                (
                    vec![live.clone()],
                    crate::scan_contract::ScanCompleteness::complete(),
                )
            });
            inspect(Some("previous"), Some("now"), GateStatus::Clear, || {
                review_registration(&old)
            })
        };
        assert_eq!(
            get(r"%REMOVA_RESTART_TEST%\New Product Plus", false),
            ReviewStatus::Removed
        );
        assert_eq!(
            get(r"%REMOVA_RESTART_TEST%\New Product", false),
            ReviewStatus::Installed
        );
        assert_eq!(
            get(r"%REMOVA_RESTART_TEST%\New Product\Data", true),
            ReviewStatus::Installed
        );
        assert_eq!(
            get(&dir.join("UNKNOWN~").display().to_string(), false),
            ReviewStatus::Unverified
        );
    }

    #[test]
    fn after_restart_reviews_live_registration_and_never_treats_unknown_as_absent() {
        assert_eq!(
            inspect(Some("old"), Some("old"), GateStatus::Clear, || panic!(
                "before reboot"
            )),
            ReviewStatus::AwaitingRestart
        );
        assert_eq!(
            inspect(Some("old"), Some("new"), GateStatus::Pending, || panic!(
                "gate pending"
            )),
            ReviewStatus::AwaitingRestart
        );
        assert_eq!(
            inspect(Some("old"), None, GateStatus::Clear, || panic!(
                "unknown boot"
            )),
            ReviewStatus::Unverified
        );
        assert_eq!(
            inspect(Some("old"), Some("new"), GateStatus::Corrupt, || panic!(
                "corrupt gate"
            )),
            ReviewStatus::Unverified
        );
        for (registration, expected) in [
            (RegistrationState::Present, ReviewStatus::Installed),
            (RegistrationState::Removed, ReviewStatus::Removed),
            (RegistrationState::Unverified, ReviewStatus::Unverified),
        ] {
            assert_eq!(
                inspect(Some("old"), Some("new"), GateStatus::Clear, || registration),
                expected
            );
        }
    }

    #[test]
    fn local_reminder_survives_reads_without_carrying_uninstall_commands() {
        let lab = crate::test_support::TempDir::new("pending_review");
        let path = lab.join("review.json");
        assert!(load(&path).unwrap().rows.is_empty());
        let scanned = Reminder {
            id: 0,
            boot: None,
            name: "Demo".into(),
            version: "2".into(),
            publisher: "Vendor".into(),
            source: "HKCU".into(),
            registry_key: r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Demo".into(),
            install_location: r"C:\Apps\Demo".into(),
            aliases: vec![],
        }
        .scanned();
        save(&path, &scanned, Some("old".into())).unwrap();
        assert_eq!(load(&path).unwrap().rows[0].boot.as_deref(), Some("old"));
        assert!(!std::fs::read_to_string(&path)
            .unwrap()
            .contains("uninstall_string"));
        save(&path, &scanned, Some("new".into())).unwrap();
        assert_eq!(load(&path).unwrap().rows[0].id, 2);
        assert_eq!(load(&path).unwrap().rows.len(), 1);
        let mut sibling = scanned.clone();
        sibling.app.source = "HKLM32".into();
        sibling.app.registry_key = r"HKLM32\Software\Other".into();
        sibling.app.install_location = r"C:\Other".into();
        sibling.app.publisher = "Independent".into();
        sibling.app.version = "9".into();
        save(&path, &sibling, Some("new".into())).unwrap();
        for (index, rules) in [
            crate::ignore::IgnoreList {
                names: vec!["demo".into()],
                ..Default::default()
            },
            crate::ignore::IgnoreList {
                publishers: vec!["Vendor".into()],
                ..Default::default()
            },
            crate::ignore::IgnoreList {
                paths: vec![r"C:\Apps".into()],
                ..Default::default()
            },
        ]
        .into_iter()
        .enumerate()
        {
            let rows = public_rows(load(&path).unwrap(), &rules);
            assert_eq!(rows.len(), 2);
            let masked = rows.iter().find(|row| row.id == 2).unwrap();
            assert!(masked.name.is_empty() && masked.version.is_empty());
            assert_eq!(rows.iter().any(|row| row.version == "9"), index != 0);
        }
        assert!(public_rows(load(&path).unwrap(), &Default::default())
            .iter()
            .any(|r| r.name == "Demo" && r.version == "2"));
    }
}
