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
pub(crate) const STALE: &str = "pending_review:stale";

struct Generation {
    identity: (u64, [u8; 16]),
    digest: String,
    account: String,
    rules: String,
    tokens: Vec<String>,
}

// Only the current projection is retained. Every committed mutation discards it.
static FILE: Mutex<Option<Generation>> = Mutex::new(None);

#[cfg(test)]
thread_local! { static TEST_PROFILE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) }; }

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
    #[serde(skip)]
    identity: (u64, [u8; 16]),
    #[serde(skip)]
    digest: String,
    #[serde(skip)]
    tokens: Vec<String>,
}

#[derive(Serialize)]
pub(crate) struct PendingReview {
    hidden: bool,
    review_ref: String,
    has_location: bool,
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
    #[cfg(test)]
    if let Some(path) = TEST_PROFILE.with(|f| f.borrow().clone()) {
        return Ok(path);
    }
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
    let identity = fsutil::object_identity(&file).map_err(|_| UNAVAILABLE)?;
    let mut bytes = Vec::new();
    file.take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| UNAVAILABLE)?;
    let mut state = decode(&bytes)?;
    state.identity = identity;
    state.digest = crate::path_seal::map_digest(&bytes);
    if state.digest.is_empty() {
        return Err(UNAVAILABLE.into());
    }
    Ok(state)
}

fn decode(bytes: &[u8]) -> Result<Reminders, String> {
    if bytes.len() > MAX_BYTES {
        return Err(CORRUPT.into());
    }
    let saved: Reminders = serde_json::from_slice(bytes).map_err(|_| CORRUPT)?;
    validate_ids(&saved)?;
    Ok(saved)
}

// Removed reminders leave gaps. A future allocation must never collide
// with a live row, even when the persisted counter was damaged.
fn validate_ids(saved: &Reminders) -> Result<(), String> {
    let mut ids = std::collections::HashSet::new();
    if saved.rows.len() > MAX_RECORDS
        || saved
            .rows
            .iter()
            .any(|r| r.id == 0 || r.id > saved.sequence || !ids.insert(r.id))
    {
        return Err(CORRUPT.into());
    }
    Ok(())
}

#[cfg(windows)]
fn quarantine_corrupt(path: &Path) -> Result<bool, String> {
    let mut generation = FILE.lock().map_err(|_| UNAVAILABLE)?;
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
    *generation = None;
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
    let mut generation = FILE.lock().map_err(|_| UNAVAILABLE)?;
    let parent = path.parent().ok_or(UNAVAILABLE)?;
    let _pins = fsutil::create_dirs_pinned(parent).map_err(|_| UNAVAILABLE)?;
    let mut state = load(path)?;
    change(&mut state)?;
    commit(path, &state, &mut generation)
}

