//! One cancellation boundary per root. After the first irreversible step the
//! parent may stop later roots, but cannot label this one as cancelled.
use super::*;
use crate::regops::InstallationWatch;

#[derive(Default)]
struct State {
    stop: bool,
    last_committed: bool,
    current: Option<Arc<AtomicU8>>,
}
#[derive(Default)]
pub(super) struct Task(Mutex<State>);
impl Task {
    pub(super) fn stop(&self) -> bool {
        let Ok(mut s) = self.0.lock() else {
            return false;
        };
        if s.last_committed {
            return false;
        }
        s.stop = true;
        if let Some(flag) = &s.current {
            let _ = flag.compare_exchange(
                cleanup_request::PREPARING,
                cleanup_request::CANCELLED,
                Ordering::AcqRel,
                Ordering::Acquire,
            );
        }
        true
    }
    fn stopped(&self) -> bool {
        self.0.lock().map_or(true, |s| s.stop)
    }
    fn begin(&self) -> Option<Arc<AtomicU8>> {
        let mut s = self.0.lock().ok()?;
        if s.stop {
            return None;
        }
        let flag = Arc::new(AtomicU8::new(cleanup_request::PREPARING));
        s.current = Some(flag.clone());
        Some(flag)
    }
    fn commit(&self, last: bool) -> bool {
        let Ok(mut s) = self.0.lock() else {
            return false;
        };
        if s.stop || !executor::enter_cleanup_deletion() {
            return false;
        }
        s.last_committed = last;
        true
    }
}

// A session directory can survive a stopped or failed backup. Its identity
// is useful for history even when no authenticated deletion receipt exists.
struct BackupSession {
    path: PathBuf,
    verified: bool,
}

