//! A comparison is a read-only observation. No saved field authorizes an operation.
use crate::apps::InstalledApp;
use crate::ignore::{self, IgnoreList};
use crate::scan_contract::{ScanCompleteness, ScanStatus};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

const DESKTOP: [&str; 3] = ["HKCU", "HKLM32", "HKLM64"];

fn comparable(c: &ScanCompleteness) -> bool {
    matches!(c.status, ScanStatus::Complete) && c.roots_scanned == 4 && c.failed_roots.is_empty()
        || c.status == ScanStatus::Partial
            && c.roots_scanned == 3
            && c.failed_roots == [crate::apps::STORE_INVENTORY_ROOT]
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    source: String,
    registry_key: String,
    aliases: Vec<String>,
    name: String,
    publisher: String,
    version: String,
    location: String,
}

pub(crate) fn normalized(path: &str) -> String {
    path.trim_end_matches(['/', '\\'])
        .replace('/', "\\")
        .to_lowercase()
}

/// A partial registration may veto ownership, never authorize a write.
/// In particular a missing version does not rule out a profile consumer.
pub(crate) fn may_share_profile(app: &InstalledApp, other: &InstalledApp, image: &str) -> bool {
    let name = other.name.trim().to_ascii_lowercase();
    let (icon, _) = crate::apps::parse_display_icon(&other.display_icon);
    let family = match image {
        "Code.exe" => name.contains("visual studio code"),
        "chrome.exe" => name.starts_with("google chrome"),
        "notepad++.exe" => name.starts_with("notepad++"),
        _ => false,
    };
    family
        || name.eq_ignore_ascii_case(app.name.trim())
        || std::path::Path::new(&icon)
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|leaf| leaf.eq_ignore_ascii_case(image))
        || (!other.install_location.trim().is_empty()
            && normalized(other.install_location.trim().trim_matches('"'))
                == normalized(app.install_location.trim().trim_matches('"')))
}

/// A display icon alone often refers to a shared system DLL. Only infer a
/// directory when a standalone uninstaller independently names that parent.
pub(crate) fn paired_install_root(
    row: &InstalledApp,
    required_image: Option<&str>,
) -> Option<std::path::PathBuf> {
    let (icon, _) = crate::apps::parse_display_icon(&row.display_icon);
    let path = std::path::Path::new(&icon);
    let parent = path.parent()?;
    let leaf = path.file_name()?.to_str()?;
    if !path.is_absolute()
        || parent.parent().is_none()
        || !leaf.to_ascii_lowercase().ends_with(".exe")
        || required_image.is_some_and(|exe| !exe.eq_ignore_ascii_case(leaf))
    {
        return None;
    }
    let executable = parent.join("uninstall.exe");
    let expected = executable.to_str()?;
    let exact = |command: &str| {
        command
            .trim()
            .trim_matches('"')
            .eq_ignore_ascii_case(expected)
    };
    // Granting access to a profile requires the original exact match.
    // A competing installation can veto access through either command.
    let paired = if required_image.is_some() {
        exact(&row.uninstall_string)
    } else {
        [&row.uninstall_string, &row.quiet_uninstall_string]
            .into_iter()
            .any(|command| {
                exact(command)
                    || crate::msi_target::split(command).is_some_and(|args| {
                        args.first()
                            .is_some_and(|exe| exe.eq_ignore_ascii_case(expected))
                    })
            })
    };
    paired.then(|| parent.to_owned())
}

pub(crate) fn overlaps(a: &str, b: &str) -> bool {
    let a = normalized(a);
    let b = normalized(b);
    !a.is_empty()
        && !b.is_empty()
        && (std::path::Path::new(&a).starts_with(&b) || std::path::Path::new(&b).starts_with(&a))
}

