//! Reboot-pending gate for MSI 1641.
//!
//! A 1641 exit means the uninstaller already initiated a restart. Deleting
//! residuals (or any other cleanup) while the shutdown is pending can leave a
//! half-completed state. The gate must survive separate IPC calls and also an
//! app relaunch/elevation, so the pending set is persisted under
//! `%LOCALAPPDATA%\Remova\reboot-pending.json` together with a boot identity.
//!
//! The identity is the kernel's boot GUID (`NtQuerySystemInformation` class
//! `SystemBootEnvironmentInformation`), which changes on every real restart and
//! is unaffected by wall-clock corrections. The previous
//! `wall_clock - uptime` heuristic both missed short restarts and let a clock
//! adjustment clear a live gate; it is gone. When the boot GUID cannot be read
//! the gate fails closed (keeps blocking) rather than guessing.
//!
//! In unit tests the gate is thread-local and never touches disk; the
//! persistence helpers take an explicit path and boot identity so the real
//! implementation is what the tests exercise.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;
#[cfg(not(test))]
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

pub(crate) const INITIATED_MESSAGE: &str =
    "official uninstaller initiated reboot; residual cleanup skipped";
pub(crate) const PENDING_MESSAGE: &str = "system reboot pending; residual cleanup postponed";
/// Global gate hit before this app's uninstaller was launched. This app was
/// not uninstalled, so reports must not claim `uninstall_ok`.
pub(crate) const BLOCKED_MESSAGE: &str = "system reboot pending; uninstall skipped";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
struct PendingState {
    /// Kernel boot GUID as lowercase hex. Empty on records written before the
    /// identity switch, which fall back to the uptime check.
    #[serde(default)]
    boot_id: String,
    /// Uptime at write time. Only a secondary signal: a smaller current uptime
    /// proves a restart happened even when no GUID was recorded.
    #[serde(default)]
    uptime_ms: u64,
    #[serde(default)]
    app_keys: Vec<String>,
}

/// Uptime slack for the fallback path. A clock change cannot affect this, and
/// the comparison is one-directional (current below stored), so no tolerance
/// can ever clear the gate without an actual restart.
const UPTIME_SLACK_MS: u64 = 120_000;

#[cfg(test)]
thread_local! {
    static TEST_PENDING: std::cell::RefCell<HashSet<String>> =
        std::cell::RefCell::new(HashSet::new());
}

#[cfg(not(test))]
fn memory() -> &'static Mutex<HashSet<String>> {
    static PENDING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    PENDING.get_or_init(|| Mutex::new(HashSet::new()))
}

#[cfg(not(test))]
fn state_path() -> Option<PathBuf> {
    #[cfg(windows)]
    if let Some(local) =
        crate::sysops::known_folder(&windows::Win32::UI::Shell::FOLDERID_LocalAppData)
    {
        return Some(local.join("Remova").join("reboot-pending.json"));
    }
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(
        PathBuf::from(local)
            .join("Remova")
            .join("reboot-pending.json"),
    )
}

