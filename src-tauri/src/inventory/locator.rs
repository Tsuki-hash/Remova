//! A single-use navigation hint. Only an ordinary scan can authorize cleanup.
use super::*;
use crate::executor::pending_review;
use crate::executor::reboot::{gate_status, GateStatus};
use crate::orphans::OrphanScanResult;
use crate::scan_allow::{self, ORPHAN_SCAN_KEY};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Location {
    Located { item_index: usize },
    Stale,
    Occupied,
    NoMatch,
    Incomplete,
}

struct Baseline {
    stamp: Stamp,
    revision: String,
    index: usize,
    digest: String,
}

enum Source {
    Inventory(Baseline),
    Review(pending_review::Target),
}

struct Locator {
    id: String,
    at: Instant,
    account: String,
    rules: String,
    source: Source,
    directory: (u32, u64),
}

static PENDING: Mutex<Option<Locator>> = Mutex::new(None);
const TTL: Duration = Duration::from_secs(120);

fn take(id: &str) -> Option<Locator> {
    let mut pending = PENDING.lock().ok()?;
    if pending.as_ref()?.id != id {
        return None;
    }
    pending.take().filter(|entry| entry.at.elapsed() < TTL)
}

pub(super) fn release(id: &str) {
    drop(take(id));
}

#[cfg(test)]
pub(super) fn expire_for_test() {
    PENDING.lock().unwrap().as_mut().unwrap().at -= TTL;
}

fn digest(row: &Entry) -> Result<String, String> {
    storage::digest(&serde_json::to_vec(row).map_err(|_| STALE)?)
}

pub(crate) fn run(
    scan_id: u32,
    work: impl FnOnce() -> Result<Association, String>,
) -> Result<Association, String> {
    scan_task::run_scoped_with_reset(
        scan_id,
        "inventory-match",
        || {
            if let Ok(mut pending) = PENDING.lock() {
                *pending = None;
            }
        },
        work,
    )?
}

pub(super) fn associate(id: &str, row: usize) -> Result<Association, String> {
    let (old, stamp, account, rules) = {
        let state = ACTIVE.lock().map_err(|_| STALE)?;
        let s = active(&state, id)?;
        let old = s
            .changes
            .get(row)
            .filter(|r| r.kind == Kind::Missing)
            .and_then(|r| r.before.clone())
            .filter(|r| !r.location.is_empty())
            .ok_or(STALE)?;
        (
            old,
            s.expected.clone().ok_or(STALE)?,
            s.current.scope.clone(),
            s.current.rules.clone(),
        )
    };
    let (observed, saved) = storage::load(&storage::path()?)?;
    let snapshot = saved
        .filter(|_| observed.as_ref() == Some(&stamp))
        .ok_or(STALE)?;
    let index = snapshot
        .entries
        .iter()
        .position(|r| r == &old)
        .ok_or(STALE)?;
    let source = Source::Inventory(Baseline {
        stamp,
        revision: snapshot.revision,
        index,
        digest: digest(&old)?,
    });
    prepare(source, account, rules, || {
        let state = ACTIVE.lock().map_err(|_| STALE)?;
        active(&state, id).map(|_| ())
    })
}

pub(crate) fn pending(id: u32, reference: String) -> Result<Association, String> {
    let source = Source::Review(pending_review::Target::new(id, reference)?);
    let marker = visibility()?.1;
    prepare(source, scope()?, marker, || Ok(())).map_err(|e| {
        if e == STALE {
            pending_review::STALE.into()
        } else {
            e
        }
    })
}

impl Source {
    fn verify(&self, rules: &IgnoreList, raw: &[InstalledApp]) -> Result<Entry, Location> {
        match self {
            Self::Review(target) => {
                let app = target.verify().map_err(|_| Location::Stale)?;
                let entry = Entry::from_app(&app);
                if !entry.visible(rules) || occupied(&entry, raw) {
                    return Err(Location::Stale);
                }
                Ok(entry)
            }
            Self::Inventory(b) => {
                let file = storage::path().map_err(|_| Location::Stale)?;
                let (stamp, saved) = storage::load(&file).map_err(|_| Location::Stale)?;
                let snapshot = saved
                    .filter(|s| stamp.as_ref() == Some(&b.stamp) && s.revision == b.revision)
                    .ok_or(Location::Stale)?;
                let old = snapshot.entries.get(b.index).ok_or(Location::Stale)?;
                if !old.visible(rules) || digest(old).ok().as_ref() != Some(&b.digest) {
                    return Err(Location::Stale);
                }
                if !still_missing(old, &snapshot.entries, raw, rules) {
                    return Err(Location::Occupied);
                }
                Ok(old.clone())
            }
        }
    }
}

type Observation = (Entry, IgnoreList, Vec<InstalledApp>, ScanCompleteness);

fn validate_source(source: &Source, account: &str, marker: &str) -> Result<Observation, Location> {
    let (rules, current) = visibility().map_err(|_| Location::Incomplete)?;
    if current != marker
        || scope().as_deref() != Ok(account)
        || !matches!(gate_status(), GateStatus::Clear)
    {
        return Err(Location::Stale);
    }
    let (raw, c) = apps::scan_install_registrations();
    if c.status != ScanStatus::Complete || !comparable(&c) {
        return Err(Location::Incomplete);
    }
    let entry = source.verify(&rules, &raw)?;
    Ok((entry, rules, raw, c))
}