fn commit(
    path: &Path,
    state: &Reminders,
    generation: &mut Option<Generation>,
) -> Result<(), String> {
    validate_ids(state)?;
    let json = serde_json::to_vec(state).map_err(|_| UNAVAILABLE)?;
    if json.len() > MAX_BYTES {
        return Err(UNAVAILABLE.into());
    }
    fsutil::write_bytes_atomic(path, &json).map_err(|_| UNAVAILABLE)?;
    *generation = None;
    Ok(())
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

fn snapshot(
    path: &Path,
    generation: &mut Option<Generation>,
) -> Result<(Reminders, crate::ignore::IgnoreList), String> {
    let (rules, marker) = crate::inventory::visibility().map_err(|_| UNAVAILABLE)?;
    let account = crate::sysops::current_user_sid().ok_or(UNAVAILABLE)?;
    let mut saved = match load(path) {
        Ok(saved) => saved,
        Err(error) => {
            *generation = None;
            return Err(error);
        }
    };
    if !generation.as_ref().is_some_and(|g| {
        g.identity == saved.identity
            && g.digest == saved.digest
            && g.account == account
            && g.rules == marker
    }) {
        *generation = None;
        let tokens = saved
            .rows
            .iter()
            .map(|_| crate::inventory::token())
            .collect::<Result<Vec<_>, _>>()?;
        *generation = Some(Generation {
            identity: saved.identity,
            digest: saved.digest.clone(),
            account,
            rules: marker,
            tokens,
        });
    }
    saved
        .tokens
        .clone_from(&generation.as_ref().ok_or(UNAVAILABLE)?.tokens);
    Ok((saved, rules))
}

fn index(saved: &Reminders, id: u32, reference: &str) -> Result<usize, String> {
    saved
        .rows
        .iter()
        .zip(&saved.tokens)
        .position(|(row, token)| row.id == id && token == reference)
        .ok_or_else(|| STALE.into())
}

pub(crate) fn list() -> Result<Vec<PendingReview>, String> {
    list_at(&profile_file()?)
}
fn list_at(path: &Path) -> Result<Vec<PendingReview>, String> {
    let mut generation = FILE.lock().map_err(|_| UNAVAILABLE)?;
    let (saved, rules) = snapshot(path, &mut generation)?;
    Ok(public_rows(saved, &rules))
}

fn public_rows(reminders: Reminders, rules: &crate::ignore::IgnoreList) -> Vec<PendingReview> {
    reminders
        .rows
        .into_iter()
        .enumerate()
        .map(|(i, row)| {
            let hidden = crate::ignore::is_app_ignored(
                rules,
                &row.name,
                &row.publisher,
                &row.install_location,
            );
            PendingReview {
                id: row.id,
                review_ref: reminders.tokens.get(i).cloned().unwrap_or_default(),
                has_location: !hidden && !row.install_location.trim().is_empty(),
                hidden,
                name: if hidden { String::new() } else { row.name },
                version: if hidden { String::new() } else { row.version },
            }
        })
        .collect()
}

pub(crate) fn dismiss(id: u32, reference: &str) -> Result<(), String> {
    dismiss_at(&profile_file()?, id, reference)
}

fn dismiss_at(path: &Path, id: u32, reference: &str) -> Result<(), String> {
    let mut generation = FILE.lock().map_err(|_| UNAVAILABLE)?;
    let (mut saved, _) = snapshot(path, &mut generation)?;
    let i = index(&saved, id, reference)?;
    saved.rows.remove(i);
    commit(path, &saved, &mut generation)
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
    // The reminder did not record the original expansion. Today's environment
    // cannot prove a replacement, but direct registration above still can.
    if app.install_location.matches('%').nth(1).is_some() {
        return RegistrationState::Unverified;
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

fn visible(id: u32, reference: &str) -> Result<Reminder, String> {
    let mut generation = FILE.lock().map_err(|_| UNAVAILABLE)?;
    let (mut saved, rules) = snapshot(&profile_file()?, &mut generation)?;
    let i = index(&saved, id, reference)?;
    let row = saved.rows.swap_remove(i);
    if crate::ignore::is_app_ignored(&rules, &row.name, &row.publisher, &row.install_location) {
        return Err(STALE.into());
    }
    Ok(row)
}

fn valid_boot(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) && id.bytes().any(|b| b != b'0')
}

fn status(saved: &Reminder, boot: Option<&str>) -> ReviewStatus {
    let prior = saved
        .boot
        .as_deref()
        .filter(|value| valid_boot(value))
        .map(str::to_ascii_lowercase);
    inspect(
        prior.as_deref(),
        boot.filter(|value| valid_boot(value)),
        reboot::gate_status(),
        || review_registration(&saved.scanned()),
    )
}

pub(crate) fn check(id: u32, reference: &str) -> Result<ReviewStatus, String> {
    let saved = visible(id, reference)?;
    let boot = reboot::system_boot_id();
    let result = status(&saved, boot.as_deref());
    visible(id, reference)?;
    if boot != reboot::system_boot_id() {
        return Err(STALE.into());
    }
    Ok(result)
}

pub(crate) struct Target {
    id: u32,
    reference: String,
    boot: String,
}

impl Target {
    pub(crate) fn new(id: u32, reference: String) -> Result<Self, String> {
        let boot = reboot::system_boot_id()
            .filter(|value| valid_boot(value))
            .ok_or(STALE)?;
        Ok(Self {
            id,
            reference,
            boot,
        })
    }

    pub(crate) fn verify(&self) -> Result<InstalledApp, String> {
        let row = visible(self.id, &self.reference)?;
        if row.install_location.trim().is_empty()
            || status(&row, Some(&self.boot)) != ReviewStatus::Removed
            || reboot::system_boot_id().as_ref() != Some(&self.boot)
            || reboot::gate_status() != GateStatus::Clear
        {
            return Err(STALE.into());
        }
        visible(self.id, &self.reference)?;
        Ok(row.scanned().app)
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    // Production has one active profile. Independent fixture files must not
    // replace another test's process-wide reminder projection.
    static PROFILE: Mutex<()> = Mutex::new(());

    #[test]
    fn quarantine_preserves_invalid_bytes_and_the_next_reminder_can_be_saved() {
        let _profile = PROFILE.lock().unwrap_or_else(|e| e.into_inner());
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
    fn old_registration_variable_cannot_prove_a_replacement_after_restart() {
        let _lock = crate::test_support::EnvLock::new();
        let dir = crate::test_support::TempDir::new("old-review-root");
        let old_root = dir.subdir("Old");
        let new_root = dir.subdir("Current");
        let _before = crate::test_support::EnvVar::set("REMOVA_REVIEW_ROOT", old_root.as_os_str());
        let saved = Reminder {
            id: 1, boot: Some("before".into()), name: "Historical sample".into(),
            version: "1".into(), publisher: "Fixture".into(), source:"HKCU".into(),
            registry_key: r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\RemovaReviewFixtureNeverInstalled".into(),
            install_location: r"%REMOVA_REVIEW_ROOT%\App".into(), aliases:vec![],
        }.scanned();
        let _after = crate::test_support::EnvVar::set("REMOVA_REVIEW_ROOT", new_root.as_os_str());
        let mut other = saved.app.clone();
        other.registry_key.push_str("-other");
        other.name = "Other".into();
        for location in [new_root.join("App"), old_root.join("App")] {
            other.install_location = location.display().to_string();
            let live = other.clone();
            let _source = crate::apps::inventory_test_support::use_source(move || {
                (
                    vec![live.clone()],
                    crate::scan_contract::ScanCompleteness::complete(),
                )
            });
            let status = inspect(Some("old"), Some("new"), GateStatus::Clear, || {
                review_registration(&saved)
            });
            assert_eq!(status, ReviewStatus::Unverified);
        }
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
    fn inconsistent_reminder_sequence_never_overwrites_the_recoverable_file() {
        let _profile = PROFILE.lock().unwrap_or_else(|e| e.into_inner());
        let root = crate::test_support::TempDir::new("reminder-sequence");
        let file = root.join("reminders.json");
        let mut app = Reminder {
            id: 0,
            boot: None,
            name: "First".into(),
            version: "1".into(),
            publisher: "Example".into(),
            source: "HKCU".into(),
            registry_key: r"HKCU\First".into(),
            install_location: String::new(),
            aliases: vec![],
        }
        .scanned();
        save(&file, &app, None).unwrap();
        let mut state = load(&file).unwrap();
        app.app.name = "Next".to_string();
        for (sequence, id) in [(0, 1), (1, 0), (3, 4)] {
            state.sequence = sequence;
            state.rows[0].id = id;
            let damaged = serde_json::to_vec(&state).unwrap();
            std::fs::write(&file, &damaged).unwrap();
            assert_eq!(save(&file, &app, None).unwrap_err(), CORRUPT);
            assert_eq!(std::fs::read(&file).unwrap(), damaged);
            assert!(quarantine_corrupt(&file).unwrap());
            assert!(std::fs::read_dir(root.path())
                .unwrap()
                .any(|entry| std::fs::read(entry.unwrap().path()).unwrap() == damaged));
        }
        save(&file, &app, None).unwrap();
        state.sequence = 8;
        state.rows[0].id = 3;
        std::fs::write(&file, serde_json::to_vec(&state).unwrap()).unwrap();
        save(&file, &app, None).unwrap();
        let mut state = load(&file).unwrap();
        assert_eq!(state.rows.iter().map(|r| r.id).collect::<Vec<_>>(), [9, 3]);
        let intact = std::fs::read(&file).unwrap();
        assert_eq!(
            transact(&file, |s| {
                s.rows[0].id = s.rows[1].id;
                Ok(())
            })
            .unwrap_err(),
            CORRUPT
        );
        assert_eq!(std::fs::read(&file).unwrap(), intact);
        state.sequence = u32::MAX;
        let full = serde_json::to_vec(&state).unwrap();
        std::fs::write(&file, &full).unwrap();
        assert_eq!(save(&file, &app, None).unwrap_err(), UNAVAILABLE);
        assert_eq!(std::fs::read(&file).unwrap(), full);
    }

    #[test]
    fn local_reminder_survives_reads_without_carrying_uninstall_commands() {
        let _profile = PROFILE.lock().unwrap_or_else(|e| e.into_inner());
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
        let original = std::fs::read(&path).unwrap();
        crate::ignore::with_test_ignore_path(lab.join("rules.json"), || {
            let first = list_at(&path).unwrap().remove(0);
            assert!(first.has_location && !first.review_ref.is_empty());
            assert_eq!(first.review_ref, list_at(&path).unwrap()[0].review_ref);
            assert!(dismiss_at(&path, first.id, "wrong").is_err());
            assert_eq!(std::fs::read(&path).unwrap(), original);
            fsutil::write_bytes_atomic(&path, &original).unwrap();
            let next = list_at(&path).unwrap().remove(0);
            assert_ne!(first.review_ref, next.review_ref);
            assert!(dismiss_at(&path, first.id, &first.review_ref).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), original);
            dismiss_at(&path, next.id, &next.review_ref).unwrap();
            assert!(list_at(&path).unwrap().is_empty());
            assert!(dismiss_at(&path, next.id, &next.review_ref).is_err());
            fsutil::write_bytes_atomic(&path, &original).unwrap();
        });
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
            assert!(masked.name.is_empty() && masked.version.is_empty() && !masked.has_location);
            assert_eq!(rows.iter().any(|row| row.version == "9"), index != 0);
        }
        assert!(public_rows(load(&path).unwrap(), &Default::default())
            .iter()
            .any(|r| r.name == "Demo" && r.version == "2"));
    }

    #[test]
    fn restarted_reminder_locates_without_inventory_and_does_not_dismiss() {
        check_review_location(false);
    }

    #[test]
    fn quoted_registration_in_reminder_preserves_location_checks() {
        check_review_location(true);
    }

    fn check_review_location(quoted: bool) {
        let _profile = PROFILE.lock().unwrap_or_else(|e| e.into_inner());
        use crate::inventory::{locator, Association};
        let _lock = crate::scan_allow::test_lock();
        let dir = crate::test_support::TempDir::new("review-location");
        let root = dir.subdir("Program Files");
        let _roots = crate::orphans::use_test_roots(vec![root]);
        let folder = dir.subdir("Program Files/ReviewTarget");
        let sentinel = folder.join("program.exe");
        std::fs::write(&sentinel, b"retain").unwrap();
        let file = dir.join("private/reviews.json");
        TEST_PROFILE.with(|f| f.replace(Some(file.clone())));
        let _source = crate::apps::inventory_test_support::use_source(|| {
            (
                vec![],
                crate::scan_contract::ScanCompleteness {
                    roots_scanned: 4,
                    ..Default::default()
                },
            )
        });
        crate::ignore::with_test_ignore_path(dir.join("rules.json"), || {
            let app=Reminder{id:0,boot:None,name:"ReviewTarget".into(),version:"1".into(),publisher:"Example".into(),
                source:"HKCU".into(), registry_key:r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\RemovaReviewFixtureNeverInstalled".into(),
                install_location:if quoted {format!(r#""{}""#, folder.display())} else {folder.display().to_string()},aliases:vec![]}.scanned();
            let current = reboot::system_boot_id().unwrap();
            for (boot, status) in [
                (current, ReviewStatus::AwaitingRestart),
                ("bad".into(), ReviewStatus::Unverified),
            ] {
                save(&file, &app, Some(boot)).unwrap();
                let row = list().unwrap().remove(0);
                assert_eq!(check(row.id, &row.review_ref).unwrap(), status);
                assert!(locator::pending(row.id, row.review_ref).is_err());
            }
            save(&file, &app, Some("1234567890abcdef1234567890abcdef".into())).unwrap();
            let row = list().unwrap().remove(0);
            assert_eq!(
                check(row.id, &row.review_ref).unwrap(),
                ReviewStatus::Removed
            );
            use crate::scan_task;
            let prepare = || match locator::run(scan_task::begin().unwrap(), || {
                locator::pending(row.id, row.review_ref.clone())
            })
            .unwrap()
            {
                Association::Match { candidate_id } => candidate_id,
                _ => panic!("no match"),
            };
            let hint = prepare();
            let scan = scan_task::run_scoped(scan_task::begin().unwrap(), "orphan", || {
                locator::scan(Some(&hint), false)
            })
            .unwrap();
            assert_eq!(
                scan.location,
                Some(locator::Location::Located { item_index: 0 })
            );
            assert_eq!(list().unwrap().len(), 1);
            let late = prepare();
            dismiss(row.id, &row.review_ref).unwrap();
            assert_eq!(
                locator::scan(Some(&late), false).location,
                Some(locator::Location::Stale)
            );
            assert_eq!(std::fs::read(&sentinel).unwrap(), b"retain");
        });
        TEST_PROFILE.with(|f| f.take());
    }
}