#[cfg(not(test))]
fn uptime_ms() -> u64 {
    #[cfg(windows)]
    {
        unsafe { windows::Win32::System::SystemInformation::GetTickCount64() }
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// The kernel boot GUID for this session, as lowercase hex.
///
/// `SystemBootEnvironmentInformation` is a stable, documented structure; the
/// information class constant is not surfaced by the `windows` crate, so the
/// entry point is resolved dynamically and the whole call is isolated here. A
/// 64-byte buffer is used so only the leading 16-byte GUID is interpreted,
/// independent of the tail layout, and any failure returns `None` (the gate
/// then fails closed instead of guessing).
#[cfg(windows)]
pub(crate) fn system_boot_id() -> Option<String> {
    use windows::core::PCSTR;
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

    const SYSTEM_BOOT_ENVIRONMENT_INFORMATION: u32 = 90;
    type NtQuerySystemInformationFn =
        unsafe extern "system" fn(u32, *mut core::ffi::c_void, u32, *mut u32) -> i32;

    unsafe {
        let module = GetModuleHandleW(windows::core::w!("ntdll.dll")).ok()?;
        let proc = GetProcAddress(
            module,
            PCSTR(c"NtQuerySystemInformation".as_ptr().cast::<u8>()),
        )?;
        let query: NtQuerySystemInformationFn = std::mem::transmute(proc);
        let mut buffer = [0u8; 64];
        let mut returned = 0u32;
        let status = query(
            SYSTEM_BOOT_ENVIRONMENT_INFORMATION,
            buffer.as_mut_ptr().cast(),
            buffer.len() as u32,
            &mut returned,
        );
        // NTSTATUS >= 0 is success; the GUID is the first 16 bytes.
        if status < 0 || returned < 16 {
            return None;
        }
        let mut hex = String::with_capacity(32);
        for byte in &buffer[..16] {
            hex.push_str(&format!("{byte:02x}"));
        }
        Some(hex)
    }
}

#[cfg(not(windows))]
pub(crate) fn system_boot_id() -> Option<String> {
    None
}

#[derive(Debug, PartialEq, Eq)]
enum StateLoad {
    Missing,
    /// The file exists but cannot be read or parsed. A pending gate must not
    /// disappear because its record was truncated or damaged.
    Corrupt,
    Loaded(PendingState),
}

const STATE_LIMIT: usize = 1024 * 1024;

fn load_state_from(path: &Path) -> StateLoad {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return StateLoad::Missing,
        Err(_) => return StateLoad::Corrupt,
    };
    match crate::fsutil::read_record(file, STATE_LIMIT) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(state) => StateLoad::Loaded(state),
            Err(_) => StateLoad::Corrupt,
        },
        Err(_) => StateLoad::Corrupt,
    }
}

fn save_state_to(path: &Path, state: &PendingState) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(state).map_err(std::io::Error::other)?;
    crate::fsutil::check_record_size(bytes.len(), STATE_LIMIT)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    crate::fsutil::write_bytes_atomic(path, &bytes)
}

#[derive(Debug, PartialEq, Eq)]
enum StateDisposition {
    /// A reboot has happened since the record was written.
    Stale,
    /// Still in the same boot; the gate stays closed.
    Pending,
    /// A record exists but carries no app keys, which the writer never
    /// produces. Treat it as damaged rather than as an explicit clear.
    Corrupt,
}

fn state_disposition(
    stored: &PendingState,
    current_boot_id: Option<&str>,
    current_uptime_ms: Option<u64>,
) -> StateDisposition {
    if stored.app_keys.is_empty()
        || stored.app_keys.iter().any(|key| key.trim().is_empty())
        || (!stored.boot_id.is_empty() && !valid_boot_id(&stored.boot_id))
    {
        StateDisposition::Corrupt
    } else if state_is_stale_with(stored, current_boot_id, current_uptime_ms) {
        StateDisposition::Stale
    } else {
        StateDisposition::Pending
    }
}

fn valid_boot_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// True when `stored` was written during an earlier boot.
///
/// The boot GUID is authoritative whenever both sides have one. Otherwise the
/// uptime comparison can only prove a restart (it never clears the gate on its
/// own when the numbers are consistent with the same session).
fn state_is_stale_with(
    stored: &PendingState,
    current_boot_id: Option<&str>,
    current_uptime_ms: Option<u64>,
) -> bool {
    if !stored.boot_id.is_empty() {
        if let Some(current) = current_boot_id {
            return valid_boot_id(&stored.boot_id)
                && valid_boot_id(current)
                && !stored.boot_id.eq_ignore_ascii_case(current);
        }
        // The stored record carries an identity we cannot re-read: keep the
        // gate closed rather than guessing.
        return false;
    }
    match current_uptime_ms {
        Some(now) => now.saturating_add(UPTIME_SLACK_MS) < stored.uptime_ms,
        None => false,
    }
}