fn prepare(
    source: Source,
    account: String,
    marker: String,
    current: impl FnOnce() -> Result<(), String>,
) -> Result<Association, String> {
    let validate = || validate_source(&source, &account, &marker);
    let failure = |reason| match reason {
        Location::Occupied => Ok(Association::Occupied),
        Location::Incomplete => Ok(Association::Incomplete),
        _ => Err(STALE.to_string()),
    };
    let (old, rules, raw, c) = match validate() {
        Ok(v) => v,
        Err(reason) => return failure(reason),
    };
    let scan = crate::orphans::review_candidates(&raw, &rules, &c);
    let index = match candidate(&old, &rules, &scan) {
        Ok(index) => index,
        Err(Location::NoMatch) => return Ok(Association::NoMatch),
        Err(reason) => return failure(reason),
    };
    let path = Path::new(&scan.items[index].path);
    let _pins = fsutil::pin_local_scan_path(path).map_err(|_| STALE)?;
    let directory = fsutil::local_directory_id(path).map_err(|_| STALE)?;
    if let Err(reason) = validate() {
        return failure(reason);
    }
    current()?;
    let candidate_id = token()?;
    let locator = Locator {
        id: candidate_id.clone(),
        at: Instant::now(),
        account,
        rules: marker,
        source,
        directory,
    };
    let mut saved = false;
    scan_task::publish(|| {
        if let Ok(mut pending) = PENDING.lock() {
            *pending = Some(locator);
            saved = true;
        }
    });
    if !saved {
        return Err(STALE.into());
    }
    Ok(Association::Match { candidate_id })
}

pub(super) fn candidate(
    old: &Entry,
    rules: &IgnoreList,
    scan: &OrphanScanResult,
) -> Result<usize, Location> {
    if scan.omitted > 0
        || scan.completeness.status != ScanStatus::Complete
        || !scan.completeness.failed_roots.is_empty()
    {
        return Err(Location::Incomplete);
    }
    let location = normalized(registration_directory(&old.location));
    let mut hits = scan
        .items
        .iter()
        .enumerate()
        .filter(|(_, item)| normalized(&item.path) == location);
    let (index, item) = hits.next().ok_or(Location::NoMatch)?;
    let path = Path::new(&item.path);
    if hits.next().is_some()
        || !matches!(item.kind, crate::scanner::ItemKind::Dir)
        || item.shared
        || item.service_bound
        || item.user_library
        || item.user_data
        || !crate::safety::is_safe_fs_for_delete(path)
        || crate::shared::is_shared_item(&old.name, &item.path, "")
        || ignore::is_path_ignored(rules, &item.path)
        || fsutil::local_directory_id(path).is_err()
    {
        return Err(Location::Occupied);
    }
    Ok(index)
}

fn finish(
    hint: &Locator,
    old: &Entry,
    rules: &IgnoreList,
    scan: &OrphanScanResult,
) -> Result<usize, Location> {
    let index = candidate(old, rules, scan)?;
    if !scan.cleanup_allowed || scan.scope_revision.is_none() {
        return Err(Location::Incomplete);
    }
    let item = &scan.items[index];
    let path = Path::new(&item.path);
    let _pins = fsutil::pin_local_scan_path(path).map_err(|_| Location::Stale)?;
    validate_source(&hint.source, &hint.account, &hint.rules)?;
    let allowed = scan_allow::resolve_app_files(
        ORPHAN_SCAN_KEY,
        scan.scope_revision,
        std::slice::from_ref(item),
    )
    .map_err(|_| Location::Stale)?;
    if allowed.expected(item) != Some(hint.directory)
        || fsutil::local_directory_id(path).ok() != Some(hint.directory)
        || scan_task::cancelled()
        || hint.at.elapsed() >= TTL
    {
        return Err(Location::Stale);
    }
    Ok(index)
}

pub(crate) fn scan(id: Option<&str>, extended: bool) -> OrphanScanResult {
    let ordinary = || {
        scan_task::checkpoint("registry", 0);
        let inventory = apps::scan_install_owners();
        crate::orphans::scan_orphans_with_install_owners(&inventory, extended)
    };
    let Some(id) = id else { return ordinary() };
    let failed = |reason| OrphanScanResult {
        location: Some(reason),
        items: vec![],
        omitted: 0,
        cleanup_allowed: false,
        scope_revision: None,
        completeness: ScanCompleteness::failed("inventory:stale".into()),
    };
    let Some(hint) = take(id).filter(|_| !extended) else {
        return failed(Location::Stale);
    };
    let (old, rules, _, _) = match validate_source(&hint.source, &hint.account, &hint.rules) {
        Ok(v) => v,
        Err(reason) => return failed(reason),
    };
    let mut result = ordinary();
    result.location = Some(match finish(&hint, &old, &rules, &result) {
        Ok(item_index) => Location::Located { item_index },
        Err(reason) => {
            if let Some(revision) = result.scope_revision.take() {
                scan_allow::retire_revision(ORPHAN_SCAN_KEY, revision);
            }
            result.items.clear();
            result.cleanup_allowed = false;
            reason
        }
    });
    result
}
