//! A cancelled or abandoned cleanup request cannot affect another operation.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAX_REQUESTS: usize = 8;
const RESERVATION_TTL: Duration = Duration::from_secs(60);
const BUSY: &str = "too many cleanup requests";
pub(super) const PREPARING: u8 = 0;
pub(super) const CANCELLED: u8 = 1;
pub(super) const DELETING: u8 = 2;

struct Request {
    reserved_at: Option<Instant>,
    cancelled: Arc<AtomicU8>,
}

#[derive(Default)]
struct Requests {
    last_id: u32,
    entries: BTreeMap<u32, Request>,
}

impl Requests {
    fn expire_unclaimed(&mut self, now: Instant) {
        self.entries.retain(|_, request| {
            request
                .reserved_at
                .is_none_or(|reserved| now.duration_since(reserved) < RESERVATION_TTL)
        });
    }
}

static REQUESTS: Mutex<Requests> = Mutex::new(Requests {
    last_id: 0,
    entries: BTreeMap::new(),
});

pub(super) fn active() -> bool {
    REQUESTS.lock().map_or(true, |mut requests| {
        requests.expire_unclaimed(Instant::now());
        !requests.entries.is_empty()
    })
}

pub(crate) fn begin() -> Result<u32, String> {
    let mut requests = REQUESTS.lock().map_err(|_| BUSY)?;
    let now = Instant::now();
    requests.expire_unclaimed(now);
    if requests.entries.len() >= MAX_REQUESTS {
        return Err(BUSY.into());
    }
    let id = requests.last_id.checked_add(1).ok_or(BUSY)?;
    requests.last_id = id;
    requests.entries.insert(
        id,
        Request {
            reserved_at: Some(now),
            cancelled: Arc::new(AtomicU8::new(PREPARING)),
        },
    );
    Ok(id)
}

// Serialize only the final process creation with cancellation. Release the
// guard before waiting for the child so cancellation can still stop cleanup.
static VENDOR_HANDOFF: Mutex<()> = Mutex::new(());

pub(super) fn launch_vendor<T>(launch: impl FnOnce() -> T) -> Option<T> {
    let _guard = VENDOR_HANDOFF.lock().unwrap_or_else(|e| e.into_inner());
    (!super::cleanup_cancelled()).then(launch)
}

pub(crate) fn cancel(id: u32) -> bool {
    let _guard = VENDOR_HANDOFF.lock().unwrap_or_else(|e| e.into_inner());
    let Ok(mut requests) = REQUESTS.lock() else {
        return false;
    };
    let Some(request) = requests.entries.get(&id) else {
        return false;
    };
    if request.reserved_at.is_some() {
        requests.entries.remove(&id);
    } else {
        return request
            .cancelled
            .compare_exchange(PREPARING, CANCELLED, Ordering::AcqRel, Ordering::Acquire)
            .is_ok();
    }
    true
}

pub(crate) struct CleanupRequest {
    id: u32,
    cancelled: Arc<AtomicU8>,
}

impl CleanupRequest {
    pub(crate) fn claim(id: u32) -> Result<Self, String> {
        let mut requests = REQUESTS.lock().map_err(|_| BUSY)?;
        requests.expire_unclaimed(Instant::now());
        let request = requests
            .entries
            .get_mut(&id)
            .ok_or("cleanup request cancelled or expired")?;
        if request.reserved_at.take().is_none() {
            return Err("cleanup request already started".into());
        }
        Ok(Self {
            id,
            cancelled: Arc::clone(&request.cancelled),
        })
    }

    pub(crate) fn run<T>(self, work: impl FnOnce() -> T) -> T {
        super::with_cleanup_request(Arc::clone(&self.cancelled), work)
    }
}

impl Drop for CleanupRequest {
    fn drop(&mut self) {
        if let Ok(mut requests) = REQUESTS.lock() {
            requests.entries.remove(&self.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_and_vendor_creation_have_one_order() {
        let id = begin().unwrap();
        CleanupRequest::claim(id).unwrap().run(|| {
            assert!(std::thread::spawn(move || cancel(id)).join().unwrap());
            assert_eq!(
                launch_vendor(|| panic!("cancelled before launch")),
                None::<()>
            );
            assert!(!super::super::enter_cleanup_deletion());
        });
        let id = begin().unwrap();
        CleanupRequest::claim(id).unwrap().run(|| {
            let (tx, rx) = std::sync::mpsc::channel();
            let worker = launch_vendor(|| {
                let (ready, started) = std::sync::mpsc::channel();
                let worker = std::thread::spawn(move || {
                    ready.send(()).unwrap();
                    tx.send(cancel(id)).unwrap();
                });
                started.recv().unwrap();
                assert!(rx.try_recv().is_err());
                worker
            })
            .unwrap();
            assert!(rx.recv().unwrap());
            worker.join().unwrap();
            assert!(!super::super::enter_cleanup_deletion());
        });
    }

    #[test]
    fn accepted_cancel_and_deletion_are_mutually_exclusive() {
        let cancelled = begin().unwrap();
        CleanupRequest::claim(cancelled).unwrap().run(|| {
            assert!(cancel(cancelled));
            assert!(!super::super::enter_cleanup_deletion());
            assert!(super::super::cleanup_cancelled());
        });
        let writing = begin().unwrap();
        CleanupRequest::claim(writing).unwrap().run(|| {
            assert!(super::super::enter_cleanup_deletion());
            assert!(!std::thread::spawn(move || cancel(writing)).join().unwrap());
            assert!(!super::super::cleanup_cancelled());
        });
        assert!(!cancel(writing));
    }

    #[test]
    fn cancellation_only_reaches_the_claimed_cleanup_id() {
        let one = begin().unwrap();
        let two = begin().unwrap();
        let first = CleanupRequest::claim(one).unwrap();
        let second = CleanupRequest::claim(two).unwrap();
        assert!(CleanupRequest::claim(one).is_err());
        first.run(|| {
            assert!(std::thread::spawn(move || cancel(one)).join().unwrap());
            assert!(super::super::cleanup_cancelled());
            assert!(!std::thread::spawn(super::super::cleanup_cancelled)
                .join()
                .unwrap());
            second.run(|| assert!(!super::super::cleanup_cancelled()));
            assert!(super::super::cleanup_cancelled());
        });
        assert!(!cancel(one));
        assert!(!cancel(two));
        assert!(!super::super::cleanup_cancelled());
        let abandoned = begin().unwrap();
        assert!(cancel(abandoned));
        assert!(CleanupRequest::claim(abandoned).is_err());
    }

    #[test]
    fn a_cancelled_cleanup_leaves_an_unrelated_lock_holder_alone() {
        for queued in [false, true] {
            let held = super::super::CLEANUP_LOCK
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let id = begin().unwrap();
            let request = CleanupRequest::claim(id).unwrap();
            let cancelled = crate::test_support::cancel_during_wait(
                held,
                queued,
                Duration::from_secs(5),
                move || {
                    request.run(|| {
                        super::super::wait_for_cleanup_lock(super::super::cleanup_cancelled)
                            .unwrap()
                            .is_none()
                    })
                },
                || assert!(cancel(id)),
            );
            assert!(cancelled);
            assert!(!cancel(id));
            assert!(CleanupRequest::claim(id).is_err());
            assert!(!super::super::cleanup_cancelled());
        }
    }
}