/// What a loaded state record means for the process-wide gate.
#[derive(Debug, PartialEq, Eq)]
enum HydrateAction {
    /// No record: no gate.
    NoGate,
    /// The record is unreadable/damaged: keep the gate closed.
    BlockGate,
    /// A reboot happened since the record was written: clear and unblock.
    ClearAndUnblock,
    /// Same boot and keys are present: keep the gate closed with these keys.
    Pending(Vec<String>),
}

/// Pure decision shared by the production hydrate path and its tests.
fn hydrate_action(
    load: StateLoad,
    current_boot_id: Option<&str>,
    current_uptime_ms: Option<u64>,
) -> HydrateAction {
    match load {
        StateLoad::Missing => HydrateAction::NoGate,
        StateLoad::Corrupt => HydrateAction::BlockGate,
        StateLoad::Loaded(state) => {
            match state_disposition(&state, current_boot_id, current_uptime_ms) {
                StateDisposition::Stale => HydrateAction::ClearAndUnblock,
                StateDisposition::Corrupt => HydrateAction::BlockGate,
                StateDisposition::Pending => HydrateAction::Pending(state.app_keys),
            }
        }
    }
}

#[cfg(not(test))]
fn corrupt_gate() -> &'static std::sync::atomic::AtomicBool {
    static CORRUPT: OnceLock<std::sync::atomic::AtomicBool> = OnceLock::new();
    CORRUPT.get_or_init(|| std::sync::atomic::AtomicBool::new(false))
}

#[cfg(not(test))]
fn hydrate_from_disk() -> bool {
    use std::sync::atomic::Ordering;
    let Some(path) = state_path() else {
        return false;
    };
    let action = hydrate_action(
        load_state_from(&path),
        system_boot_id().as_deref(),
        Some(uptime_ms()),
    );
    match action {
        HydrateAction::NoGate => false,
        HydrateAction::BlockGate => {
            // The file exists but its contents cannot be trusted. Keep the
            // gate closed and leave the file in place for diagnosis.
            corrupt_gate().store(true, Ordering::SeqCst);
            eprintln!("reboot-pending state is unreadable; keeping cleanup blocked");
            true
        }
        HydrateAction::ClearAndUnblock => {
            let _ = std::fs::remove_file(&path);
            false
        }
        HydrateAction::Pending(keys) => {
            let mut set = memory().lock().unwrap_or_else(|e| e.into_inner());
            set.extend(keys);
            true
        }
    }
}

/// Persist the in-memory gate. Returns false when the record could not be
/// written, so the caller can surface that the gate will not survive a
/// restart (the in-process gate remains active).
#[cfg(not(test))]
fn persist() -> bool {
    let Some(path) = state_path() else {
        eprintln!("could not persist reboot-pending state: no LOCALAPPDATA");
        return false;
    };
    let set = memory().lock().unwrap_or_else(|e| e.into_inner());
    let mut keys: Vec<String> = set.iter().cloned().collect();
    keys.sort();
    let state = PendingState {
        boot_id: system_boot_id().unwrap_or_default(),
        uptime_ms: uptime_ms(),
        app_keys: keys,
    };
    match save_state_to(&path, &state) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("could not persist reboot-pending state: {e}");
            false
        }
    }
}

pub(crate) fn mark_pending(app_key: &str) -> bool {
    if app_key.is_empty() {
        return true;
    }
    #[cfg(test)]
    {
        // Thread-local gate: test processes must not see each other's 1641s.
        TEST_PENDING.with(|pending| {
            pending.borrow_mut().insert(app_key.to_string());
        });
        true
    }
    #[cfg(not(test))]
    {
        memory()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(app_key.to_string());
        persist()
    }
}

/// Any 1641 in this session blocks every cleanup until a reboot, not just the
/// app that reported it: a pending shutdown makes any deletion unsafe.
pub(crate) fn any_pending() -> bool {
    #[cfg(test)]
    {
        TEST_PENDING.with(|pending| !pending.borrow().is_empty())
    }
    #[cfg(not(test))]
    {
        use std::sync::atomic::Ordering;
        if corrupt_gate().load(Ordering::SeqCst) {
            return true;
        }
        if memory()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .next()
            .is_some()
        {
            return true;
        }
        hydrate_from_disk()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // `Corrupt` is only reachable in the production cfg path.
pub(crate) enum GateStatus {
    Clear,
    Pending,
    Corrupt,
}

impl GateStatus {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            GateStatus::Clear => "clear",
            GateStatus::Pending => "pending",
            GateStatus::Corrupt => "corrupt",
        }
    }
}