impl Entry {
    fn from_app(a: &InstalledApp) -> Self {
        Self {
            source: a.source.clone(),
            registry_key: a.registry_key.clone(),
            aliases: vec![],
            name: a.name.clone(),
            publisher: a.publisher.clone(),
            version: a.version.clone(),
            location: a.install_location.clone(),
        }
    }
    fn keys(&self) -> impl Iterator<Item = String> + '_ {
        std::iter::once(&self.registry_key)
            .chain(&self.aliases)
            .map(|v| v.to_lowercase())
    }
    fn visible(&self, rules: &IgnoreList) -> bool {
        !self.name.trim().is_empty()
            && !ignore::is_app_ignored(rules, &self.name, &self.publisher, &self.location)
    }
}

fn leaf(k: &str) -> &str {
    k.rsplit('\\').next().unwrap_or("")
}

// Do not use the ordinary list's legacy alias map as product evidence.
pub(crate) fn duplicate_views(a: &InstalledApp, b: &InstalledApp) -> bool {
    matches!(
        (a.source.as_str(), b.source.as_str()),
        ("HKLM32", "HKLM64") | ("HKLM64", "HKLM32")
    ) && !leaf(&a.registry_key).is_empty()
        && leaf(&a.registry_key).eq_ignore_ascii_case(leaf(&b.registry_key))
        && a.name.eq_ignore_ascii_case(&b.name)
        && a.version == b.version
        && a.publisher.eq_ignore_ascii_case(&b.publisher)
        && normalized(&a.install_location) == normalized(&b.install_location)
        && a.uninstall_string == b.uninstall_string
        && a.quiet_uninstall_string == b.quiet_uninstall_string
        && (crate::shared::first_guid(leaf(&a.registry_key))
            .is_some_and(|guid| guid.eq_ignore_ascii_case(leaf(&a.registry_key)))
            || (!a.publisher.is_empty()
                && !a.install_location.is_empty()
                && !a.version.is_empty()
                && (!a.uninstall_string.is_empty() || !a.quiet_uninstall_string.is_empty())))
}

struct Capture {
    entries: Vec<Entry>,
    // Never serialized. Hidden owners can veto a conclusion but cannot supply display data.
    other_keys: HashSet<String>,
    other_roots: HashSet<String>,
    lost_commands: HashSet<String>,
    msi_targets: HashMap<String, HashSet<String>>,
}

fn capture(raw: &[InstalledApp], rules: &IgnoreList) -> Capture {
    let mut result = Capture {
        entries: Vec::new(),
        other_keys: HashSet::new(),
        other_roots: HashSet::new(),
        lost_commands: HashSet::new(),
        msi_targets: HashMap::new(),
    };
    let mut view = HashMap::<String, (usize, &InstalledApp)>::new();
    for a in raw.iter().filter(|a| DESKTOP.contains(&a.source.as_str())) {
        // A live MSI command can veto a match but never authorize a merge.
        // Keep these targets out of the persisted baseline and display rows.
        for command in [&a.uninstall_string, &a.quiet_uninstall_string] {
            for code in crate::msi_target::parse(command)
                .into_iter()
                .flat_map(|v| v.codes)
            {
                result
                    .msi_targets
                    .entry(a.registry_key.to_lowercase())
                    .or_default()
                    .insert(code);
            }
        }
        let entry = Entry::from_app(a);
        if !entry.visible(rules)
            || crate::apps::looks_system_update(&a.name)
            || (a.uninstall_string.trim().is_empty() && a.quiet_uninstall_string.trim().is_empty())
        {
            let key = a.registry_key.to_lowercase();
            if entry.visible(rules)
                && a.uninstall_string.trim().is_empty()
                && a.quiet_uninstall_string.trim().is_empty()
            {
                result.lost_commands.insert(key.clone());
            }
            result.other_keys.insert(key);
            if !a.install_location.is_empty() {
                result.other_roots.insert(normalized(&a.install_location));
            }
            continue;
        }
        if a.source != "HKCU" {
            let id = leaf(&a.registry_key).to_lowercase();
            if let Some(&(i, earlier)) = view.get(&id) {
                if duplicate_views(a, earlier) {
                    result.entries[i].aliases.push(entry.registry_key);
                    continue;
                }
            } else {
                view.insert(id, (result.entries.len(), a));
            }
        }
        result.entries.push(entry);
    }
    result
}

