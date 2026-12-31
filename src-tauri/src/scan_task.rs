//! Task-local cancellation for read-only association scans; never used by deletion.
use serde::Serialize;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

#[derive(Clone, Serialize)]
pub struct Progress {
    pub stage: String,
    pub found: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work: Option<WorkProgress>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkUnit {
    Roots,
    Folders,
}

#[derive(Clone, Copy, Serialize)]
pub struct WorkProgress {
    pub completed: usize,
    pub total: usize,
    pub unit: WorkUnit,
}

struct Task {
    id: u32,
    scope: Option<&'static str>,
    /// `Arc` so a worker thread can hold a live view of the flag: the
    /// thread-local `CURRENT` is not visible to a thread spawned inside a scan.
    cancelled: Arc<AtomicBool>,
    committed: AtomicBool,
    /// Set while the one winner performs its external commit. Cancellation cannot
    /// revoke a commit after its winner has been reserved.
    committing: AtomicBool,
    started: bool,
    /// Set while the reservation waits for its worker. A caller that never
    /// reaches `run` would hold one of the eight slots for good, so a waiting
    /// reservation expires; a started task leaves through `run` or `cancel`.
    reserved_at: Option<Instant>,
    progress: Mutex<Progress>,
    /// Last (stage pointer, stage length, found) published to `progress`.
    /// `checkpoint` is called per root and per item and almost always repeats
    /// the previous call; short-circuiting here avoids a `String` allocation and
    /// a mutex write on the hot path.
    last_stage_ptr: AtomicUsize,
    last_stage_len: AtomicUsize,
    last_found: AtomicUsize,
    last_had_work: AtomicBool,
}

static NEXT: AtomicU32 = AtomicU32::new(1);
/// Concurrent scan ceiling. Kept separate from `begin` so the boundary is
/// testable without occupying the global task map and starving other tests.
const MAX_SCAN_TASKS: usize = 8;

fn at_capacity(active: usize) -> bool {
    active >= MAX_SCAN_TASKS
}

/// How long an unclaimed scan reservation keeps its slot.
const RESERVATION_TTL: Duration = Duration::from_secs(60);

/// Drop the reservations whose caller never reached `run`. Only those: a task
/// that entered `run` is released by its guard, however long the work takes.
fn expire_unclaimed(tasks: &mut BTreeMap<u32, Arc<Task>>, now: Instant) {
    tasks.retain(|_, task| {
        task.reserved_at
            .is_none_or(|reserved| now.duration_since(reserved) < RESERVATION_TTL)
    });
}

/// The task table with its expired reservations dropped.
fn locked_tasks() -> Result<MutexGuard<'static, BTreeMap<u32, Arc<Task>>>, String> {
    let mut tasks = tasks().lock().map_err(|_| "scan:state")?;
    expire_unclaimed(&mut tasks, Instant::now());
    Ok(tasks)
}

fn new_task(id: u32, reserved_at: Instant) -> Arc<Task> {
    Arc::new(Task {
        id,
        scope: None,
        cancelled: Arc::new(AtomicBool::new(false)),
        committed: AtomicBool::new(false),
        committing: AtomicBool::new(false),
        started: false,
        reserved_at: Some(reserved_at),
        progress: Mutex::new(Progress {
            stage: "preparing".into(),
            found: 0,
            work: None,
        }),
        last_stage_ptr: AtomicUsize::new(0),
        last_stage_len: AtomicUsize::new(0),
        last_found: AtomicUsize::new(usize::MAX),
        last_had_work: AtomicBool::new(false),
    })
}

/// Move one waiting reservation's start into the past, as a caller that never
/// reached `run` leaves it. Only the test's own reservation is aged, so the
/// reservations of tests running at the same time keep their real deadline.
#[cfg(test)]
pub(crate) fn age_reservation_for_test(id: u32, reserved_at: Instant) -> bool {
    let Ok(mut tasks) = tasks().lock() else {
        return false;
    };
    let Some(task) = tasks.get_mut(&id) else {
        return false;
    };
    let Some(task) = Arc::get_mut(task) else {
        return false;
    };
    task.reserved_at = Some(reserved_at);
    true
}