fn gate_status_from(pending: bool, corrupt: bool) -> GateStatus {
    if corrupt {
        GateStatus::Corrupt
    } else if pending {
        GateStatus::Pending
    } else {
        GateStatus::Clear
    }
}

/// Report the gate state so the UI can offer a recovery path when the state
/// file is unreadable (the normal pending gate must stay non-resettable).
pub(crate) fn gate_status() -> GateStatus {
    #[cfg(test)]
    {
        gate_status_from(
            !TEST_PENDING.with(|pending| pending.borrow().is_empty()),
            false,
        )
    }
    #[cfg(not(test))]
    {
        use std::sync::atomic::Ordering;
        // Hydrate first: the corrupt flag is set by `any_pending`, so checking
        // it before hydration reported a corrupt record as "pending" and hid
        // the recovery card on the first More-page visit.
        let pending = any_pending();
        gate_status_from(pending, corrupt_gate().load(Ordering::SeqCst))
    }
}

fn clear_corrupt_allowed(corrupt: bool, has_pending_keys: bool) -> bool {
    corrupt && !has_pending_keys
}

// Re-read through the same non-replaceable handle that would be renamed.
// An earlier sharing violation says nothing about the file's current contents.
#[derive(Debug, PartialEq, Eq)]
enum Recovery {
    Archived,
    Unchanged(HydrateAction),
}

fn recover_record(path: &Path, boot: Option<&str>, uptime: u64) -> std::io::Result<Recovery> {
    use std::io::Error;
    if !path.try_exists()? {
        return Ok(Recovery::Unchanged(HydrateAction::NoGate));
    }
    let parent = path
        .parent()
        .ok_or_else(|| Error::other("missing state parent"))?;
    let pins = crate::fsutil::pin_local_scan_path(parent)?;
    let file = crate::fsutil::pin_file_for_rename(
        pins.last()
            .ok_or_else(|| Error::other("missing state directory"))?,
        path.file_name()
            .and_then(|v| v.to_str())
            .ok_or_else(|| Error::other("invalid state name"))?,
    )?;
    let bytes = crate::fsutil::read_record(
        crate::fsutil::clone_pinned_regular_file(&file)?,
        STATE_LIMIT,
    )?;
    if let Ok(state) = serde_json::from_slice(&bytes) {
        let action = hydrate_action(StateLoad::Loaded(state), boot, Some(uptime));
        if !matches!(action, HydrateAction::BlockGate) {
            return Ok(Recovery::Unchanged(action));
        }
    }
    let mut index = 0usize;
    loop {
        let dest = if index == 0 {
            path.with_extension("json.corrupt")
        } else {
            path.with_extension(format!("json.corrupt.{index}"))
        };
        match crate::migrate::finishing::rename_to_sibling(&file, path, &dest) {
            Ok(()) => return Ok(Recovery::Archived),
            Err(_) if std::fs::symlink_metadata(&dest).is_ok_and(|m| m.is_file()) => {
                index += 1;
            }
            Err(e) => return Err(e),
        }
    }
}

/// Outcome of clearing a damaged gate. "Nothing to clear" and "the damaged file
/// could not be renamed" need different user-facing messages: the first means
/// the user is looking at stale state, the second means permissions blocked the
/// repair and retrying the same button is pointless until that is fixed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClearCorruptGate {
    Cleared,
    Archived,
    NotCorrupt,
    TooLarge,
    RenameFailed,
}

fn recovery_failure(error: &std::io::Error) -> ClearCorruptGate {
    if error.kind() == std::io::ErrorKind::FileTooLarge {
        ClearCorruptGate::TooLarge
    } else {
        ClearCorruptGate::RenameFailed
    }
}