#[derive(Serialize, Debug, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Kind {
    New,
    Missing,
    Changed,
    Information,
    Review,
}
#[derive(Serialize, Debug, Clone)]
struct Change {
    kind: Kind,
    before: Option<Entry>,
    after: Option<Entry>,
    version_changed: bool,
    moved: bool,
}
impl Change {
    fn new(kind: Kind, before: Option<&Entry>, after: Option<&Entry>) -> Self {
        let pair = before.zip(after).filter(|_| kind == Kind::Changed);
        Self {
            kind,
            before: before.cloned(),
            after: after.cloned(),
            version_changed: pair.is_some_and(|(a, b)| a.version != b.version),
            moved: pair.is_some_and(|(a, b)| normalized(&a.location) != normalized(&b.location)),
        }
    }
}

#[derive(Default)]
struct Index {
    keys: HashMap<String, Vec<usize>>,
    roots: HashMap<String, usize>,
}
impl Index {
    fn build(rows: &[Entry]) -> Self {
        let mut idx = Self::default();
        for (i, r) in rows.iter().enumerate() {
            for k in r.keys() {
                idx.keys.entry(k).or_default().push(i);
            }
            if !r.location.is_empty() {
                *idx.roots.entry(normalized(&r.location)).or_default() += 1;
            }
        }
        idx
    }
    fn hits(&self, r: &Entry) -> HashSet<usize> {
        r.keys()
            .filter_map(|k| self.keys.get(&k))
            .flatten()
            .copied()
            .collect()
    }
    fn conflict(&self, r: &Entry) -> bool {
        self.roots
            .get(&normalized(&r.location))
            .is_some_and(|n| *n > 1)
            || r.keys()
                .any(|k| self.keys.get(&k).is_some_and(|v| v.len() != 1))
    }
}

// A product code crossing views can veto "missing", even if the product
// was renamed. It does not by itself prove the two installs are identical.
fn product_code(key: &str) -> Option<String> {
    let id = leaf(key);
    crate::shared::first_guid(id)
        .filter(|guid| guid.eq_ignore_ascii_case(id))
        .map(|_| id.to_ascii_lowercase())
}