#[derive(Debug, Serialize)]
pub(super) struct Outcome {
    path: PathBuf,
    pub(super) status: &'static str,
    pub(super) removed: usize,
    pub(super) verified: bool,
    pub(super) backup: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unverified_backup: Option<String>,
    pub(super) processed: crate::space_meter::Processed,
    history_saved: bool,
}
impl Outcome {
    fn not_started(path: PathBuf) -> Self {
        Self {
            path,
            status: "stopped",
            removed: 0,
            verified: false,
            backup: None,
            unverified_backup: None,
            processed: crate::space_meter::Processed::new(0, false),
            history_saved: true,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct Report {
    pub(super) rows: Vec<Outcome>,
}

struct Work<'a> {
    request: &'a Decision,
    task: &'a Task,
    context: &'a dyn Fn() -> Result<Context, String>,
    row: &'a Row,
    last: bool,
}
fn classify(err: FilesystemDeleteError) -> &'static str {
    match err {
        FilesystemDeleteError::Io(e) | FilesystemDeleteError::Inspection(e) => {
            match super::super::backup_receipt::file_error_code(&e) {
                Some(32 | 33) => "locked",
                Some(5) => "access",
                Some(2 | 3) => "changed",
                // Handle-relative opens may carry only an ErrorKind.
                _ if e.kind() == std::io::ErrorKind::PermissionDenied => "access",
                _ if e.kind() == std::io::ErrorKind::NotFound => "changed",
                _ => "io",
            }
        }
        FilesystemDeleteError::PartialRemoval(Some(cause)) => classify(*cause),
        FilesystemDeleteError::PartialRemoval(None) => "unknown",
        FilesystemDeleteError::BackupUnavailable(_) | FilesystemDeleteError::Unverified(_) => {
            "backup"
        }
        _ => "changed",
    }
}
impl Work<'_> {
    fn check(&self) -> Result<CleanupItem, &'static str> {
        let plan = &self.request.plan;
        if executor::cleanup_cancelled() {
            return Err("stopped");
        }
        if (self.context)().as_ref() != Ok(&plan.context) {
            return Err("changed");
        }
        let (proof, owners) = Proof::read(&plan.app, &plan.context).map_err(|_| "unknown")?;
        if proof != plan.proof || proof.shared(self.row.kind) {
            return Err("changed");
        }
        let name = self.row.path.to_str().ok_or("unknown")?;
        owners.verify(name).map_err(|_| "shared")?;
        let item = approved(&plan.app, &self.row.path, &proof.rules)?;
        crate::safe_copy::private_directory(&self.row.path, &plan.context.sid)
            .map_err(|_| "unknown")?;
        let tree = Tree::exclusive_cache(&self.row.path, &mut Budget::new());
        if tree.blocked().is_some() || plan.trees.get(name) != Some(&tree) {
            return Err("changed");
        }
        Ok(item)
    }

    fn process(
        &self,
        saved: &mut Option<BackupSession>,
        removed: &mut Vec<PathBuf>,
    ) -> Result<(), &'static str> {
        let plan = &self.request.plan;
        let path = &self.row.path;
        #[cfg(test)]
        let fixture =
            apps::inventory_test_support::current().map(|_| apps::scan_install_registrations());
        let watch = InstallationWatch::start();
        let item = self.check()?;
        let tree = plan.trees.get(&item.path).ok_or("changed")?;
        let mut live = LiveOwnership::new(RemovalOwner::Registered(None), None);
        let _pins = plan.proof.pin().map_err(|_| "changed")?;
        let profile = plan
            .proof
            .hold_profile(&plan.context)
            .map_err(|_| "changed")?;
        let selected = crate::safe_copy::PrivateDirectory::hold(path, &plan.context.sid, true)
            .map_err(|_| "changed")?;
        let actual = protection::tree::Mark::read(&selected.pin).map_err(|_| "changed")?;
        if tree.members.get(path) != Some(&actual) {
            return Err("changed");
        }
        let current = || {
            let unchanged = || watch.as_ref().is_some_and(InstallationWatch::unchanged);
            #[cfg(test)]
            let unchanged = || {
                if let Some((rows, coverage)) = &fixture {
                    let (actual, status) = apps::scan_install_registrations();
                    *coverage == status
                        && rows.len() == actual.len()
                        && rows.iter().zip(&actual).all(|(a, b)| {
                            protection::same_registration(a, b) && a.display_icon == b.display_icon
                        })
                } else {
                    unchanged()
                }
            };
            (self.context)().as_ref() == Ok(&plan.context)
                && apps::registration_stamp(&plan.app) == Some(plan.proof.stamp)
                && profile.current(&plan.context)
                && selected.check(&plan.context.sid).is_ok()
                && unchanged()
        };
        if !current() {
            return Err("changed");
        }
        let receipt = if self.request.backup {
            let items = std::slice::from_ref(&item);
            let receipt = BackupReceipt::capture(items).ok_or("stopped")?;
            let session = saved.insert(BackupSession {
                path: backup::create_session(&plan.app.name).map_err(|_| "backup")?,
                verified: false,
            });
            let (ok, failed, _) = backup::backup_reviewed(
                items,
                &session.path,
                Some(&plan.trees),
                None,
                &mut live,
                &|| if current() { Ok(()) } else { Err(STALE.into()) },
            );
            if ok != 1 || failed != 0 {
                // run() tracks cancellation observed by the failing stage.
                // Reading a later stop here would erase an independent error.
                return Err("backup");
            }
            let receipt = receipt.authenticate(&session.path).map_err(|_| "backup")?;
            session.verified = true;
            self.check()?;
            Some(receipt)
        } else {
            None
        };
        let rules = ignore::WriteRules::new(plan.proof.rules.clone());
        let mut gate = live.for_tree(&item.path);
        let check = || {
            gate().map_err(FilesystemDeleteError::Refused)?;
            if !current() {
                return Err(FilesystemDeleteError::ScanChanged);
            }
            rules.hold().map_err(FilesystemDeleteError::Refused)
        };
        let mut record = |member: &Path| removed.push(member.to_owned());
        if !self.task.commit(self.last) {
            return Err("stopped");
        }
        if let Some(receipt) = receipt {
            receipt
                .delete_recording(path, None, true, Some(tree), check, Some(&mut record))
                .map_err(classify)
        } else {
            let pinned = fsutil::PinnedLocalDeleteTree::with_entry_limit(path, tree.members.len())
                .map_err(|e| classify(e.into()))?;
            pinned.check_reviewed(tree).map_err(|_| "changed")?;
            pinned
                .remove_cache_members(check, record, FilesystemDeleteError::partial)
                .map_err(classify)
        }
    }
    fn run(&self) -> Outcome {
        let mut removed = vec![];
        let mut saved = None;
        let plan = &self.request.plan;
        let (result, before) = match self.task.begin() {
            Some(flag) => {
                let before = crate::space_meter::Volumes::start([self.row.path.as_path()]);
                let (result, cancelled) = executor::with_cleanup_request(flag, || {
                    executor::observe_cancellation(|| self.process(&mut saved, &mut removed))
                });
                // A late stop cannot change an independent error or undo
                // an already committed removal.
                if cancelled && result.is_err() && removed.is_empty() {
                    (Err("stopped"), None)
                } else {
                    (result, Some(before))
                }
            }
            None => return Outcome::not_started(self.row.path.clone()),
        };
        let path = self.row.path.clone();
        let name = path.to_str().unwrap_or_default();
        let verified=!removed.is_empty()&&removed.iter().all(|p|matches!(fsutil::scan_path_metadata(p),Err(e) if e.kind()==std::io::ErrorKind::NotFound));
        let status = match result {
            Ok(()) => "done",
            Err(_) if !removed.is_empty() => "partial",
            Err(reason) => reason,
        };
        let logical = removed
            .iter()
            .filter_map(|p| plan.trees.get(name)?.members.get(p)?.logical_file())
            .map(|(_, len)| u128::from(len))
            .sum();
        let mut processed =
            crate::space_meter::Processed::new(logical, matches!(status, "partial" | "unknown"));
        if let Some(before) = before {
            processed = processed.observed(before);
        }
        let stopped = status == "stopped";
        let history_saved = (stopped && saved.is_none())
            || crate::history::append_measured(
                &plan.app.name,
                u32::from(status == "done"),
                u32::from(!stopped && status != "done"),
                u32::from(stopped),
                0,
                stopped,
                false,
                saved
                    .as_ref()
                    .and_then(|s| s.path.to_str())
                    .unwrap_or_default(),
                Some(processed.clone()),
                result.err().filter(|_| !removed.is_empty()).map(|reason| {
                    crate::history::PartialCache {
                        removed: removed.len(),
                        reason: reason.to_owned(),
                    }
                }),
            )
            .is_ok();
        let (backup, unverified_backup) = match saved {
            Some(session) => {
                let id = session
                    .path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .map(str::to_owned);
                if session.verified {
                    (id, None)
                } else {
                    (None, id)
                }
            }
            None => (None, None),
        };
        Outcome {
            path,
            status,
            removed: removed.len(),
            verified,
            processed,
            history_saved,
            backup,
            unverified_backup,
        }
    }
}
pub(super) fn execute(
    mut request: Decision,
    task: &Task,
    context: impl Fn() -> Result<Context, String>,
) -> Result<Report, String> {
    // A cancelled waiter never owns the cleanup or the previous report's
    // lock diagnostics, even when a stop races acquisition of the lock.
    let Some(guard) =
        executor::wait_for_cleanup_lock(|| task.stopped())?.filter(|_| !task.stopped())
    else {
        return Ok(Report {
            rows: request
                .rows
                .into_iter()
                .map(|row| Outcome::not_started(row.path))
                .collect(),
        });
    };
    if executor::reboot::any_pending()
        || executor::dispatch::waiting()
        || crate::config_export::paused()
    {
        return Err(BUSY.into());
    }
    if request.plan.created.elapsed() >= TTL {
        return Err(STALE.into());
    }
    let mut files = std::collections::HashMap::new();
    crate::locks::remember_failed_lock_roots(
        &guard,
        &request.plan.app.install_location,
        &[],
        Default::default(),
    );
    let mut approved = std::mem::take(&mut request.plan.trees);
    let selected = std::mem::take(&mut request.rows);
    let rows = selected
        .iter()
        .enumerate()
        .map(|(i, row)| {
            request.plan.trees.clear();
            if let Some((name, tree)) = approved.remove_entry(row.path.to_str().unwrap_or_default())
            {
                request.plan.trees.insert(name, tree);
            }
            let (outcome, conflicts) = crate::locks::capture_conflicts(&request.plan.trees, || {
                Work {
                    request: &request,
                    task,
                    context: &context,
                    row,
                    last: i + 1 == selected.len(),
                }
                .run()
            });
            if outcome.status == "locked" {
                files.extend(conflicts);
            }
            outcome
        })
        .collect::<Vec<_>>();
    let locks = rows
        .iter()
        .filter(|row| row.status == "locked")
        .filter_map(|row| Some((row.path.to_str()?.to_owned(), true)))
        .collect::<Vec<_>>();
    crate::locks::remember_failed_lock_roots(
        &guard,
        &request.plan.app.install_location,
        &locks,
        files,
    );
    Ok(Report { rows })
}
