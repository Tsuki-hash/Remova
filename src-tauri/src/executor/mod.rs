//! Uninstall command parsing, dry-run preview and the real cleanup pipeline (Phase 2).
//!
//! Split by lifecycle stage: `uninstall` resolves and launches the vendor uninstaller,
//! `preview` is the no-write dry-run, `pipeline` is backup → uninstall → delete. These stages are
//! re-exported here so callers keep using `crate::executor::*` unchanged.

use serde::{Deserialize, Serialize};

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

pub(crate) static CLEANUP_LOCK: Mutex<()> = Mutex::new(());
enum OperationCancellation {
    Restore(Arc<AtomicBool>),
    Cleanup(Arc<AtomicU8>),
}
thread_local! {
    static OPERATION_CANCELLED: std::cell::RefCell<Option<OperationCancellation>> = const {
        std::cell::RefCell::new(None)
    };
}
#[cfg(test)]
thread_local! {
    /// Direct fixtures can cancel their work without a request ID.
    static TEST_CLEANUP_CANCELLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Reset cancellation for direct fixtures. Native requests carry their own
/// cancellation flag for the lifetime of the blocking operation.
pub fn begin_cleanup_control() {
    #[cfg(test)]
    {
        TEST_CLEANUP_CANCELLED.with(|v| v.set(false));
    }
}

#[cfg(test)]
pub fn cancel_cleanup_operation() {
    TEST_CLEANUP_CANCELLED.with(|v| v.set(true));
}

pub(crate) fn scoped_cleanup_cancelled() -> Option<bool> {
    let stopped = OPERATION_CANCELLED.with(|flag| {
        flag.borrow().as_ref().map(|flag| match flag {
            OperationCancellation::Restore(flag) => flag.load(Ordering::Acquire),
            OperationCancellation::Cleanup(flag) => {
                flag.load(Ordering::Acquire) == cleanup_request::CANCELLED
            }
        })
    });
    stopped.map(observe_stop)
}

thread_local! {
    static CANCEL_OBSERVED: std::cell::Cell<bool> = const {std::cell::Cell::new(false)};
}

/// A late cancel reply is not proof that cancellation caused an I/O failure.
/// Record only a stop actually observed by this synchronous stage.
pub(crate) fn observe_cancellation<T>(work: impl FnOnce() -> T) -> (T, bool) {
    let prior = CANCEL_OBSERVED.replace(false);
    let result = work();
    (result, CANCEL_OBSERVED.replace(prior))
}

pub(crate) fn cleanup_cancelled() -> bool {
    observe_stop(cleanup_stop_requested())
}

pub(crate) fn observe_stop(stopped: bool) -> bool {
    if stopped {
        CANCEL_OBSERVED.set(true);
    }
    stopped
}

fn cleanup_stop_requested() -> bool {
    if let Some(cancelled) = scoped_cleanup_cancelled() {
        return cancelled;
    }
    #[cfg(test)]
    {
        TEST_CLEANUP_CANCELLED.with(|v| v.get())
    }
    #[cfg(not(test))]
    {
        false
    }
}

#[cfg(test)]
thread_local! {
    pub(crate) static FIRST_WAIT: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const {std::cell::RefCell::new(None)};
}

// A panic can leave multiple native operations out of sync. Never treat
// poison as contention, silently resume a write or clear it without recovery.
pub(crate) const INTERRUPTED: &str = "cleanup:interrupted";
type WriteGuard = std::sync::MutexGuard<'static, ()>;

pub(crate) fn cleanup_lock() -> Result<WriteGuard, &'static str> {
    CLEANUP_LOCK.lock().map_err(|_| INTERRUPTED)
}

pub(crate) fn try_cleanup_lock(busy: &'static str) -> Result<WriteGuard, &'static str> {
    try_writer(&CLEANUP_LOCK, busy)
}

pub(crate) fn try_writer<'a, T>(
    lock: &'a std::sync::Mutex<T>,
    busy: &'static str,
) -> Result<std::sync::MutexGuard<'a, T>, &'static str> {
    lock.try_lock().map_err(|error| match error {
        std::sync::TryLockError::WouldBlock => busy,
        std::sync::TryLockError::Poisoned(_) => INTERRUPTED,
    })
}