fn differences(old: &[Entry], capture: &Capture) -> Vec<Change> {
    let current = &capture.entries;
    let (prev, next) = (Index::build(old), Index::build(current));
    let mut changes = vec![];
    let previous_codes: HashSet<_> = old
        .iter()
        .flat_map(Entry::keys)
        .filter_map(|key| product_code(&key))
        .collect();
    let current_codes: HashSet<_> = current
        .iter()
        .flat_map(Entry::keys)
        .chain(capture.other_keys.iter().cloned())
        .filter_map(|key| product_code(&key))
        .chain(capture.msi_targets.values().flatten().cloned())
        .collect();
    let mut unmatched = Vec::new();
    let mut unpaired_names = HashSet::new();
    for row in old {
        let hits = next.hits(row);
        if hits.is_empty() {
            unmatched.push(row);
            unpaired_names.insert(row.name.to_lowercase());
            continue;
        }
        if hits.len() != 1 {
            changes.push(Change::new(Kind::Review, Some(row), None));
            continue;
        }
        let new = &current[*hits.iter().next().unwrap()];
        let kind = if prev.conflict(row)
            || next.conflict(new)
            || prev.hits(new).len() != 1
            || !row.name.eq_ignore_ascii_case(&new.name)
            || !row.publisher.eq_ignore_ascii_case(&new.publisher)
            || capture.other_roots.contains(&normalized(&new.location))
            || row.keys().any(|k| capture.other_keys.contains(&k))
        {
            Kind::Review
        } else if row.version.is_empty()
            || new.version.is_empty()
            || row.location.is_empty() != new.location.is_empty()
        {
            Kind::Information
        } else if row.version != new.version
            || normalized(&row.location) != normalized(&new.location)
        {
            Kind::Changed
        } else {
            continue;
        };
        changes.push(Change::new(kind, Some(row), Some(new)));
    }
    let mut new_names = HashSet::new();
    for row in current {
        let matches = prev.hits(row);
        if !matches.is_empty() {
            if matches.iter().any(|&i| next.hits(&old[i]).len() != 1) {
                changes.push(Change::new(Kind::Review, None, Some(row)));
            }
            continue;
        }
        let name = row.name.to_lowercase();
        let kind = if next.conflict(row)
            || prev.roots.contains_key(&normalized(&row.location))
            || unpaired_names.contains(&name)
            || row
                .keys()
                .filter_map(|key| product_code(&key))
                .any(|id| previous_codes.contains(&id))
            || row.keys().any(|key| {
                capture
                    .msi_targets
                    .get(&key)
                    .is_some_and(|codes| !codes.is_disjoint(&previous_codes))
            })
            || capture.other_roots.contains(&normalized(&row.location))
        {
            Kind::Review
        } else {
            Kind::New
        };
        new_names.insert(name);
        changes.push(Change::new(kind, None, Some(row)));
    }
    for row in unmatched {
        let kind = if row.keys().any(|k| capture.lost_commands.contains(&k)) {
            Kind::Information
        } else if prev.conflict(row)
            || new_names.contains(&row.name.to_lowercase())
            || row
                .keys()
                .filter_map(|key| product_code(&key))
                .any(|id| current_codes.contains(&id))
            || next.roots.contains_key(&normalized(&row.location))
            || capture.other_roots.contains(&normalized(&row.location))
            || row.keys().any(|k| capture.other_keys.contains(&k))
        {
            Kind::Review
        } else {
            Kind::Missing
        };
        changes.push(Change::new(kind, Some(row), None));
    }
    changes
}

#[cfg(test)]
mod tests;

mod storage;

use crate::{apps, fsutil, scan_task};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use storage::{Snapshot, Stamp};

const STALE: &str = "inventory:stale";

pub(crate) fn token() -> Result<String, String> {
    unsafe { windows::Win32::System::Com::CoCreateGuid() }
        .map(|guid| format!("{guid:?}"))
        .map_err(|_| STALE.into())
}
pub(crate) fn visibility() -> Result<(IgnoreList, String), String> {
    let rules = ignore::load_checked().map_err(|_| "inventory:rules")?;
    let stamp = storage::digest(&serde_json::to_vec(&rules).map_err(|_| "inventory:rules")?)?;
    Ok((rules, stamp))
}

fn scope() -> Result<String, String> {
    let account = crate::sysops::current_user_sid().ok_or(STALE)?;
    Ok(format!(
        "desktop-v1:{}",
        storage::digest(account.as_bytes())?
    ))
}

struct Session {
    at: Instant,
    id: String,
    expected: Option<Stamp>,
    baseline: Vec<Entry>,
    current: Snapshot,
    changes: Vec<Change>,
}
static ACTIVE: Mutex<Option<Session>> = Mutex::new(None);