/// Recover from an unreadable state file only. A real pending gate (in-memory
/// keys or a valid record) is never cleared here. The damaged file is renamed,
/// not deleted, so it can still be inspected.
pub(crate) fn clear_corrupt_gate() -> ClearCorruptGate {
    #[cfg(not(test))]
    {
        use std::sync::atomic::Ordering;
        let mut pending = memory().lock().unwrap_or_else(|e| e.into_inner());
        if !clear_corrupt_allowed(corrupt_gate().load(Ordering::SeqCst), !pending.is_empty()) {
            return ClearCorruptGate::NotCorrupt;
        }
        let Some(path) = state_path() else {
            return ClearCorruptGate::RenameFailed;
        };
        let result = match recover_record(&path, system_boot_id().as_deref(), uptime_ms()) {
            Ok(Recovery::Unchanged(HydrateAction::Pending(keys))) => {
                pending.extend(keys);
                corrupt_gate().store(false, Ordering::SeqCst);
                return ClearCorruptGate::NotCorrupt;
            }
            Ok(Recovery::Archived) => ClearCorruptGate::Archived,
            Ok(Recovery::Unchanged(HydrateAction::NoGate | HydrateAction::ClearAndUnblock)) => {
                ClearCorruptGate::Cleared
            }
            Err(error) => return recovery_failure(&error),
            Ok(Recovery::Unchanged(HydrateAction::BlockGate)) => {
                return ClearCorruptGate::RenameFailed
            }
        };
        corrupt_gate().store(false, Ordering::SeqCst);
        result
    }
    #[cfg(test)]
    {
        ClearCorruptGate::NotCorrupt
    }
}

#[cfg(test)]
pub(crate) fn is_pending(app_key: &str) -> bool {
    TEST_PENDING.with(|pending| pending.borrow().contains(app_key))
}