pub(crate) fn wait_for_cleanup_lock(
    cancelled: impl Fn() -> bool,
) -> Result<Option<WriteGuard>, &'static str> {
    use std::sync::TryLockError;
    while !cancelled() {
        match CLEANUP_LOCK.try_lock() {
            Ok(guard) => return Ok(Some(guard)),
            Err(TryLockError::Poisoned(_)) => return Err(INTERRUPTED),
            Err(TryLockError::WouldBlock) => {
                #[cfg(test)]
                if let Some(action) = FIRST_WAIT.take() {
                    action();
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
        }
    }
    Ok(None)
}

/// Use this request's cancellation while a blocking worker owns the operation.
pub(crate) fn with_operation_cancellation<T>(flag: Arc<AtomicBool>, run: impl FnOnce() -> T) -> T {
    with_cancellation(OperationCancellation::Restore(flag), run)
}

pub(crate) fn with_cleanup_request<T>(state: Arc<AtomicU8>, run: impl FnOnce() -> T) -> T {
    with_cancellation(OperationCancellation::Cleanup(state), run)
}

fn with_cancellation<T>(flag: OperationCancellation, run: impl FnOnce() -> T) -> T {
    struct Reset(Option<OperationCancellation>);
    impl Drop for Reset {
        fn drop(&mut self) {
            OPERATION_CANCELLED.with(|flag| flag.replace(self.0.take()));
        }
    }
    let _reset = Reset(OPERATION_CANCELLED.with(|current| current.replace(Some(flag))));
    run()
}

/// Atomically choose deletion or cancellation after all final preflights.
pub(crate) fn enter_cleanup_deletion() -> bool {
    OPERATION_CANCELLED.with(|flag| {
        let current = flag.borrow();
        current.as_ref().map_or_else(
            || !cleanup_cancelled(),
            |state| match state {
                OperationCancellation::Restore(flag) => !flag.load(Ordering::Acquire),
                OperationCancellation::Cleanup(state) => state
                    .compare_exchange(
                        cleanup_request::PREPARING,
                        cleanup_request::DELETING,
                        Ordering::AcqRel,
                        Ordering::Acquire,
                    )
                    .is_ok(),
            },
        )
    })
}

pub(crate) mod cleanup_request;
pub(crate) mod dispatch;
pub(crate) mod pending_review;
mod pipeline;
mod preview;
pub(crate) mod reboot;
mod uninstall;
pub(crate) mod uninstall_review;

pub use pipeline::*;
pub use preview::*;
pub use uninstall::*;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanupReport {
    pub app_name: String,
    /// Stable scan identity; empty for legacy/synthetic dry runs.
    #[serde(default)]
    pub app_key: String,
    pub dry_run: bool,
    pub uninstall_command: Vec<String>,
    pub uninstall_message: String,
    pub deleted_planned: u32,
    pub skipped: u32,
    pub errors: Vec<String>,
    pub item_details: Vec<ItemDetail>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemDetail {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disposition: Option<Disposition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    pub path: String,
    pub kind: String,
    pub status: String,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Disposition {
    Partial,
    Unverified,
}

/// Lightweight error alias until thiserror is fully adopted.
pub type ExecResult<T> = Result<T, String>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FullCleanupOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor_review: Option<String>,
    /// Opaque reference to the native installation generation from batch preflight.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_stamp: Option<String>,
    pub dry_run: bool,
    pub skip_official_uninstall: bool,
    pub backup_enabled: bool,
    /// Create a Windows restore point (tests set false to avoid real side effects).
    #[serde(default = "default_true")]
    pub restore_point: bool,
    /// uninstall | orphan | monitor | copilot | installer | toolcache — default uninstall.
    #[serde(default)]
    pub cleanup_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uninstall_review: Option<u64>,
}

pub fn cleanup_source_from_opts(opts: &FullCleanupOptions) -> crate::policy::CleanupSource {
    match opts.cleanup_source.as_deref() {
        Some("orphan") => crate::policy::CleanupSource::Orphan,
        Some("monitor") => crate::policy::CleanupSource::Monitor,
        Some("copilot") => crate::policy::CleanupSource::Copilot,
        Some("installer") => crate::policy::CleanupSource::Installer,
        Some("toolcache") => crate::policy::CleanupSource::ToolCache,
        _ => crate::policy::CleanupSource::Uninstall,
    }
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OfficialUninstallResult {
    pub ok: bool,
    pub message: String,
    pub had_command: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uninstall_review: Option<u64>,
    /// The uninstaller reported that it already initiated a reboot (MSI 1641).
    #[serde(default)]
    pub reboot_initiated: bool,
    /// False when the 1641 gate state could not be written to disk. The
    /// in-process gate is still active, but a relaunch would lose it.
    #[serde(default = "default_true")]
    pub reboot_gate_persisted: bool,
    #[serde(default)]
    pub review_record_failed: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum UninstallStatus {
    #[default]
    Unknown,
    NotRun,
    Skipped,
    Observing,
    RebootRequired,
    RebootInitiated,
    Failed,
    Ok,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct IncompleteSizes {
    pub reclaimed: bool,
    pub kept: bool,
    pub delayed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FullCleanupReport {
    #[serde(default)]
    pub(crate) processed: Option<crate::space_meter::Processed>,
    /// Partial totals are lower bounds. Zero with incomplete inputs is unknown.
    #[serde(default)]
    pub size_incomplete: IncompleteSizes,
    #[serde(default)]
    pub uninstall_status: UninstallStatus,
    #[serde(default)]
    pub backup_cancelled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_id: Option<String>,
    pub app_name: String,
    /// Stable scan identity, so same-name apps never cross-pair in the UI.
    #[serde(default)]
    pub app_key: String,
    pub dry_run: bool,
    pub backup_dir: String,
    /// The backup completed and its session was authenticated before cleanup.
    #[serde(default)]
    pub backup_verified: bool,
    pub uninstall_ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uninstall_review: Option<u64>,
    pub uninstall_message: String,
    pub deleted: u32,
    pub failed: u32,
    pub skipped: u32,
    /// Reboot-delayed deletes (not counted in `deleted`).
    #[serde(default)]
    pub delayed: u32,
    /// Sum of `size_kb` for rows this run actually deleted.
    #[serde(default)]
    pub reclaimed_kb: u64,
    /// Sum of `size_kb` for selected rows the gate refused (keep-class).
    #[serde(default)]
    pub kept_kb: u64,
    /// Sum of `size_kb` for deletes scheduled on reboot (not in `deleted`).
    #[serde(default)]
    pub delayed_kb: u64,
    pub aborted: bool,
    /// MSI 1641 / global reboot gate: the uninstall succeeded but deletion was
    /// postponed until the machine restarts.
    #[serde(default)]
    pub reboot_pending: bool,
    /// False when the 1641 gate could not be written to disk, so a relaunch
    /// would lose it. The batch summary must not hide this warning.
    #[serde(default = "default_true")]
    pub reboot_gate_persisted: bool,
    #[serde(default)]
    pub review_record_failed: bool,
    pub restore_point_ok: bool,
    pub restore_point_msg: String,
    #[serde(default)]
    pub history_save_failed: bool,
    pub errors: Vec<String>,
    pub item_details: Vec<ItemDetail>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The UI reads these over IPC, so the *serialized* shape is the contract.
    /// A field-level assertion on the Rust source cannot catch
    /// `#[serde(skip_serializing)]`, a rename, or a value that never leaves
    /// `false`; this serializes the real structs instead.
    #[test]
    fn report_and_uninstall_results_serialize_the_fields_the_ui_reads() {
        let report = FullCleanupReport {
            uninstall_status: UninstallStatus::RebootInitiated,
            backup_cancelled: false,
            report_id: None,
            app_name: "Fixture".into(),
            app_key: "k".into(),
            dry_run: false,
            backup_dir: String::new(),
            backup_verified: true,
            uninstall_ok: true,
            uninstall_message: "ok".into(),
            deleted: 1,
            failed: 2,
            skipped: 3,
            delayed: 4,
            processed: None,
            size_incomplete: IncompleteSizes::default(),
            reclaimed_kb: 5,
            kept_kb: 6,
            delayed_kb: 7,
            aborted: true,
            reboot_pending: true,
            reboot_gate_persisted: true,
            review_record_failed: false,
            uninstall_review: None,
            restore_point_ok: false,
            restore_point_msg: "msg".into(),
            history_save_failed: true,
            errors: vec!["e".into()],
            item_details: vec![ItemDetail {
                disposition: None,
                scope: None,
                path: "p".into(),
                kind: "file".into(),
                status: "failed".into(),
                message: "m".into(),
            }],
        };
        let json = serde_json::to_value(&report).unwrap();
        let obj = json.as_object().unwrap();
        // Presence and type of every field the frontend consumes.
        assert_eq!(obj["reboot_pending"], serde_json::json!(true));
        assert_eq!(obj["reboot_gate_persisted"], serde_json::json!(true));
        assert_eq!(obj["aborted"], serde_json::json!(true));
        assert_eq!(obj["backup_verified"], serde_json::json!(true));
        assert_eq!(obj["history_save_failed"], serde_json::json!(true));
        assert_eq!(obj["uninstall_ok"], serde_json::json!(true));
        assert_eq!(obj["uninstall_message"], serde_json::json!("ok"));
        assert_eq!(obj["deleted"], serde_json::json!(1));
        assert_eq!(obj["failed"], serde_json::json!(2));
        assert_eq!(obj["skipped"], serde_json::json!(3));
        assert_eq!(obj["delayed"], serde_json::json!(4));
        assert_eq!(obj["reclaimed_kb"], serde_json::json!(5));
        assert_eq!(obj["kept_kb"], serde_json::json!(6));
        assert_eq!(obj["delayed_kb"], serde_json::json!(7));
        assert_eq!(obj["app_key"], serde_json::json!("k"));
        assert!(obj["item_details"].is_array());
        assert!(obj["errors"].is_array());

        // `reboot_pending` must survive a round trip, not just serialization.
        let back: FullCleanupReport = serde_json::from_value(json).unwrap();
        assert!(back.reboot_pending && back.aborted && back.uninstall_ok);

        let uninstall = OfficialUninstallResult {
            ok: true,
            message: "m".into(),
            had_command: true,
            reboot_initiated: true,
            reboot_gate_persisted: true,
            review_record_failed: false,
            uninstall_review: None,
        };
        let ujson = serde_json::to_value(&uninstall).unwrap();
        assert_eq!(ujson["reboot_initiated"], serde_json::json!(true));
        assert_eq!(ujson["had_command"], serde_json::json!(true));
        let uback: OfficialUninstallResult = serde_json::from_value(ujson).unwrap();
        assert!(uback.reboot_initiated && uback.had_command && uback.ok);

        // A legacy payload without the newer optional fields still parses, so an
        // older report cannot break the UI.
        let legacy: FullCleanupReport = serde_json::from_value(serde_json::json!({
            "app_name": "L", "dry_run": false, "backup_dir": "", "uninstall_ok": false,
            "uninstall_message": "", "deleted": 0, "failed": 0, "skipped": 0,
            "aborted": false, "restore_point_ok": false, "restore_point_msg": "",
            "errors": [], "item_details": []
        }))
        .unwrap();
        assert!(!legacy.reboot_pending);
        assert_eq!(legacy.delayed, 0);
    }

    #[test]
    fn backup_cancellation_requires_an_observed_stop() {
        let flag = Arc::new(AtomicBool::new(false));
        with_operation_cancellation(flag.clone(), || {
            let (message, cancelled) = observe_cancellation(|| {
                flag.store(true, Ordering::Release);
                "copy failed"
            });
            assert_eq!(message, "copy failed");
            assert!(!cancelled);
            assert_eq!(
                observe_cancellation(scoped_cleanup_cancelled),
                (Some(true), true)
            );
            assert_eq!(observe_cancellation(cleanup_cancelled), (true, true));
            assert_eq!(observe_cancellation(|| ()), ((), false));
        });
    }

    #[test]
    fn a_new_cleanup_control_clears_a_stale_cancel() {
        cancel_cleanup_operation();
        assert!(cleanup_cancelled());
        begin_cleanup_control();
        assert!(!cleanup_cancelled());
    }
}

#[test]
fn interrupted_writer_requires_restart_until_process_exit() {
    crate::test_support::isolated(|| {
        let held = cleanup_lock().unwrap();
        assert_eq!(try_cleanup_lock("occupied").unwrap_err(), "occupied");
        assert!(wait_for_cleanup_lock(|| true).unwrap().is_none());
        drop(held);
        drop(try_cleanup_lock("occupied").unwrap());
        let lock = &CLEANUP_LOCK;
        let fault = std::thread::spawn(move || {
            let _held = lock.lock().unwrap();
            panic!("simulated worker interruption");
        });
        assert!(fault.join().is_err());
        assert!(lock.is_poisoned());
        for _ in 0..2 {
            assert_eq!(wait_for_cleanup_lock(|| false).unwrap_err(), INTERRUPTED);
            assert_eq!(cleanup_lock().unwrap_err(), INTERRUPTED);
            assert_eq!(try_cleanup_lock("occupied").unwrap_err(), INTERRUPTED);
        }
    });
}