#[derive(Serialize)]
pub(crate) struct Comparison {
    id: String,
    state: &'static str,
    previous: Option<u64>,
    captured_at: u64,
    path: String,
    coverage: ScanCompleteness,
    items: Vec<Entry>,
    changes: Vec<Change>,
}
fn compare() -> Result<Comparison, String> {
    let (rules, marker) = visibility()?;
    let (raw, coverage) = apps::scan_install_registrations();
    if !scan_task::checkpoint("files", raw.len()) || !comparable(&coverage) {
        return Err("inventory:sources".into());
    }
    let captured = capture(&raw, &rules);
    let file = storage::path()?;
    let (expected, old) = storage::load(&file)?;
    let current = Snapshot {
        format: 1,
        captured_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| STALE)?
            .as_secs(),
        revision: token()?,
        scope: scope()?,
        rules: marker,
        entries: captured.entries.clone(),
    };
    current.bytes()?;
    let mut previous = None;
    let mut baseline = vec![];
    let mut changes = vec![];
    let state = match old {
        None if expected.is_none() => "first",
        None => "damaged",
        Some(b) if b.scope != current.scope => "different",
        Some(b) => {
            previous = Some(b.captured_at);
            if b.rules != current.rules || !b.entries.iter().all(|row| row.visible(&rules)) {
                "different"
            } else {
                changes = differences(&b.entries, &captured);
                baseline = b.entries;
                "ready"
            }
        }
    };
    if visibility()?.1 != current.rules {
        return Err(STALE.into());
    }
    let id = token()?;
    let view = Comparison {
        id: id.clone(),
        state,
        previous,
        captured_at: current.captured_at,
        path: file.display().to_string(),
        coverage,
        items: captured.entries,
        changes: changes.clone(),
    };
    let mut session = ACTIVE.lock().map_err(|_| STALE)?;
    scan_task::publish(|| {
        *session = Some(Session {
            at: Instant::now(),
            id,
            expected,
            baseline,
            current,
            changes,
        })
    });
    Ok(view)
}