fn latest() -> &'static Mutex<BTreeMap<&'static str, u32>> {
    static LATEST: OnceLock<Mutex<BTreeMap<&'static str, u32>>> = OnceLock::new();
    LATEST.get_or_init(|| Mutex::new(BTreeMap::new()))
}
fn tasks() -> &'static Mutex<BTreeMap<u32, Arc<Task>>> {
    static TASKS: OnceLock<Mutex<BTreeMap<u32, Arc<Task>>>> = OnceLock::new();
    TASKS.get_or_init(|| Mutex::new(BTreeMap::new()))
}
thread_local! {
    static CURRENT: RefCell<Option<Arc<Task>>> = const { RefCell::new(None) };
}

pub fn begin() -> Result<u32, String> {
    let mut tasks = locked_tasks()?;
    if at_capacity(tasks.len()) {
        return Err("scan:busy".into());
    }
    // `fetch_update` is deprecated (renamed `try_update`), and the rename is not
    // available on every toolchain this crate still builds with — so use the
    // compare_exchange primitive directly. Semantics are unchanged: the previous
    // value is handed out and overflow is an error rather than a wrapped id.
    let id = loop {
        let current = NEXT.load(Ordering::SeqCst);
        match current.checked_add(1) {
            Some(next) => {
                if NEXT
                    .compare_exchange(current, next, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
                {
                    break current;
                }
            }
            None => return Err("scan:state".into()),
        }
    };
    tasks.insert(id, new_task(id, Instant::now()));
    Ok(id)
}

pub fn cancel(id: u32) -> Result<bool, String> {
    let mut tasks = locked_tasks()?;
    if let Some(task) = tasks.get(&id) {
        if task.committed.load(Ordering::SeqCst) || task.committing.load(Ordering::SeqCst) {
            return Ok(false);
        }
        task.cancelled.store(true, Ordering::SeqCst);
        if !task.started {
            tasks.remove(&id);
        }
        return Ok(true);
    }
    Ok(false)
}

pub fn progress(id: u32) -> Option<Progress> {
    let tasks = tasks().lock().ok()?;
    tasks.get(&id)?.progress.lock().ok().map(|p| p.clone())
}

/// New scans supersede only their own source. IDs also reject out-of-order workers.
pub fn run_scoped<T>(id: u32, scope: &'static str, work: impl FnOnce() -> T) -> Result<T, String> {
    run_scoped_with_reset(id, scope, || {}, work)
}

/// Retire the previous transient result as part of admitting its successor.
/// Reset only in-memory state. Never call task APIs or perform I/O here.
/// The worker remains cancellable until it publishes its one final result.
pub(crate) fn run_scoped_with_reset<T>(
    id: u32,
    scope: &'static str,
    reset: impl FnOnce(),
    work: impl FnOnce() -> T,
) -> Result<T, String> {
    {
        let mut tasks = locked_tasks()?;
        let mut latest = latest().lock().map_err(|_| "scan:state")?;
        if latest.get(scope).is_some_and(|previous| *previous > id) {
            tasks.remove(&id);
            return Err("scan:cancelled".into());
        }
        let task = tasks.get_mut(&id).ok_or("scan:cancelled")?;
        Arc::get_mut(task).ok_or("scan:busy")?.scope = Some(scope);
        tasks.retain(|other, task| {
            if *other < id && task.scope == Some(scope) {
                if !task.committed.load(Ordering::SeqCst) && !task.committing.load(Ordering::SeqCst)
                {
                    task.cancelled.store(true, Ordering::SeqCst);
                }
                task.started
            } else {
                true
            }
        });
        latest.insert(scope, id);
        reset();
    }
    run(id, work)
}

/// Publish a scan allow-list atomically with cancellation/supersession checks.
/// State locks remain held through the in-memory publication so a newer scan or
/// cancellation cannot overtake the admitted write.
pub fn publish(work: impl FnOnce()) {
    CURRENT.with(|current| {
        let current = current.borrow();
        let Some(task) = current.as_ref() else {
            work();
            return;
        };
        let Ok(_tasks) = tasks().lock() else {
            task.cancelled.store(true, Ordering::SeqCst);
            return;
        };
        let Ok(latest) = latest().lock() else {
            task.cancelled.store(true, Ordering::SeqCst);
            return;
        };
        if task.cancelled.load(Ordering::SeqCst)
            || task.committed.load(Ordering::SeqCst)
            || task.committing.load(Ordering::SeqCst)
            || task
                .scope
                .is_some_and(|scope| latest.get(scope) != Some(&task.id))
        {
            task.cancelled.store(true, Ordering::SeqCst);
            return;
        }
        task.committing.store(true, Ordering::SeqCst);
        work();
        task.committing.store(false, Ordering::SeqCst);
        task.committed.store(true, Ordering::SeqCst);
    });
}

/// A task can be claimed once. Pending cancellation also rejects a late worker.
pub struct CommitPermit(());

/// Final session metadata commit is serialized with cancellation. Never used by deletion.
pub fn commit<T>(work: impl FnOnce(&CommitPermit) -> Result<T, String>) -> Result<T, String> {
    let task = CURRENT.with(|current| current.borrow().clone());
    let Some(task) = task else {
        return work(&CommitPermit(()));
    };
    {
        let _tasks = locked_tasks()?;
        let _latest = latest().lock().map_err(|_| "scan:state")?;
        if task.committed.load(Ordering::SeqCst)
            || task.committing.load(Ordering::SeqCst)
            || task.cancelled.load(Ordering::SeqCst)
            || task
                .scope
                .is_some_and(|scope| _latest.get(scope) != Some(&task.id))
        {
            return Err("scan:cancelled".into());
        }
        // Reserve the only commit winner before releasing the locks. A concurrent
        // cancel observes `committing` and cannot revoke an operation already doing
        // external I/O; other commit callers are rejected deterministically.
        task.committing.store(true, Ordering::SeqCst);
    }
    let result = work(&CommitPermit(()));
    let Ok(_tasks) = tasks().lock() else {
        return Err("scan:state".into());
    };
    task.committing.store(false, Ordering::SeqCst);
    if result.is_ok() {
        task.committed.store(true, Ordering::SeqCst);
    }
    result
}

pub fn run<T>(id: u32, work: impl FnOnce() -> T) -> Result<T, String> {
    let task = {
        let mut tasks = locked_tasks()?;
        let task = tasks.get_mut(&id).ok_or("scan:cancelled")?;
        let task_mut = Arc::get_mut(task).ok_or("scan:busy")?;
        if task_mut.started {
            return Err("scan:busy".into());
        }
        task_mut.started = true;
        task_mut.reserved_at = None;
        task.clone()
    };
    CURRENT.with(|c| *c.borrow_mut() = Some(task.clone()));
    struct Guard(u32);
    impl Drop for Guard {
        fn drop(&mut self) {
            CURRENT.with(|c| *c.borrow_mut() = None);
            if let Ok(mut tasks) = tasks().lock() {
                tasks.remove(&self.0);
            }
        }
    }
    let _guard = Guard(id);
    if task.cancelled.load(Ordering::SeqCst) {
        return Err("scan:cancelled".into());
    }
    let result = work();
    if task.cancelled.load(Ordering::SeqCst) {
        Err("scan:cancelled".into())
    } else {
        Ok(result)
    }
}

pub fn cancelled() -> bool {
    CURRENT.with(|c| {
        c.borrow()
            .as_ref()
            .is_some_and(|t| t.cancelled.load(Ordering::SeqCst))
    })
}

/// True when this thread is running inside a scan task.
///
/// Size walks use it to tell a batch scan (background) from a direct user request
/// (foreground) when they contend for the global walk slots.
pub fn has_task() -> bool {
    CURRENT.with(|c| c.borrow().is_some())
}

/// A live view of the current task's cancellation flag.
///
/// A thread spawned inside a scan has no thread-local `CURRENT`, so without one
/// of these it can neither observe cancellation nor be counted as part of the
/// scan that spawned it.
#[derive(Clone)]
pub struct CancelWatch(Arc<AtomicBool>);

impl CancelWatch {
    pub fn cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// The current task's cancellation flag, or a watch that is never cancelled when
/// this thread runs outside a scan.
pub fn cancel_watch() -> CancelWatch {
    CURRENT.with(|c| {
        c.borrow()
            .as_ref()
            .map(|t| CancelWatch(Arc::clone(&t.cancelled)))
            .unwrap_or(CancelWatch(Arc::new(AtomicBool::new(false))))
    })
}

/// Upper bound on the threads one batch of reads may use.
const MAX_READ_WORKERS: usize = 8;

/// How many threads read a list of `count` items: none worth spawning below
/// `min_parallel`, otherwise one per processor up to [`MAX_READ_WORKERS`].
pub(crate) fn read_workers(count: usize, min_parallel: usize) -> usize {
    if count < min_parallel {
        return 1;
    }
    std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .clamp(1, MAX_READ_WORKERS)
        .min(count)
}

/// Maps `items` to `read(item)`, in input order, over at most `workers` threads.
///
/// For the independent, read-only calls a cold scan makes by the thousand —
/// opening registry keys, reading shortcut headers — which were serial and
/// dominated the first analysis of a process. Workers have no thread-local
/// task context, so cancellation reaches them through the watch. After a
/// cancellation the result ends where a serial loop would have stopped: the
/// first slice that did not finish cuts the list, and nothing after it is kept.
pub(crate) fn read_all<T, R>(
    items: &[T],
    workers: usize,
    read: impl Fn(&T) -> R + Sync + Send,
) -> Vec<R>
where
    T: Sync,
    R: Send,
{
    if workers <= 1 || items.len() < 2 {
        let watch = cancel_watch();
        return items
            .iter()
            .take_while(|_| !watch.cancelled())
            .map(read)
            .collect();
    }
    // Every worker shares the reader and the watch; only the references move.
    let cancel = &cancel_watch();
    let read = &read;
    let chunk = items.len().div_ceil(workers);
    let mut out = Vec::with_capacity(items.len());
    std::thread::scope(|scope| {
        let handles: Vec<_> = items
            .chunks(chunk)
            .map(|slice| {
                scope.spawn(move || {
                    let mut done = Vec::with_capacity(slice.len());
                    for item in slice {
                        if cancel.cancelled() {
                            break;
                        }
                        done.push(read(item));
                    }
                    done
                })
            })
            .collect();
        for (handle, slice) in handles.into_iter().zip(items.chunks(chunk)) {
            let complete = out.len() + slice.len();
            out.extend(handle.join().unwrap_or_default());
            if out.len() < complete {
                break;
            }
        }
    });
    out
}

/// A watch that is already cancelled. Lets tests prove that a worker which has
/// no thread-local task context still observes cancellation (A3).
#[cfg(test)]
pub(crate) fn cancelled_watch_for_test() -> CancelWatch {
    CancelWatch(Arc::new(AtomicBool::new(true)))
}

/// Report progress and check for cancellation.
///
/// Stage names must live for the whole process: pointer identity lets a repeated
/// `(stage, found)` pair skip re-publishing without an allocation or string
/// comparison. A temporary string could reuse an earlier stage's address and
/// suppress a real change, so its lifetime is rejected by the signature.
///
/// ```
/// assert!(remova_lib::scan_task::checkpoint("files", 0));
/// ```
///
/// ```compile_fail
/// let stage = String::from("files");
/// remova_lib::scan_task::checkpoint(stage.as_str(), 0);
/// ```
pub fn checkpoint(stage: &'static str, found: usize) -> bool {
    publish_progress(stage, found, None)
}

pub fn checkpoint_work(stage: &'static str, found: usize, work: WorkProgress) {
    publish_progress(stage, found, (work.total > 0).then_some(work));
}

fn publish_progress(stage: &'static str, found: usize, work: Option<WorkProgress>) -> bool {
    #[cfg(test)]
    checkpoint_log::record(stage, found);
    CURRENT.with(|c| {
        if let Some(task) = c.borrow().as_ref() {
            let ptr = stage.as_ptr() as usize;
            let len = stage.len();
            let unchanged = work.is_none()
                && !task.last_had_work.load(Ordering::Relaxed)
                && task.last_stage_ptr.load(Ordering::Relaxed) == ptr
                && task.last_stage_len.load(Ordering::Relaxed) == len
                && task.last_found.load(Ordering::Relaxed) == found;
            if !unchanged {
                if let Ok(mut p) = task.progress.lock() {
                    *p = Progress {
                        stage: stage.into(),
                        found,
                        work,
                    };
                }
                task.last_stage_ptr.store(ptr, Ordering::Relaxed);
                task.last_stage_len.store(len, Ordering::Relaxed);
                task.last_found.store(found, Ordering::Relaxed);
                task.last_had_work.store(work.is_some(), Ordering::Relaxed);
            }
        }
    });
    !cancelled()
}

/// Test-only record of the checkpoints published on one thread, in call order.
///
/// A scan reports its phase through `checkpoint` anyway, so the performance
/// baseline attributes one analysis to its phases from these marks instead of
/// asking the scanners to time themselves. Nothing here exists outside a test
/// build.
#[cfg(test)]
pub(crate) mod checkpoint_log {
    use super::*;
    use std::time::Instant;

    /// One published checkpoint and the caller's clocks when it arrived.
    pub(crate) struct Mark {
        pub stage: &'static str,
        pub found: usize,
        pub at: Instant,
        pub cpu: crate::perf_baseline::CpuTimes,
    }

    thread_local! {
        static LOG: RefCell<Option<Vec<Mark>>> = const { RefCell::new(None) };
    }

    /// Upper bound on recorded marks, so a scan that reports per item cannot
    /// grow the baseline's output without limit.
    const MAX_MARKS: usize = 512;

    pub(super) fn record(stage: &'static str, found: usize) {
        LOG.with(|log| {
            if let Some(log) = log.borrow_mut().as_mut() {
                if log.len() < MAX_MARKS {
                    log.push(Mark {
                        stage,
                        found,
                        at: Instant::now(),
                        cpu: crate::perf_baseline::CpuTimes::sample(),
                    });
                }
            }
        });
    }

    /// Runs `work` with every checkpoint it publishes recorded in call order.
    /// The record is cleared afterwards, including after a panic.
    pub(crate) fn capture<T>(work: impl FnOnce() -> T) -> (T, Vec<Mark>) {
        LOG.with(|log| *log.borrow_mut() = Some(Vec::new()));
        struct Clear;
        impl Drop for Clear {
            fn drop(&mut self) {
                LOG.with(|log| *log.borrow_mut() = None);
            }
        }
        let _clear = Clear;
        let value = work();
        let log = LOG.with(|log| log.borrow_mut().take()).unwrap_or_default();
        (value, log)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // These independent scenarios share the process-wide eight-slot queue.
    // Keep their reservations separate, including on high core count hosts.
    // Each race test still drives its own competing workers concurrently.
    static RESERVATIONS: Mutex<()> = Mutex::new(());

    #[test]
    fn measured_progress_can_change_at_the_same_checkpoint_and_be_cleared() {
        let _reservations = RESERVATIONS.lock().unwrap_or_else(|e| e.into_inner());
        let id = begin().unwrap();
        run(id, || {
            let mut work = WorkProgress {
                completed: 0,
                total: 4,
                unit: WorkUnit::Roots,
            };
            checkpoint_work("sizes", 20, work);
            work.completed = 1;
            checkpoint_work("sizes", 20, work);
            let payload = serde_json::to_value(progress(id).unwrap()).unwrap();
            assert_eq!(
                payload["work"],
                serde_json::json!({ "completed": 1, "total": 4, "unit": "roots" })
            );
            assert!(checkpoint("sizes", 20));
            assert!(progress(id).unwrap().work.is_none());
        })
        .unwrap();
    }

    #[test]
    fn metadata_commit_and_cancel_have_a_single_winner() {
        let _reservations = RESERVATIONS.lock().unwrap_or_else(|e| e.into_inner());
        let id = begin().unwrap();
        assert_eq!(
            run(id, || {
                commit(|_| Ok(())).unwrap();
                assert!(!cancel(id).unwrap());
                "committed"
            }),
            Ok("committed")
        );
        let id = begin().unwrap();
        assert_eq!(
            run(id, || {
                assert!(cancel(id).unwrap());
                assert_eq!(
                    commit::<()>(|_| panic!("committed after cancellation")),
                    Err("scan:cancelled".into())
                );
            }),
            Err("scan:cancelled".into())
        );
    }

    #[test]
    fn newer_scope_task_does_not_cancel_an_inflight_commit() {
        let _reservations = RESERVATIONS.lock().unwrap_or_else(|e| e.into_inner());
        let old = begin().unwrap();
        let (entered, waiting) = std::sync::mpsc::channel();
        let (proceed, released) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            run_scoped(old, "session-commit", || {
                commit(|_| {
                    entered.send(()).unwrap();
                    released.recv().unwrap();
                    Ok(42)
                })
            })
        });
        waiting.recv().unwrap();
        let new = begin().unwrap();
        assert_eq!(run_scoped(new, "session-commit", || "new"), Ok("new"));
        proceed.send(()).unwrap();
        assert_eq!(worker.join().unwrap(), Ok(Ok(42)));
    }

    #[test]
    fn resetting_transient_state_does_not_grant_a_second_commit() {
        let _reservations = RESERVATIONS.lock().unwrap_or_else(|e| e.into_inner());
        let id = begin().unwrap();
        let mut events = vec![];
        let result = run_scoped_with_reset(
            id,
            "reset-test",
            || {},
            || {
                publish(|| events.push("published"));
                assert!(!cancel(id).unwrap());
                publish(|| events.push("duplicate"));
            },
        );
        assert_eq!(result, Err("scan:cancelled".into()));
        assert_eq!(events, ["published"]);
    }

    #[test]
    fn cancelled_scan_cannot_publish_authorization() {
        let _reservations = RESERVATIONS.lock().unwrap_or_else(|e| e.into_inner());
        let id = begin().unwrap();
        let result = run(id, || {
            cancel(id).unwrap();
            publish(|| panic!("published partial scan"));
        });
        assert_eq!(result, Err("scan:cancelled".into()));
    }

    #[test]
    fn newer_scope_scan_blocks_older_publication_but_other_scopes_stay_valid() {
        let _reservations = RESERVATIONS.lock().unwrap_or_else(|e| e.into_inner());
        let old = begin().unwrap();
        let result = run_scoped(old, "test-scoped-publication", || {
            std::thread::spawn(|| {
                let new = begin().unwrap();
                run_scoped(new, "test-scoped-publication", || {
                    let mut published = false;
                    publish(|| published = true);
                    assert!(published);
                })
                .unwrap();
            })
            .join()
            .unwrap();
            publish(|| panic!("late old scan overwrote authorization"));
        });
        assert_eq!(result, Err("scan:cancelled".into()));
        let other = begin().unwrap();
        run_scoped(other, "test-independent-scope", || {
            let mut published = false;
            publish(|| published = true);
            assert!(published);
        })
        .unwrap();
    }

    #[test]
    fn newer_scan_cannot_overtake_an_inflight_publication() {
        let _reservations = RESERVATIONS.lock().unwrap_or_else(|e| e.into_inner());
        let _guard = crate::scan_allow::test_lock();
        let old = begin().unwrap();
        let new = begin().unwrap();
        let published = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let old_value = std::sync::Arc::clone(&published);
        let old_thread = std::thread::spawn(move || {
            run_scoped(old, "atomic-publication", || {
                publish(|| {
                    entered_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    old_value.store(1, Ordering::SeqCst);
                });
            })
        });
        entered_rx.recv().unwrap();

        let new_value = std::sync::Arc::clone(&published);
        let (new_started_tx, new_started_rx) = std::sync::mpsc::channel();
        let new_thread = std::thread::spawn(move || {
            new_started_tx.send(()).unwrap();
            run_scoped(new, "atomic-publication", || {
                publish(|| new_value.store(2, Ordering::SeqCst));
            })
        });
        new_started_rx.recv().unwrap();
        release_tx.send(()).unwrap();

        assert!(old_thread.join().unwrap().is_ok());
        assert!(new_thread.join().unwrap().is_ok());
        assert_eq!(published.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn pending_cancel_rejects_late_worker_without_running_it() {
        let _reservations = RESERVATIONS.lock().unwrap_or_else(|e| e.into_inner());
        let id = begin().unwrap();
        cancel(id).unwrap();
        assert_eq!(
            run(id, || panic!("cancelled worker ran")),
            Err::<(), _>("scan:cancelled".into())
        );
        assert!(progress(id).is_none());
    }

    #[test]
    fn cancellation_is_local_and_partial_result_is_rejected() {
        let _reservations = RESERVATIONS.lock().unwrap_or_else(|e| e.into_inner());
        let a = begin().unwrap();
        let b = begin().unwrap();
        assert_eq!(
            run(a, || {
                assert!(checkpoint("files", 3));
                assert_eq!(progress(a).unwrap().found, 3);
                cancel(a).unwrap();
                assert!(!checkpoint("registry", 3));
                "partial"
            }),
            Err("scan:cancelled".into())
        );
        assert!(!cancelled());
        assert_eq!(
            run(b, || {
                assert!(!cancelled());
                "complete"
            }),
            Ok("complete")
        );
        assert!(progress(a).is_none());
        assert!(progress(b).is_none());
    }

    #[test]
    fn the_task_cap_boundary_is_eight() {
        assert!(!at_capacity(0));
        assert!(!at_capacity(7));
        assert!(at_capacity(8));
        assert!(at_capacity(9));
        assert_eq!(MAX_SCAN_TASKS, 8);
    }

    /// A caller that reserved a scan and never reached `run` must not hold a
    /// slot for good: the reservation expires, a late claim is refused without
    /// running the work, and nothing is left to cancel.
    #[test]
    fn an_unclaimed_reservation_expires_and_a_late_claim_is_refused() {
        let _reservations = RESERVATIONS.lock().unwrap_or_else(|e| e.into_inner());
        let stale = begin().unwrap();
        assert!(age_reservation_for_test(
            stale,
            Instant::now() - RESERVATION_TTL
        ));
        assert!(progress(stale).is_some());
        // The next table access is what drops it.
        let fresh = begin().unwrap();
        assert!(progress(stale).is_none());
        assert_eq!(cancel(stale), Ok(false));
        assert_eq!(
            run(stale, || panic!("an expired reservation ran its work")),
            Err::<(), _>("scan:cancelled".into())
        );
        assert!(progress(fresh).is_some(), "a reservation made now is kept");
        run(fresh, || ()).unwrap();
    }

    #[test]
    fn only_waiting_reservations_expire() {
        let now = Instant::now();
        let mut running = new_task(4, now - Duration::from_secs(3600));
        {
            let task = Arc::get_mut(&mut running).unwrap();
            task.started = true;
            task.reserved_at = None;
        }
        let mut table = BTreeMap::from([
            (1, new_task(1, now)),
            (
                2,
                new_task(2, now - RESERVATION_TTL + Duration::from_millis(1)),
            ),
            (3, new_task(3, now - RESERVATION_TTL)),
            (4, running),
        ]);
        expire_unclaimed(&mut table, now);
        assert_eq!(table.keys().copied().collect::<Vec<_>>(), [1, 2, 4]);
        // An hour past its reservation the started task still holds its slot.
        expire_unclaimed(&mut table, now + Duration::from_secs(3600));
        assert_eq!(table.keys().copied().collect::<Vec<_>>(), [4]);
    }

    #[test]
    fn expired_reservations_free_a_full_table_after_one_minute() {
        assert_eq!(RESERVATION_TTL, Duration::from_secs(60));
        let now = Instant::now();
        let mut table: BTreeMap<u32, Arc<Task>> =
            (0..8).map(|id| (id, new_task(id, now))).collect();
        assert!(at_capacity(table.len()));
        expire_unclaimed(&mut table, now + RESERVATION_TTL - Duration::from_millis(1));
        assert!(at_capacity(table.len()), "still inside the deadline");
        expire_unclaimed(&mut table, now + RESERVATION_TTL);
        assert!(!at_capacity(table.len()));
        assert!(table.is_empty());
    }

    #[test]
    fn panic_releases_task_and_thread_context() {
        let _reservations = RESERVATIONS.lock().unwrap_or_else(|e| e.into_inner());
        let id = begin().unwrap();
        assert!(std::panic::catch_unwind(|| run(id, || panic!("worker"))).is_err());
        assert!(!cancelled());
        assert!(progress(id).is_none());
    }

    /// `checkpoint` is called per root and per item. Repeating the previous
    /// (stage, found) must not lose the published progress, and a change must
    /// still land — the short-circuit is a cache, not a filter.
    #[test]
    fn repeated_checkpoint_keeps_progress_and_still_reports_changes() {
        let _reservations = RESERVATIONS.lock().unwrap_or_else(|e| e.into_inner());
        let id = begin().unwrap();
        run(id, || {
            assert!(checkpoint("files", 3));
            assert_eq!(progress(id).unwrap().found, 3);
            // Same stage and count: still observable, still truthy.
            for _ in 0..5 {
                assert!(checkpoint("files", 3));
            }
            assert_eq!(progress(id).unwrap().found, 3);
            assert_eq!(progress(id).unwrap().stage, "files");
            // A new count publishes; a new stage publishes.
            assert!(checkpoint("files", 4));
            assert_eq!(progress(id).unwrap().found, 4);
            assert!(checkpoint("registry", 4));
            assert_eq!(progress(id).unwrap().stage, "registry");
            assert_eq!(progress(id).unwrap().found, 4);
            // Going back to a lower count is a change too.
            assert!(checkpoint("registry", 1));
            assert_eq!(progress(id).unwrap().found, 1);
        })
        .unwrap();
    }

    /// A worker spawned inside a scan has no thread-local task context. It must
    /// still see the scan's cancellation through the watch, or a cancelled scan
    /// keeps a size walk running on a thread the scan no longer controls.
    #[test]
    fn cancel_watch_lets_a_worker_thread_observe_scan_cancellation() {
        let _reservations = RESERVATIONS.lock().unwrap_or_else(|e| e.into_inner());
        let id = begin().unwrap();
        let result = run(id, || {
            let watch = cancel_watch();
            assert!(!watch.cancelled());
            let worker = std::thread::spawn(move || {
                // No thread-local task here — only the watch.
                assert!(!has_task());
                assert!(!cancelled());
                watch.cancelled()
            });
            assert!(!worker.join().unwrap());
            cancel(id).unwrap();
            let watch = cancel_watch();
            let worker = std::thread::spawn(move || watch.cancelled());
            assert!(worker.join().unwrap(), "worker must see the cancellation");
        });
        assert_eq!(result, Err("scan:cancelled".into()));
    }

    /// The batch read answers in input order whether it ran on one thread or
    /// several, so a scan cannot tell the difference.
    #[test]
    fn read_all_keeps_the_input_order_on_every_thread_count() {
        let items: Vec<String> = (0..1_000).map(|n| format!("item-{n}")).collect();
        let expected: Vec<usize> = (0..1_000).collect();
        for workers in [0, 1, 3, 8, 64] {
            let got = read_all(&items, workers, |item| item[5..].parse::<usize>().unwrap());
            assert_eq!(got, expected, "workers = {workers}");
        }
    }

    /// A cancelled batch ends where a serial loop would have stopped: the
    /// first slice that did not finish cuts the list, whatever the others read.
    #[test]
    fn read_all_stops_at_the_first_slice_cancelled() {
        let _reservations = RESERVATIONS.lock().unwrap_or_else(|e| e.into_inner());
        let items: Vec<usize> = (0..400).collect();
        let id = begin().unwrap();
        run(id, || {
            let got = read_all(&items, 4, |item| {
                if *item == 60 {
                    cancel(id).unwrap();
                }
                *item
            });
            assert_eq!(got, (0..=60).collect::<Vec<_>>());
        })
        .unwrap_err();
    }

    #[test]
    fn serial_reads_stop_before_the_next_item_even_on_a_cache_hit() {
        let _reservations = RESERVATIONS.lock().unwrap_or_else(|e| e.into_inner());
        for (size, workers) in [(1, 8), (64, 1), (255, 1), (256, 0)] {
            let id = begin().unwrap();
            let calls = std::sync::atomic::AtomicUsize::new(0);
            run(id, || {
                let got = read_all(&vec![7; size], workers, |v| {
                    calls.fetch_add(1, Ordering::Relaxed);
                    cancel(id).unwrap();
                    *v
                });
                assert_eq!(got, [7]);
            })
            .unwrap_err();
            assert_eq!(calls.load(Ordering::Relaxed), 1);
        }
    }

    #[test]
    fn read_workers_stay_between_one_and_the_cap() {
        assert_eq!(read_workers(0, 256), 1);
        assert_eq!(read_workers(255, 256), 1);
        let many = read_workers(20_000, 256);
        assert!((1..=MAX_READ_WORKERS).contains(&many), "{many}");
        assert_eq!(read_workers(3, 1), 3.min(many));
    }
}

#[cfg(test)]
pub(crate) mod enumeration_probe {
    use std::cell::Cell;
    thread_local! {
        static PLAN:Cell<Option<(u32,&'static str,usize)>>=const{Cell::new(None)};
        static COUNT:Cell<usize>=const{Cell::new(0)};
    }
    pub(crate) fn observed(stage: &str) {
        if let Some((id, expected, limit)) = PLAN.get() {
            if stage == expected {
                let seen = COUNT.get() + 1;
                COUNT.set(seen);
                if seen == limit {
                    assert!(super::cancel(id).unwrap());
                }
            }
        }
    }
    pub(crate) fn measure(stage: &'static str, limit: usize, run: impl FnOnce()) {
        let id = super::begin().unwrap();
        COUNT.set(0);
        PLAN.set(Some((id, stage, limit)));
        let result = super::run(id, run);
        PLAN.set(None);
        let count = COUNT.get();
        println!("stage={stage} stop={limit} observed={count}");
        assert!(super::progress(id).is_none());
        if limit == 0 {
            result.unwrap();
            assert!(count > 0);
        } else {
            assert_eq!(result.unwrap_err(), "scan:cancelled");
            assert_eq!(count, limit);
        }
    }
}