#[cfg(test)]
pub(crate) fn reset_for_test() {
    TEST_PENDING.with(|pending| pending.borrow_mut().clear());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guard() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    #[test]
    fn reboot_record_budget_keeps_unreadable_gates_closed_and_original_bytes_intact() {
        let root = crate::test_support::TempDir::new("bounded-restart");
        let path = root.join("reboot-pending.json");
        assert_eq!(load_state_from(&path), StateLoad::Missing);
        let state = PendingState {
            app_keys: vec!["one".into()],
            ..Default::default()
        };
        let mut raw = serde_json::to_vec(&state).unwrap();
        let limit = 1024 * 1024;
        raw.resize(limit, b' ');
        std::fs::write(&path, &raw).unwrap();
        assert_eq!(load_state_from(&path), StateLoad::Loaded(state));
        assert!(save_state_to(
            &path,
            &PendingState {
                app_keys: vec!["x".repeat(limit)],
                ..Default::default()
            }
        )
        .is_err());
        assert_eq!(std::fs::read(&path).unwrap(), raw);
        raw.push(b' ');
        std::fs::write(&path, &raw).unwrap();
        assert_eq!(load_state_from(&path), StateLoad::Corrupt);
        let error = recover_record(&path, None, 0).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::FileTooLarge);
        assert_eq!(recovery_failure(&error), ClearCorruptGate::TooLarge);
        assert_eq!(
            recovery_failure(&std::io::ErrorKind::PermissionDenied.into()),
            ClearCorruptGate::RenameFailed
        );
        assert_eq!(std::fs::read(&path).unwrap(), raw);
        assert!(!path.with_extension("json.corrupt").exists());
    }

    #[test]
    fn clear_corrupt_gate_outcomes_stay_distinct() {
        assert_ne!(ClearCorruptGate::Cleared, ClearCorruptGate::Archived);
        assert_ne!(ClearCorruptGate::Cleared, ClearCorruptGate::NotCorrupt);
        assert_ne!(ClearCorruptGate::NotCorrupt, ClearCorruptGate::RenameFailed);
        assert_ne!(ClearCorruptGate::Cleared, ClearCorruptGate::RenameFailed);
    }

    #[test]
    fn pending_gate_blocks_every_cleanup_not_only_the_marked_app() {
        let _g = guard();
        reset_for_test();
        mark_pending("source\u{0}key\u{0}AppA");
        assert!(any_pending(), "a 1641 must be global, not app-key scoped");
        assert!(is_pending("source\u{0}key\u{0}AppA"));
        assert!(!is_pending("source\u{0}key\u{0}AppB"));
        reset_for_test();
        assert!(!any_pending());
    }

    #[test]
    fn boot_identity_change_discards_the_pending_record() {
        let stored = PendingState {
            boot_id: "aabbaabbaabbaabbaabbaabbaabbaabb".into(),
            uptime_ms: 500_000,
            app_keys: vec!["app".into()],
        };
        // Same boot: keep blocking, regardless of wall-clock time.
        assert!(!state_is_stale_with(
            &stored,
            Some("AABBAABBAABBAABBAABBAABBAABBAABB"),
            Some(500_000)
        ));
        // A real restart changes the GUID even when the new uptime is large.
        assert!(state_is_stale_with(
            &stored,
            Some("ccddccddccddccddccddccddccddccdd"),
            Some(500_100)
        ));
        // Short restart: uptime is back near zero and the GUID differs.
        assert!(state_is_stale_with(
            &stored,
            Some("ccddccddccddccddccddccddccddccdd"),
            Some(30_000)
        ));
        // The GUID cannot be re-read: keep the gate closed rather than guess.
        assert!(!state_is_stale_with(&stored, None, Some(10_000)));
    }

    #[test]
    fn legacy_uptime_only_records_still_clear_after_a_restart() {
        let legacy = PendingState {
            boot_id: String::new(),
            uptime_ms: 500_000,
            app_keys: vec!["app".into()],
        };
        // Uptime went backwards => a restart happened.
        assert!(state_is_stale_with(
            &legacy,
            Some("ccddccddccddccddccddccddccddccdd"),
            Some(10_000)
        ));
        // Same session (uptime only grew) must not clear on a clock jump.
        assert!(!state_is_stale_with(
            &legacy,
            Some("aabbaabbaabbaabbaabbaabbaabbaabb"),
            Some(700_000)
        ));
    }

    #[test]
    fn pending_state_round_trips_through_the_state_file() {
        let tmp = crate::test_support::TempDir::new("reboot-state");
        let path = tmp.path().join("reboot-pending.json");
        let state = PendingState {
            boot_id: "00112233445566778899aabbccddeeff".into(),
            uptime_ms: 900_000,
            app_keys: vec!["a".into(), "b".into()],
        };
        save_state_to(&path, &state).unwrap();
        assert_eq!(load_state_from(&path), StateLoad::Loaded(state));
    }

    #[test]
    fn a_corrupt_state_file_is_not_treated_as_a_cleared_gate() {
        let tmp = crate::test_support::TempDir::new("reboot-corrupt");
        let path = tmp.path().join("reboot-pending.json");
        std::fs::write(&path, b"{not json").unwrap();
        // Parsing fails: the caller must keep the gate closed rather than
        // infer "no pending" from an unreadable file.
        assert_eq!(load_state_from(&path), StateLoad::Corrupt);
        let empty_keys = PendingState {
            boot_id: "aabbaabbaabbaabbaabbaabbaabbaabb".into(),
            uptime_ms: 100,
            app_keys: vec![],
        };
        assert_eq!(
            state_disposition(
                &empty_keys,
                Some("aabbaabbaabbaabbaabbaabbaabbaabb"),
                Some(100)
            ),
            StateDisposition::Corrupt,
            "a writer-produced record always has at least one app key"
        );
    }

    #[test]
    fn corrupt_gate_recovery_is_narrow_and_rename_is_checked() {
        assert!(clear_corrupt_allowed(true, false));
        assert!(!clear_corrupt_allowed(false, false));
        assert!(!clear_corrupt_allowed(true, true));
        let tmp = crate::test_support::TempDir::new("reboot-clear-corrupt");
        let path = tmp.path().join("reboot-pending.json");
        std::fs::write(&path, b"{not json").unwrap();
        assert!(matches!(
            recover_record(&path, None, 0),
            Ok(Recovery::Archived)
        ));
        std::fs::write(&path, b"second invalid record").unwrap();
        assert!(matches!(
            recover_record(&path, None, 0),
            Ok(Recovery::Archived)
        ));
        assert_eq!(
            std::fs::read(path.with_extension("json.corrupt")).unwrap(),
            b"{not json"
        );
        assert_eq!(
            std::fs::read(path.with_extension("json.corrupt.1")).unwrap(),
            b"second invalid record"
        );
        assert!(path.with_extension("json.corrupt").exists());
        assert!(!path.exists());
        assert_eq!(
            recover_record(&path, None, 0).unwrap(),
            Recovery::Unchanged(HydrateAction::NoGate)
        );
        // If the backup path is blocked (here: a directory), the rename must
        // fail and the caller must not report a successful repair.
        let backup = path.with_extension("json.corrupt");
        std::fs::remove_file(&backup).unwrap();
        std::fs::create_dir(&backup).unwrap();
        std::fs::write(&path, b"{not json again").unwrap();
        assert!(recover_record(&path, None, 0).is_err());
        assert!(path.exists());
    }

    #[test]
    fn retry_after_a_sharing_violation_keeps_the_current_reboot_record() {
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = crate::test_support::TempDir::new("reboot-retry");
        let path = tmp.path().join("reboot-pending.json");
        let state = PendingState {
            app_keys: vec!["sample".into()],
            boot_id: "fa12fa12fa12fa12fa12fa12fa12fa12".into(),
            ..Default::default()
        };
        save_state_to(&path, &state).unwrap();
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert_eq!(load_state_from(&path), StateLoad::Corrupt);
        assert!(recover_record(&path, Some("fa12fa12fa12fa12fa12fa12fa12fa12"), 10).is_err());
        drop(lock);
        assert_eq!(
            recover_record(&path, Some("fa12fa12fa12fa12fa12fa12fa12fa12"), 10).unwrap(),
            Recovery::Unchanged(HydrateAction::Pending(state.app_keys.clone()))
        );
        assert_eq!(
            recover_record(&path, Some("00000000000000000000000000000001"), 10).unwrap(),
            Recovery::Unchanged(HydrateAction::ClearAndUnblock)
        );
        assert_eq!(load_state_from(&path), StateLoad::Loaded(state));
        assert!(!path.with_extension("json.corrupt").exists());
    }

    #[test]
    fn gate_status_reports_pending_and_clear() {
        reset_for_test();
        assert_eq!(gate_status(), GateStatus::Clear);
        mark_pending("source\u{0}key\u{0}App");
        assert_eq!(gate_status(), GateStatus::Pending);
        reset_for_test();
        assert_eq!(gate_status(), GateStatus::Clear);
        assert_eq!(gate_status_from(true, true), GateStatus::Corrupt);
        assert_eq!(gate_status_from(true, false), GateStatus::Pending);
        assert_eq!(gate_status_from(false, false), GateStatus::Clear);
    }

    #[test]
    fn hydrate_actions_keep_corrupt_records_blocked_and_release_stale_ones() {
        assert_eq!(
            hydrate_action(StateLoad::Missing, None, None),
            HydrateAction::NoGate
        );
        assert_eq!(
            hydrate_action(StateLoad::Corrupt, None, None),
            HydrateAction::BlockGate
        );
        let live = PendingState {
            boot_id: "abcdabcdabcdabcdabcdabcdabcdabcd".into(),
            uptime_ms: 10,
            app_keys: vec!["k".into()],
        };
        assert_eq!(
            hydrate_action(
                StateLoad::Loaded(live.clone()),
                Some("abcdabcdabcdabcdabcdabcdabcdabcd"),
                Some(20)
            ),
            HydrateAction::Pending(vec!["k".into()])
        );
        assert_eq!(
            hydrate_action(
                StateLoad::Loaded(live),
                Some("fe01fe01fe01fe01fe01fe01fe01fe01"),
                Some(20)
            ),
            HydrateAction::ClearAndUnblock
        );
        let empty = PendingState {
            boot_id: "abcdabcdabcdabcdabcdabcdabcdabcd".into(),
            uptime_ms: 10,
            app_keys: vec![],
        };
        assert_eq!(
            hydrate_action(
                StateLoad::Loaded(empty),
                Some("abcdabcdabcdabcdabcdabcdabcdabcd"),
                Some(20)
            ),
            HydrateAction::BlockGate
        );
    }

    #[test]
    fn a_saved_pending_record_still_blocks_a_new_process_in_the_same_boot() {
        let tmp = crate::test_support::TempDir::new("reboot-new-process");
        let path = tmp.path().join("reboot-pending.json");
        let state = PendingState {
            boot_id: "00112233445566778899aabbccddeeff".into(),
            uptime_ms: 900_000,
            app_keys: vec!["source\u{0}key\u{0}App".into()],
        };
        save_state_to(&path, &state).unwrap();
        let StateLoad::Loaded(loaded) = load_state_from(&path) else {
            panic!("saved state must parse");
        };
        assert_eq!(
            state_disposition(&loaded, Some(&state.boot_id), Some(1_000_000)),
            StateDisposition::Pending
        );
        assert_eq!(
            state_disposition(
                &loaded,
                Some("ee10ee10ee10ee10ee10ee10ee10ee10"),
                Some(1_000_000)
            ),
            StateDisposition::Stale,
            "a real restart releases the gate"
        );
        assert_eq!(
            load_state_from(&tmp.path().join("missing.json")),
            StateLoad::Missing
        );
    }

    #[test]
    fn the_real_boot_identity_is_readable_and_stable_within_one_session() {
        // Exercises the production FFI path: a working read must return a
        // 16-byte GUID in hex, and two reads in the same session must match.
        // A `None` here would mean the gate can never be cleared by a restart,
        // so it is reported rather than silently skipped.
        let first = system_boot_id().expect("kernel boot GUID must be readable");
        assert_eq!(first.len(), 32);
        assert!(first.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(system_boot_id().as_deref(), Some(first.as_str()));
    }

    #[test]
    fn an_unwritable_state_path_reports_the_error() {
        let tmp = crate::test_support::TempDir::new("reboot-unwritable");
        // A directory cannot be replaced by the atomic write, so this must
        // surface as an error instead of silently succeeding.
        let path = tmp.path().join("blocked");
        std::fs::create_dir_all(&path).unwrap();
        let state = PendingState::default();
        assert!(save_state_to(&path, &state).is_err());
    }
}

#[test]
fn malformed_boot_identity_never_unlocks_a_record() {
    let good = "00112233445566778899aabbccddeeff";
    for id in [
        "1234",
        " ",
        "abcdabcdabcdabcdabcdabcdabcdabcg",
        "00112233445566778899aabbccddeeff1",
    ] {
        let state = PendingState {
            boot_id: id.into(),
            app_keys: vec!["key".into()],
            uptime_ms: 900000,
        };
        assert_eq!(
            hydrate_action(StateLoad::Loaded(state), Some(good), Some(10)),
            HydrateAction::BlockGate
        );
    }
    let state = PendingState {
        boot_id: good.into(),
        app_keys: vec!["key".into()],
        uptime_ms: 900000,
    };
    assert_eq!(
        state_disposition(&state, Some("bad"), Some(10)),
        StateDisposition::Pending
    );
    assert_eq!(
        state_disposition(&state, Some(&good.to_ascii_uppercase()), Some(10)),
        StateDisposition::Pending
    );
    for keys in [vec![], vec![" ".into()]] {
        let invalid = PendingState {
            app_keys: keys,
            ..state.clone()
        };
        assert_eq!(
            state_disposition(&invalid, Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"), Some(10)),
            StateDisposition::Corrupt
        );
    }
}