fn active<'a>(s: &'a Option<Session>, id: &str) -> Result<&'a Session, String> {
    s.as_ref()
        .filter(|s| s.id == id && s.at.elapsed() < Duration::from_secs(900))
        .ok_or_else(|| STALE.into())
}
fn validate(s: &Session) -> Result<IgnoreList, String> {
    let (rules, stamp) = visibility()?;
    if stamp != s.current.rules
        || scope()? != s.current.scope
        || storage::load(&storage::path()?)?.0 != s.expected
    {
        return Err(STALE.into());
    }
    Ok(rules)
}
fn change_file(id: &str, clear: bool) -> Result<(), String> {
    if crate::executor::reboot::any_pending() {
        return Err("reboot:pending".into());
    }
    let mut state = ACTIVE.lock().map_err(|_| STALE)?;
    let session = active(&state, id)?;
    let rules = validate(session)?;
    if !clear {
        let (raw, c) = apps::scan_install_registrations();
        if !comparable(&c) || capture(&raw, &rules).entries != session.current.entries {
            return Err(STALE.into());
        }
        validate(session)?;
    }
    storage::update(
        &storage::path()?,
        &session.expected,
        (!clear).then_some(&session.current),
    )?;
    *state = None;
    Ok(())
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Association {
    Match { candidate_id: String },
    NoMatch,
    Occupied,
    Incomplete,
}

fn occupied(old: &Entry, raw: &[InstalledApp]) -> bool {
    raw.iter().any(|r| {
        old.keys().any(|k| k.eq_ignore_ascii_case(&r.registry_key))
            || overlaps(&old.location, &r.install_location)
    })
}
// Recompute against the original baseline at both boundaries. Key and
// directory equality alone miss a reinstall that moved and changed view.
fn still_missing(
    old: &Entry,
    baseline: &[Entry],
    raw: &[InstalledApp],
    rules: &IgnoreList,
) -> bool {
    if occupied(old, raw) {
        return false;
    }
    let fresh = capture(raw, rules);
    if raw.iter().any(|app| {
        DESKTOP.contains(&app.source.as_str())
            && (app.name.eq_ignore_ascii_case(&old.name)
                || leaf(&app.registry_key).eq_ignore_ascii_case(leaf(&old.registry_key)))
            && fresh.other_keys.contains(&app.registry_key.to_lowercase())
    }) {
        return false;
    }
    differences(baseline, &fresh)
        .iter()
        .filter(|change| change.kind == Kind::Missing && change.before.as_ref() == Some(old))
        .count()
        == 1
}

fn check_candidate(
    old: &Entry,
    rules: &IgnoreList,
    scan: &crate::orphans::OrphanScanResult,
) -> Result<Association, String> {
    use Association::*;
    if scan.omitted > 0
        || scan.completeness.status != ScanStatus::Complete
        || !scan.completeness.failed_roots.is_empty()
    {
        return Ok(Incomplete);
    }
    let mut hits = scan
        .items
        .iter()
        .filter(|item| normalized(&item.path) == normalized(&old.location));
    let Some(item) = hits.next() else {
        return Ok(NoMatch);
    };
    let path = std::path::Path::new(&item.path);
    if hits.next().is_some()
        || item.shared
        || item.service_bound
        || item.user_library
        || item.user_data
        || !crate::safety::is_safe_fs_for_delete(path)
        || crate::shared::is_shared_item(&old.name, &item.path, "")
        || ignore::is_path_ignored(rules, &item.path)
        || fsutil::local_directory_id(path).is_err()
    {
        return Ok(Occupied);
    }
    Ok(Match {
        candidate_id: token()?,
    })
}

fn associate(id: &str, row: usize) -> Result<Association, String> {
    let (old, rules, baseline) = {
        let state = ACTIVE.lock().map_err(|_| STALE)?;
        let s = active(&state, id)?;
        let old = s
            .changes
            .get(row)
            .filter(|r| r.kind == Kind::Missing)
            .and_then(|r| r.before.clone())
            .filter(|r| !r.location.is_empty())
            .ok_or(STALE)?;
        (old, validate(s)?, s.baseline.clone())
    };
    let (raw, c) = apps::scan_install_registrations();
    if c.status != ScanStatus::Complete || !comparable(&c) {
        return Ok(Association::Incomplete);
    }
    if !still_missing(&old, &baseline, &raw, &rules) {
        return Ok(Association::Occupied);
    }
    // The scan gets no historical path or name and cannot publish cleanup rights.
    let scan = crate::orphans::review_candidates(&raw, &rules, &c);
    let result = check_candidate(&old, &rules, &scan)?;
    // Keep the freshly scanned candidate pinned during the final owner check.
    let _pins = if matches!(result, Association::Match { .. }) {
        let current = scan
            .items
            .iter()
            .find(|item| normalized(&item.path) == normalized(&old.location))
            .ok_or(STALE)?;
        Some(fsutil::pin_local_scan_path(std::path::Path::new(&current.path)).map_err(|_| STALE)?)
    } else {
        None
    };
    let (raw, c) = apps::scan_install_registrations();
    let state = ACTIVE.lock().map_err(|_| STALE)?;
    validate(active(&state, id)?)?;
    if c.status != ScanStatus::Complete || !comparable(&c) {
        return Ok(Association::Incomplete);
    }
    if !still_missing(&old, &baseline, &raw, &rules) {
        return Ok(Association::Occupied);
    }
    Ok(result)
}

#[tauri::command]
pub(crate) async fn compare_install_inventory(scan_id: u32) -> Result<Comparison, String> {
    tauri::async_runtime::spawn_blocking(move || {
        scan_task::run_scoped(scan_id, "inventory", compare)
    })
    .await
    .map_err(|_| STALE)??
}
#[tauri::command]
pub(crate) async fn update_install_baseline(
    comparison_id: String,
    clear: bool,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || change_file(&comparison_id, clear))
        .await
        .map_err(|_| STALE)?
}
#[tauri::command]
pub(crate) async fn match_previous_install(
    comparison_id: String,
    row_id: usize,
    scan_id: u32,
) -> Result<Association, String> {
    tauri::async_runtime::spawn_blocking(move || {
        scan_task::run_scoped(scan_id, "inventory-match", || {
            associate(&comparison_id, row_id)
        })
    })
    .await
    .map_err(|_| STALE)??
}
#[tauri::command]
pub(crate) async fn close_inventory(comparison_id: String) {
    let _ = tauri::async_runtime::spawn_blocking(move || {
        if let Ok(mut state) = ACTIVE.lock() {
            if state.as_ref().is_some_and(|s| s.id == comparison_id) {
                *state = None;
            }
        }
    })
    .await;
}
