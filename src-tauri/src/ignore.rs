//! User ignore list persisted as JSON under ProgramData/Remova.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IgnoreList {
    #[serde(default)]
    pub publishers: Vec<String>,
    #[serde(default)]
    pub names: Vec<String>,
    #[serde(default)]
    pub paths: Vec<String>,
}

/// Serializes read-modify-write so concurrent ignore edits cannot drop entries.
static FILE_LOCK: Mutex<()> = Mutex::new(());

fn ignore_path() -> PathBuf {
    #[cfg(test)]
    if let Some(path) = TEST_IGNORE_PATH.with(|path| path.borrow().clone()) {
        return path;
    }
    #[cfg(windows)]
    if let Some(pd) = crate::sysops::known_folder(&windows::Win32::UI::Shell::FOLDERID_ProgramData)
    {
        return pd.join("Remova").join("ignore.json");
    }
    let base = std::env::var("PROGRAMDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(r"C:\ProgramData"));
    base.join("Remova").join("ignore.json")
}

#[cfg(test)]
thread_local! {
    static TEST_IGNORE_PATH: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn with_test_ignore_path<T>(path: PathBuf, work: impl FnOnce() -> T) -> T {
    struct Reset(Option<PathBuf>);
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_IGNORE_PATH.with(|path| path.replace(self.0.take()));
        }
    }
    let _reset = Reset(TEST_IGNORE_PATH.with(|slot| slot.replace(Some(path))));
    work()
}

/// A visibility decision is valid only for the saved list that informed it.
/// Take this guard after expensive observations, through in-memory publication.
pub(crate) fn hold_scan_rules(
    expected: &IgnoreList,
) -> Result<std::sync::MutexGuard<'static, ()>, String> {
    let guard = FILE_LOCK.lock().map_err(|_| "inventory:rules")?;
    let actual = read_ignore_file(&ignore_path()).map_err(|_| "inventory:rules")?;
    if actual != *expected {
        return Err("inventory:rules".into());
    }
    Ok(guard)
}

pub fn load_checked() -> Result<IgnoreList, String> {
    let _g = FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    read_ignore_file(&ignore_path())
}

/// Keep the final visibility check and vendor launch in one transaction
/// with respect to edits. Call after registration and image verification.
pub(crate) fn hold_visible_app(
    app: &crate::apps::InstalledApp,
) -> Result<std::sync::MutexGuard<'static, ()>, String> {
    let guard = FILE_LOCK
        .lock()
        .map_err(|_| "inventory:rules".to_string())?;
    let rules = read_ignore_file(&ignore_path())?;
    require_visible_app(&rules, app)?;
    Ok(guard)
}

/// Only a policy already used for admission can authorize a subsequent write.
/// Keep the lock through the disposition (or registry/PATH mutation), never
/// across the full tree. A successful edit then precedes the next decision.
pub(crate) struct WriteRules {
    path: PathBuf,
    expected: IgnoreList,
    #[cfg(windows)]
    watch: std::cell::RefCell<Option<RuleWatch>>,
}

impl WriteRules {
    pub(crate) fn new(expected: IgnoreList) -> Self {
        Self {
            path: ignore_path(),
            expected,
            #[cfg(windows)]
            watch: std::cell::RefCell::new(None),
        }
    }

    pub(crate) fn hold(&self) -> Result<std::sync::MutexGuard<'static, ()>, &'static str> {
        let guard = FILE_LOCK.lock().map_err(|_| "inventory:rules")?;
        if !self.unchanged().unwrap_or(false) {
            return Err("inventory:rules");
        }
        Ok(guard)
    }

    #[cfg(not(windows))]
    fn unchanged(&self) -> Option<bool> {
        Some(read_ignore_file(&self.path).ok()? == self.expected)
    }

    #[cfg(windows)]
    fn unchanged(&self) -> Option<bool> {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE,
            FILE_SHARE_READ,
        };
        // Check access and identity even with a quiet watcher. An exclusive
        // open, an in-place writer or a replacement must never inherit consent.
        let mut slot = self.watch.borrow_mut();
        let file = match std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_DELETE.0)
            .open(&self.path)
        {
            Ok(file) => file,
            Err(error) => {
                slot.take();
                return Some(
                    error.kind() == std::io::ErrorKind::NotFound
                        && self.expected == IgnoreList::default(),
                );
            }
        };
        use std::os::windows::fs::MetadataExt;
        let metadata = file.metadata().ok()?;
        if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Some(false);
        }
        let identity = crate::fsutil::object_identity(&file)
            .ok()
            .map(|id| (id, metadata.last_write_time(), metadata.file_size()));
        if slot
            .as_ref()
            .is_some_and(|watch| Some(watch.identity) == identity && watch.quiet())
        {
            return Some(true);
        }
        slot.take();
        // Subscribe before parsing. A notification or unsupported watch
        // forces fresh evidence. Each atomic save also has a new file ID.
        let watch = identity.and_then(|id| RuleWatch::start(&self.path, id));
        if parse_rules(file).ok()? != self.expected {
            return Some(false);
        }
        if let Some(watch) = watch {
            if !watch.quiet() {
                // An unrelated file may share the directory. Re-read rather
                // than accepting the previous snapshot or rejecting the tree.
                return Some(read_ignore_file(&self.path).ok()? == self.expected);
            }
            *slot = Some(watch);
        }
        Some(true)
    }
}

#[cfg(windows)]
struct RuleWatch {
    handle: windows::Win32::Foundation::HANDLE,
    identity: ((u64, [u8; 16]), u64, u64),
}

#[cfg(windows)]
impl RuleWatch {
    fn start(path: &std::path::Path, identity: ((u64, [u8; 16]), u64, u64)) -> Option<Self> {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::{
            FindFirstChangeNotificationW, FILE_NOTIFY_CHANGE_ATTRIBUTES,
            FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
            FILE_NOTIFY_CHANGE_SECURITY, FILE_NOTIFY_CHANGE_SIZE,
        };
        let parent = path.parent()?;
        crate::fsutil::ensure_no_reparse_ancestors(path).ok()?;
        let name: Vec<u16> = parent.as_os_str().encode_wide().chain([0]).collect();
        let changes = FILE_NOTIFY_CHANGE_FILE_NAME
            | FILE_NOTIFY_CHANGE_LAST_WRITE
            | FILE_NOTIFY_CHANGE_SIZE
            | FILE_NOTIFY_CHANGE_SECURITY
            | FILE_NOTIFY_CHANGE_ATTRIBUTES;
        let handle = unsafe {
            FindFirstChangeNotificationW(windows::core::PCWSTR(name.as_ptr()), false, changes)
        }
        .ok()?;
        Some(Self { handle, identity })
    }

    fn quiet(&self) -> bool {
        use windows::Win32::{Foundation::WAIT_TIMEOUT, System::Threading::WaitForSingleObject};
        unsafe { WaitForSingleObject(self.handle, 0) == WAIT_TIMEOUT }
    }
}

#[cfg(windows)]
impl Drop for RuleWatch {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Storage::FileSystem::FindCloseChangeNotification(self.handle);
        }
    }
}

const IGNORE_LIMIT: usize = 8 * 1024 * 1024;

fn read_ignore_file(p: &std::path::Path) -> Result<IgnoreList, String> {
    let file = match std::fs::File::open(p) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(IgnoreList::default()),
        Err(e) => return Err(format!("exec:ignore_read_failed::{e}")),
    };
    parse_rules(file)
}

fn parse_rules(file: std::fs::File) -> Result<IgnoreList, String> {
    let bytes = crate::fsutil::read_record(file, IGNORE_LIMIT)
        .map_err(|e| format!("exec:ignore_read_failed::{e}"))?;
    #[cfg(test)]
    PARSES.set(PARSES.get() + 1);
    serde_json::from_slice(&bytes).map_err(|e| format!("exec:ignore_read_failed::{e}"))
}

pub fn save(list: &IgnoreList) -> Result<(), String> {
    let _g = FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    save_unlocked(list)
}

fn save_unlocked(list: &IgnoreList) -> Result<(), String> {
    write_ignore_file(&ignore_path(), list)
}

fn write_ignore_file(p: &std::path::Path, list: &IgnoreList) -> Result<(), String> {
    let s = serde_json::to_string_pretty(list).map_err(|e| e.to_string())?;
    crate::fsutil::check_record_size(s.len(), IGNORE_LIMIT).map_err(|e| e.to_string())?;
    crate::fsutil::ensure_no_reparse_ancestors(p).map_err(|e| e.to_string())?;
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    crate::fsutil::write_bytes_atomic(p, s.as_bytes()).map_err(|e| e.to_string())
}

/// Load → mutate → save under one lock (avoids lost updates).
fn update_with(f: impl FnOnce(&mut IgnoreList)) -> Result<IgnoreList, String> {
    update_file(&ignore_path(), f)
}

fn update_file(p: &std::path::Path, f: impl FnOnce(&mut IgnoreList)) -> Result<IgnoreList, String> {
    update_checked(p, |list| {
        f(list);
        Ok(())
    })
}

fn update_checked(
    p: &std::path::Path,
    f: impl FnOnce(&mut IgnoreList) -> Result<(), String>,
) -> Result<IgnoreList, String> {
    let _g = FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut l = read_ignore_file(p)?;
    f(&mut l)?;
    write_ignore_file(p, &l)?;
    Ok(l)
}

/// IPC hygiene : reject oversized or control-character names.
fn validate_rule_text(name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("empty name".into());
    }
    if name.len() > 256 {
        return Err("name too long".into());
    }
    if name.chars().any(|c| c.is_control()) {
        return Err("control characters not allowed".into());
    }
    Ok(())
}

pub fn add_publisher(name: &str) -> Result<IgnoreList, String> {
    let n = name.trim().to_string();
    validate_rule_text(&n)?;
    update_with(|l| {
        if !l.publishers.iter().any(|x| same_label(x, &n)) {
            l.publishers.push(n);
        }
    })
}

pub fn add_name(name: &str) -> Result<IgnoreList, String> {
    let n = name.trim().to_string();
    validate_rule_text(&n)?;
    if n.is_empty() {
        return Err("empty name".into());
    }
    update_with(|l| {
        if !l.names.iter().any(|x| same_label(x, &n)) {
            l.names.push(n);
        }
    })
}

/// Remove one publisher from the whitelist (undo ignore).
pub fn remove_publisher(name: &str) -> Result<IgnoreList, String> {
    let n = name.trim().to_string();
    if n.is_empty() {
        return Err("empty publisher".into());
    }
    update_with(|l| {
        l.publishers.retain(|x| !same_label(x, &n));
    })
}

/// Remove one app name from the whitelist (undo ignore).
pub fn remove_name(name: &str) -> Result<IgnoreList, String> {
    let n = name.trim().to_string();
    if n.is_empty() {
        return Err("empty name".into());
    }
    update_with(|l| {
        l.names.retain(|x| !same_label(x, &n));
    })
}

// Match the UI's Unicode lowercase comparison for every consumer,
// including rule creation, removal, persisted reminders and CSV export.
fn same_label(left: &str, right: &str) -> bool {
    left.trim().to_lowercase() == right.trim().to_lowercase()
}

pub fn is_publisher_ignored(list: &IgnoreList, publisher: &str) -> bool {
    let p = publisher.trim();
    // Unknown publisher must not be treated as ignored (would drop half the list).
    if p.is_empty() {
        return false;
    }
    list.publishers.iter().any(|x| same_label(x, p))
}

pub fn is_name_ignored(list: &IgnoreList, name: &str) -> bool {
    let n = name.trim();
    list.names.iter().any(|x| same_label(x, n))
}

pub fn remove_path(path: &str) -> Result<IgnoreList, String> {
    remove_path_from_file(&ignore_path(), path)
}

fn remove_path_from_file(file: &std::path::Path, path: &str) -> Result<IgnoreList, String> {
    if path.trim().is_empty() {
        return Err("empty path".into());
    }
    let prefix = normalize_rule_path(path);
    update_file(file, |list| {
        list.paths
            .retain(|saved| normalize_rule_path(saved) != prefix)
    })
}

fn normalize_rule_path(path: &str) -> String {
    crate::inventory::normalized(path)
}

/// Comparison keys only. Never replace the registered command, original rule
/// or path used for object identity and filesystem operations with a key.
fn comparison_key(raw: &str) -> String {
    let path = raw
        .trim()
        .trim_matches('"')
        .trim()
        .replace('/', "\\")
        .to_lowercase();
    let path = [r"\\?\", r"\??\", r"\\.\"]
        .into_iter()
        .find_map(|prefix| path.strip_prefix(prefix))
        .unwrap_or(&path);
    let unc = path.starts_with(r"\\") || path.starts_with(r"unc\");
    let path = path.strip_prefix(r"unc\").unwrap_or(path);
    let floor = if unc {
        2
    } else if path.as_bytes().get(1) == Some(&b':') {
        1
    } else {
        0
    };
    let mut parts = Vec::new();
    for part in path.split('\\') {
        match part {
            "" | "." => (),
            ".." if parts.len() > floor && parts.last() != Some(&"..") => {
                parts.pop();
            }
            ".." if floor > 0 => (),
            value => {
                let value = value.trim_end_matches([' ', '.']);
                if !value.is_empty() {
                    parts.push(value);
                }
            }
        }
    }
    let mut key = parts.join("\\");
    if unc && !key.is_empty() {
        key.insert_str(0, r"\\");
    }
    key
}

// A failed lookup cannot prove a short component names a different
// directory. Keep the lexical spelling as evidence in addition to a verified
// name, but do not treat an inaccessible alias as an unrelated application.
fn has_alias_candidate(key: &str) -> bool {
    key.as_bytes().get(1) == Some(&b':')
        && key.contains('~')
        && key.split('\\').any(crate::fsutil::possible_short_segment)
}

// For matching, retain the count of components below the last verified
// alias. A fully resolved key and a partial comparison have different uses.
fn alias_evidence(key: &str) -> (Option<String>, usize) {
    if !has_alias_candidate(key) {
        return (None, 0);
    }
    #[cfg(windows)]
    {
        match crate::fsutil::expand_short_prefix(std::path::Path::new(key)) {
            Some(expansion) => (
                Some(comparison_key(&expansion.spelling)),
                expansion.uncertain_tail,
            ),
            None => (None, usize::MAX),
        }
    }
    #[cfg(not(windows))]
    (None, 0)
}

/// For read-only comparisons only, never for execution or deletion.
pub(crate) fn try_location_key(raw: &str) -> Option<String> {
    let expanded = crate::regops::expand_env_string(raw);
    let key = comparison_key(&expanded);
    if key.is_empty() || key.contains('%') {
        return None;
    }
    let (expanded, uncertain_tail) = alias_evidence(&key);
    (uncertain_tail == 0).then(|| expanded.unwrap_or(key))
}

pub(crate) fn location_key(raw: &str) -> String {
    try_location_key(raw).unwrap_or_else(|| comparison_key(raw))
}

struct MatchKey {
    text: String,
    unknown_from: usize,
}

impl MatchKey {
    fn new(text: String, uncertain_tail: usize) -> Self {
        let unknown_from = if uncertain_tail == 0 {
            usize::MAX
        } else {
            text.split('\\').count().saturating_sub(uncertain_tail)
        };
        Self { text, unknown_from }
    }

    fn covers(&self, target: &Self) -> bool {
        if self.unknown_from == usize::MAX && target.unknown_from == usize::MAX {
            return target
                .text
                .strip_prefix(&self.text)
                .is_some_and(|tail| tail.is_empty() || tail.starts_with('\\'));
        }
        // Unknown aliases only widen their own segment, never a verified
        // ancestor, a literal child or the direction of protection.
        let mut below = target.text.split('\\');
        self.text.split('\\').enumerate().all(|(index, rule)| {
            below.next().is_some_and(|value| {
                rule == value
                    || (index >= self.unknown_from && crate::fsutil::possible_short_segment(rule))
                    || (index >= target.unknown_from
                        && crate::fsutil::possible_short_segment(value))
            })
        })
    }
}

fn match_keys(path: &str) -> impl Iterator<Item = MatchKey> {
    let expanded = path
        .matches('%')
        .nth(1)
        .is_some()
        .then(|| crate::regops::expand_env_string(path))
        .filter(|s| s != path);
    std::iter::once(comparison_key(path))
        .chain(expanded.map(|value| comparison_key(&value)))
        .flat_map(literal_keys)
}

fn literal_keys(text: String) -> impl Iterator<Item = MatchKey> {
    let (alias, tail) = alias_evidence(&text);
    let alternative = alias
        .filter(|value| value != &text)
        .map(|value| MatchKey::new(value, tail));
    [
        (!text.is_empty()).then(|| MatchKey::new(text, tail)),
        alternative,
    ]
    .into_iter()
    .flatten()
}

/// Already resolved file names are data on both sides. Retain Win32 and
/// alias equivalence, without interpreting either as a configured rule.
pub(crate) fn resolved_path_contains(parent: &str, child: &str) -> bool {
    literal_keys(comparison_key(parent))
        .any(|root| literal_keys(comparison_key(child)).any(|candidate| root.covers(&candidate)))
}

/// Registration evidence only. Do not substitute this for the recorded path
/// when opening files, dispatching an uninstaller or matching an approval.
pub(crate) struct InstallLocation {
    key: Option<MatchKey>,
    unresolved_variable: bool,
}

impl InstallLocation {
    pub(crate) fn new(raw: &str) -> Self {
        let expanded = crate::regops::expand_env_string(raw);
        let text = comparison_key(&expanded);
        let unresolved_variable = text.matches('%').nth(1).is_some();
        let (resolved, tail) = alias_evidence(&text);
        let key = (!text.is_empty()).then(|| MatchKey::new(resolved.unwrap_or(text), tail));
        Self {
            key,
            unresolved_variable,
        }
    }

    /// No location is not a claim on a directory. An ambiguous alias is
    /// grounds for waiting, not evidence of a successful removal or reinstall.
    pub(crate) fn overlaps(&self, other: &Self) -> Option<bool> {
        let (Some(left), Some(right)) = (&self.key, &other.key) else {
            return Some(false);
        };
        if self.unresolved_variable || other.unresolved_variable {
            // Compare any known ancestors before an unexpanded %VAR%.
            let known = |value: &MatchKey| {
                let prefix = value
                    .text
                    .split('\\')
                    .take_while(|part| !part.contains('%'))
                    .collect::<Vec<_>>()
                    .join("\\");
                MatchKey {
                    text: prefix,
                    unknown_from: value.unknown_from,
                }
            };
            let a = known(left);
            let b = known(right);
            return (!a.text.is_empty() && !b.text.is_empty() && !a.covers(&b) && !b.covers(&a))
                .then_some(false);
        }
        if !left.covers(right) && !right.covers(left) {
            return Some(false);
        }
        (left.unknown_from == usize::MAX && right.unknown_from == usize::MAX).then_some(true)
    }
}

/// A single read-only scan can visit thousands of files. Resolve configured
/// aliases once per observation. Never reuse this snapshot to authorize a write.
pub(crate) struct IgnoredPaths(Vec<MatchKey>);

impl IgnoredPaths {
    pub(crate) fn snapshot(list: &IgnoreList) -> Self {
        Self(
            list.paths
                .iter()
                .flat_map(|rule| match_keys(rule))
                .collect(),
        )
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn contains(&self, path: &str) -> bool {
        !self.is_empty()
            && match_keys(path).any(|key| self.0.iter().any(|prefix| prefix.covers(&key)))
    }
}

pub fn is_path_ignored(list: &IgnoreList, path: &str) -> bool {
    if list.paths.is_empty() || path.trim().is_empty() {
        return false;
    }
    match_keys(path).any(|key| {
        list.paths
            .iter()
            .flat_map(|rule| match_keys(rule))
            .any(|prefix| prefix.covers(&key))
    })
}

/// Apply ignore rules to an installed-app row ( backend enforcement).
pub fn is_app_ignored(
    list: &IgnoreList,
    name: &str,
    publisher: &str,
    install_location: &str,
) -> bool {
    is_name_ignored(list, name)
        || is_publisher_ignored(list, publisher)
        || (!install_location.trim().is_empty() && is_path_ignored(list, install_location))
}

pub(crate) fn require_visible_app(
    list: &IgnoreList,
    app: &crate::apps::InstalledApp,
) -> Result<(), String> {
    if is_app_ignored(list, &app.name, &app.publisher, &app.install_location) {
        return Err("app is ignored".into());
    }
    Ok(())
}

/// True when a leftover path should be dropped from scan/orphan output.
pub fn should_skip_leftover_path(list: &IgnoreList, path: &str) -> bool {
    is_path_ignored(list, path)
}

/// One proposed ignore rule with a human reason.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IgnoreSuggestion {
    /// "path" | "publisher"
    pub kind: String,
    pub value: String,
    pub reason: String,
}

const SHARED_ROOTS: &[&str] = &[
    // Package Cache is NOT a global ignore — too broad for all products.
    r"C:\Program Files\Common Files",
    r"C:\Program Files (x86)\Common Files",
    r"C:\Program Files\Microsoft Shared",
    r"C:\Program Files (x86)\Microsoft Shared",
    r"C:\Windows\Microsoft.NET",
    r"C:\Windows\assembly",
];

fn longest_root(path: &str) -> Option<&'static str> {
    let key = try_location_key(path)?;
    SHARED_ROOTS
        .iter()
        .copied()
        .filter(|root| {
            key.strip_prefix(&root.to_lowercase())
                .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with('\\'))
        })
        .max_by_key(|root| root.len())
}

/// Use the same policy for a preview and for a queued change under FILE_LOCK.
fn shared_suggestions(
    rules: &IgnoreList,
    publisher: &str,
    paths: &[String],
) -> Vec<IgnoreSuggestion> {
    if is_publisher_ignored(rules, publisher) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for path in paths {
        let Some(root) = longest_root(path) else {
            continue;
        };
        if !seen.contains(root) && !is_path_ignored(rules, path) && !is_path_ignored(rules, root) {
            seen.insert(root);
            out.push(IgnoreSuggestion {
                kind: "path".into(),
                value: root.to_string(),
                reason: "shared_root".into(),
            });
        }
    }
    let publisher = publisher.trim();
    if out.len() >= 2
        && validate_rule_text(publisher).is_ok()
        && !publisher.to_lowercase().contains("microsoft")
    {
        out.push(IgnoreSuggestion {
            kind: "publisher".into(),
            value: publisher.to_string(),
            reason: "publisher_shared_paths".into(),
        });
    }
    out
}

pub fn suggest_from_leftovers(
    publisher: &str,
    paths: &[String],
) -> Result<Vec<IgnoreSuggestion>, String> {
    Ok(shared_suggestions(&load_checked()?, publisher, paths))
}

pub fn apply_suggestions(
    items: &[IgnoreSuggestion],
    expected: Option<&IgnoreList>,
) -> Result<IgnoreList, String> {
    // Validate the entire raw batch before loading/mutating/persisting rules.
    // Trimming first would hide leading/trailing control characters.
    for it in items {
        validate_rule_text(&it.value)?;
        if !matches!(it.kind.as_str(), "path" | "publisher" | "name") {
            return Err("unsupported ignore rule kind".into());
        }
    }
    update_checked(&ignore_path(), |l| {
        if expected.is_some_and(|snapshot| snapshot != l) {
            return Err("ignore:changed".into());
        }
        // A publisher suggestion requires two distinct, still-new roots.
        // Never apply part of a stale batch or substitute another root.
        let roots: Vec<_> = items
            .iter()
            .filter(|it| it.kind == "path" && it.reason == "shared_root")
            .map(|it| it.value.clone())
            .collect();
        let publisher = items
            .iter()
            .find(|it| it.kind == "publisher" && it.reason == "publisher_shared_paths");
        if !roots.is_empty() || publisher.is_some() {
            let current =
                shared_suggestions(l, publisher.map_or("", |it| it.value.as_str()), &roots);
            if current.len() != items.len()
                || current
                    .iter()
                    .zip(items)
                    .any(|(a, b)| a.kind != b.kind || a.value != b.value || a.reason != b.reason)
            {
                return Err("ignore:changed".into());
            }
        }
        for it in items {
            match it.kind.as_str() {
                "path" => {
                    let p = it.value.trim().replace('/', "\\");
                    if !p.is_empty() && !l.paths.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                        l.paths.push(p);
                    }
                }
                "publisher" => {
                    let p = it.value.trim();
                    if !p.is_empty() && !l.publishers.iter().any(|x| same_label(x, p)) {
                        l.publishers.push(p.to_string());
                    }
                }
                "name" => {
                    let n = it.value.trim();
                    if !n.is_empty() && !l.names.iter().any(|x| same_label(x, n)) {
                        l.names.push(n.to_string());
                    }
                }
                _ => {}
            }
        }
        Ok(())
    })
}

#[cfg(test)]
thread_local! { pub(crate) static PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    #[test]
    fn write_review_amortizes_parsing_without_accepting_stale_rules() {
        let tmp = crate::test_support::TempDir::new("rules-snapshot");
        let path = tmp.join("ignore.json");
        super::with_test_ignore_path(path.clone(), || {
            let empty = super::WriteRules::new(Default::default());
            drop(empty.hold().unwrap());
            let mut rules = super::IgnoreList {
                names: vec!["first".into()],
                ..Default::default()
            };
            rules
                .names
                .extend((0..1600).map(|i| format!("rule-{i:05}-{}", "x".repeat(68))));
            super::save(&rules).unwrap();
            assert!(empty.hold().is_err());
            let review = super::WriteRules::new(rules.clone());
            super::PARSES.set(0);
            let started = std::time::Instant::now();
            for _ in 0..2001 {
                drop(review.hold().unwrap());
            }
            let parsed = super::PARSES.get();
            eprintln!(
                "2001 checks, {parsed} parses, {:?} elapsed",
                started.elapsed()
            );
            assert!(parsed <= 2, "{parsed} complete parses");
            use std::os::windows::fs::OpenOptionsExt;
            let writer = std::fs::OpenOptions::new()
                .write(true)
                .share_mode(0)
                .open(&path)
                .unwrap();
            assert!(review.hold().is_err());
            drop(writer);
            drop(review.hold().unwrap());
            let old = std::fs::read_to_string(&path).unwrap();
            let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
            std::fs::write(&path, old.replace("first", "other")).unwrap();
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(modified)
                .unwrap();
            assert!(review.hold().is_err());
            super::save(&rules).unwrap();
            drop(review.hold().unwrap());
            std::fs::write(&path, b"{").unwrap();
            assert!(review.hold().is_err());
            super::save(&rules).unwrap();
            drop(review.hold().unwrap());
            super::add_name("added").unwrap();
            assert!(review.hold().is_err());
        });
    }
    #[test]
    fn ignore_record_budget_checks_both_read_and_write_transactions() {
        let root = crate::test_support::TempDir::new("bounded-ignore");
        let path = root.join("ignore.json");
        let limit = 8 * 1024 * 1024;
        super::with_test_ignore_path(path.clone(), || {
            assert_eq!(super::load_checked().unwrap(), super::IgnoreList::default());
            let mut raw = br#"{"names":["keep"]}"#.to_vec();
            raw.resize(limit, b' ');
            std::fs::write(&path, &raw).unwrap();
            assert_eq!(super::load_checked().unwrap().names, ["keep"]);
            assert!(super::save(&super::IgnoreList {
                names: vec!["x".repeat(limit)],
                ..Default::default()
            })
            .is_err());
            assert_eq!(std::fs::read(&path).unwrap(), raw);
            raw.push(b' ');
            std::fs::write(&path, &raw).unwrap();
            assert!(super::load_checked().is_err());
            assert!(super::add_name("another").is_err());
            assert_eq!(std::fs::read(&path).unwrap(), raw);
        });
    }

    #[test]
    fn checked_ignore_updates_preserve_corrupt_original_bytes() {
        let p = std::env::temp_dir().join(format!(
            "remova-ignore-read-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        assert!(super::read_ignore_file(&p).unwrap().names.is_empty());
        std::fs::write(&p, b"{ damaged ignore list").unwrap();
        assert!(super::update_file(&p, |_| panic!("must not mutate unreadable rules")).is_err());
        assert_eq!(std::fs::read(&p).unwrap(), b"{ damaged ignore list");
        std::fs::remove_file(&p).unwrap();
        std::fs::create_dir(&p).unwrap();
        assert!(super::read_ignore_file(&p).is_err());
        std::fs::remove_dir(p).unwrap();
    }
    use super::*;

    #[cfg(windows)]
    #[test]
    fn ignore_write_preserves_preexisting_hard_link() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir =
            std::env::temp_dir().join(format!("remova-r23-ignore-write-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ignore.json");
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        let sentinel = dir.join("sentinel");
        std::fs::write(&sentinel, "old partial").unwrap();
        std::fs::hard_link(&sentinel, &tmp).unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0x1 | 0x4)
            .open(&tmp)
            .unwrap();
        write_ignore_file(&path, &IgnoreList::default()).unwrap();
        assert_eq!(std::fs::read_to_string(&sentinel).unwrap(), "old partial");
        assert!(tmp.exists());
        assert!(path.exists());
        drop(held);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn apply_suggestions_rejects_whole_invalid_batch_before_io() {
        for value in [
            "\nVendor".to_string(),
            "Vendor\u{0000}".to_string(),
            "x".repeat(257),
            " ".to_string(),
        ] {
            let items = [
                IgnoreSuggestion {
                    kind: "publisher".into(),
                    value: "Good Vendor".into(),
                    reason: String::new(),
                },
                IgnoreSuggestion {
                    kind: "path".into(),
                    value,
                    reason: String::new(),
                },
            ];
            assert!(apply_suggestions(&items, None).is_err());
        }
        assert!(apply_suggestions(
            &[IgnoreSuggestion {
                kind: "other".into(),
                value: "Vendor".into(),
                reason: String::new()
            }],
            None
        )
        .is_err());
    }

    #[test]
    fn ignore_match_helpers() {
        let mut l = IgnoreList::default();
        l.publishers.push("Microsoft Corporation".into());
        l.names.push("OneDrive".into());
        l.paths.push(r"C:\Program Files\Common Files".into());
        assert!(is_publisher_ignored(&l, "microsoft corporation"));
        assert!(is_name_ignored(&l, "onedrive"));
        assert!(is_path_ignored(&l, r"C:\Program Files\Common Files\foo"));
        assert!(!is_publisher_ignored(&l, "")); // empty publisher is not ignored
        assert!(is_app_ignored(&l, "OneDrive", "Contoso", r"C:\other"));
        assert!(is_app_ignored(
            &l,
            "Foo",
            "Microsoft Corporation",
            r"C:\other"
        ));
        assert!(is_app_ignored(
            &l,
            "Foo",
            "Acme",
            r"C:\Program Files\Common Files\bar"
        ));
        assert!(!is_app_ignored(
            &l,
            "7-Zip",
            "Igor",
            r"C:\Program Files\7-Zip"
        ));
        assert!(should_skip_leftover_path(
            &l,
            r"C:\Program Files\Common Files\Vendor\bin"
        ));
        assert!(!should_skip_leftover_path(&l, r"C:\Program Files\MyApp"));
        assert!(!is_name_ignored(&l, "7-Zip"));
    }

    #[test]
    fn shared_suggestions_require_whole_components_and_distinct_roots() {
        let tmp = crate::test_support::TempDir::new("ignore-segments");
        with_test_ignore_path(tmp.join("ignore.json"), || {
            for path in [
                r"C:\Program Files\Microsoft Shared Plus\Acme",
                r"C:\Program Files\Common Files Plus\Microsoft Shared\Demo",
                r"C:\Windows\Microsoft.NET2",
                r"C:\Windows\assembly\..\assembly-copy",
            ] {
                assert!(
                    suggest_from_leftovers("Vendor", &[path.into()])
                        .unwrap()
                        .is_empty(),
                    "{path}"
                );
                // A real, independent root cannot mask a false match by deduplication.
                for root in SHARED_ROOTS {
                    let suggestions =
                        suggest_from_leftovers("Vendor", &[path.into(), (*root).into()]).unwrap();
                    assert_eq!(suggestions.len(), 1, "{path} + {root}: {suggestions:?}");
                    assert_eq!(suggestions[0].value, *root);
                }
            }
            let paths = [
                r#""C:/PROGRAM files/Microsoft Shared/.""#.into(),
                r"C:\Program Files\Microsoft Shared\".into(),
                r"C:\Program Files\Microsoft Shared\One\..\Two".into(),
                r"\\?\C:\Windows\assembly\A".into(),
            ];
            let suggestions = suggest_from_leftovers("Vendor", &paths).unwrap();
            assert_eq!(
                suggestions.iter().map(|s| &*s.value).collect::<Vec<_>>(),
                [SHARED_ROOTS[2], SHARED_ROOTS[5], "Vendor"]
            );
            assert_eq!(
                suggest_from_leftovers("Microsoft", &paths).unwrap().len(),
                2
            );
        });
    }

    #[test]
    fn shared_suggestions_recheck_publisher_support_at_save() {
        let tmp = crate::test_support::TempDir::new("ignore-support");
        let file = tmp.join("ignore.json");
        with_test_ignore_path(file.clone(), || {
            let paths = [SHARED_ROOTS[2].to_owned(), SHARED_ROOTS[5].to_owned()];
            let pending = suggest_from_leftovers("Vendor", &paths).unwrap();
            assert_eq!(pending.len(), 3);
            let first = apply_suggestions(&pending[..1], None).unwrap();
            let before = std::fs::read(&file).unwrap();
            assert!(apply_suggestions(&pending, None).is_err());
            assert_eq!(std::fs::read(&file).unwrap(), before);
            assert_eq!(load_checked().unwrap(), first);
            let current = suggest_from_leftovers("Vendor", &paths).unwrap();
            assert_eq!(current.len(), 1);
            assert_eq!(current[0].value, paths[1]);
            save(&IgnoreList::default()).unwrap();
            let mut duplicate = pending.clone();
            duplicate[1] = duplicate[0].clone();
            assert!(apply_suggestions(&duplicate, None).is_err());
            assert_eq!(load_checked().unwrap(), IgnoreList::default());
            let expected = load_checked().unwrap();
            add_name("Just hidden").unwrap();
            assert!(apply_suggestions(&pending, Some(&expected)).is_err());
            assert_eq!(load_checked().unwrap().names, ["Just hidden"]);
            assert!(load_checked().unwrap().paths.is_empty());
            let current = load_checked().unwrap();
            let saved = apply_suggestions(&pending, Some(&current)).unwrap();
            assert_eq!(saved.paths, paths);
            assert_eq!(saved.publishers, ["Vendor"]);
            assert_eq!(load_checked().unwrap(), saved);
            assert!(suggest_from_leftovers("Vendor", &paths).unwrap().is_empty());
        });
    }

    #[test]
    fn suggest_shared_roots() {
        let paths = vec![
            r"C:\ProgramData\Package Cache\{abc}\vc_redist.exe".to_string(),
            r"C:\Program Files\Common Files\Acme\lib.dll".to_string(),
        ];
        let s = shared_suggestions(&IgnoreList::default(), "Acme Corp", &paths);
        // Package Cache must NOT become a global ignore suggestion.
        assert!(!s
            .iter()
            .any(|x| x.kind == "path" && x.value.contains("Package Cache")));
        assert!(s
            .iter()
            .any(|x| x.kind == "path" && x.value.contains("Common Files")));
    }

    #[test]
    fn apply_suggestions_persists_paths() {
        let tmp = crate::test_support::TempDir::new("ignore-apply");
        let p = tmp.path().join("ignore.json");
        assert!(super::read_ignore_file(&p).unwrap().paths.is_empty());
        let updated = super::update_file(&p, |l| {
            l.paths.push(r"C:\ProgramData\Package Cache".into());
        })
        .unwrap();
        assert!(is_path_ignored(&updated, r"C:\ProgramData\Package Cache\x"));
        // Persisted to disk and readable back with the new rule.
        let reloaded = super::read_ignore_file(&p).unwrap();
        assert_eq!(
            reloaded.paths,
            vec![r"C:\ProgramData\Package Cache".to_string()]
        );
        // Applying the same suggestion twice stays idempotent.
        let again = super::update_file(&p, |l| {
            if !l.paths.iter().any(|x| x == r"C:\ProgramData\Package Cache") {
                l.paths.push(r"C:\ProgramData\Package Cache".into());
            }
        })
        .unwrap();
        assert_eq!(again.paths.len(), 1);
    }

    #[test]
    fn cancelled_analysis_skips_rule_reads_without_replacing_the_previous_scope() {
        let _guard = crate::scan_allow::test_lock();
        let tmp = crate::test_support::TempDir::new("cancel-rule-check");
        with_test_ignore_path(tmp.join("rules.json"), || {
            let rules = IgnoreList::default();
            save(&rules).unwrap();
            for key in ["cancelled-app", "review:44444"] {
                let publish = || crate::scan_allow::remember_checked(key, None, &mut [], &rules);
                let before = PARSES.get();
                let revision = publish().unwrap().unwrap();
                let after_normal = PARSES.get();
                assert!(after_normal > before);
                let id = crate::scan_task::begin().unwrap();
                let result = crate::scan_task::run(id, || {
                    assert!(crate::scan_task::cancel(id).unwrap());
                    assert!(crate::scan_task::cancelled());
                    let _ = publish();
                });
                assert_eq!(result.unwrap_err(), "scan:cancelled");
                assert!(crate::scan_task::progress(id).is_none());
                assert_eq!(crate::scan_allow::app_revision(key), Some(revision));
                eprintln!(
                    "normal={} cancelled={}",
                    after_normal - before,
                    PARSES.get() - after_normal
                );
                assert_eq!(
                    PARSES.get(),
                    after_normal,
                    "cancelled scans must not acquire and parse the rules"
                );
            }
        });
    }

    #[test]
    fn scan_reads_see_edits_and_reject_errors_immediately() {
        let tmp = crate::test_support::TempDir::new("ignore-cache");
        let file = tmp.join("ignore.json");
        with_test_ignore_path(file.clone(), || {
            let old = load_checked().unwrap();
            add_name("FreshlyIgnored").unwrap();
            assert!(hold_scan_rules(&old).is_err());
            let fresh = load_checked().unwrap();
            assert_eq!(fresh.names, ["FreshlyIgnored"]);
            drop(hold_scan_rules(&fresh).unwrap());
            std::fs::write(file, b"{").unwrap();
            assert!(load_checked().is_err());
            assert!(hold_scan_rules(&fresh).is_err());
        });
    }

    #[cfg(windows)]
    #[test]
    fn missing_short_suffix_preserves_verified_ancestors_in_both_directions() {
        let root = crate::test_support::TempDir::new("visibility-ancestors");
        let matches = |rule: &std::path::Path, subject: &std::path::Path| {
            let list = IgnoreList {
                paths: vec![rule.to_string_lossy().into_owned()],
                ..Default::default()
            };
            is_path_ignored(&list, &subject.to_string_lossy())
        };
        // Always exercise an existing, short-looking literal, even on a
        // volume which does not generate alternative directory names.
        for name in ["Vendor Tool", "VEND~X"] {
            let first = root.join(name);
            std::fs::create_dir(&first).unwrap();
            let second = first.join("Package Files");
            std::fs::create_dir(&second).unwrap();
            let alternate = |dir: &std::path::Path| {
                crate::fsutil::short_path_form(dir)
                    .map(std::path::PathBuf::from)
                    .unwrap_or_else(|| dir.to_owned())
            };
            let alias = alternate(&first);
            let child_alias = alternate(&second);
            eprintln!(
                "different first and second spellings: {} {}",
                first != alias,
                second != child_alias
            );
            for (known, short, sibling) in [
                (&first, alias, root.join("Common Files")),
                (&second, child_alias, first.join("Other")),
            ] {
                let missing = short.join("GONE~1");
                assert!(super::try_location_key(&missing.to_string_lossy()).is_none());
                assert!(matches(known, &missing));
                assert!(matches(&known.join("Gone Name"), &missing));
                assert!(matches(&missing, &known.join("Gone Name")));
                assert!(!matches(&missing, known));
                assert!(!matches(&sibling, &missing));
                assert!(!matches(&sibling.join("Gone Name"), &missing));
                assert!(!matches(&missing, &sibling.join("Gone Name")));
                assert!(!matches(&missing.join("A"), &known.join(r"Gone Name\B")));
                assert!(matches(&known.join(r"Gone Name\A"), &missing.join("A")));
                assert!(!matches(&sibling, &short.join(r"not-present\GONE~1")));
            }
        }
    }

    #[test]
    fn tilde_long_names_are_not_unknown_aliases() {
        let root = crate::test_support::TempDir::new("tilde-visibility");
        let protected = root.join("Common Files").display().to_string();
        let ignored = |prefix: &str, target: &str| {
            is_path_ignored(
                &IgnoreList {
                    paths: vec![prefix.into()],
                    ..Default::default()
                },
                target,
            )
        };
        for leaf in [
            "Vendor~PreviewBuild",
            "VeryLong~1",
            "A~1.testing",
            "Long ~name",
        ] {
            let other = root.join(leaf).display().to_string();
            assert!(!ignored(&protected, &other), "{leaf}");
            assert!(!ignored(&other, &protected), "{leaf}");
            assert!(ignored(&other, &format!(r"{other}\Tool")));
        }
        let short = root.join("COMMON~1").display().to_string();
        assert!(ignored(&protected, &short));
        assert!(ignored(&short, &protected));
        let literal = root.join("Vendor~PreviewBuild");
        std::fs::create_dir(&literal).unwrap();
        let mixed = literal.join("COMMON~1");
        assert!(!ignored(&protected, &mixed.display().to_string()));
        assert!(ignored(
            &literal.join("Common Files").display().to_string(),
            &mixed.display().to_string()
        ));
    }

    #[test]
    fn uncertain_short_prefix_never_proves_an_unrelated_installation() {
        let rules = |path: &str| IgnoreList {
            paths: vec![path.into()],
            ..Default::default()
        };
        let long = r"C:\UncreatedVisibilityFixture\Shared Components";
        let short = r"C:\UncreatedVisibilityFixture\SHARED~1";
        assert!(is_path_ignored(&rules(long), &format!(r"{short}\Tool")));
        assert!(is_path_ignored(&rules(short), long));
        assert!(!is_path_ignored(
            &rules(short),
            r"C:\Other\Shared Components"
        ));
        assert!(!is_path_ignored(
            &rules(short),
            r"D:\UncreatedVisibilityFixture\Shared Components"
        ));
        assert!(!is_path_ignored(&rules(&format!(r"{short}\Tool")), long));
        assert!(is_path_ignored(
            &rules(long),
            r"C:\UncreatedVisibilityFixture\Shared Components.\Tool"
        ));
    }

    #[test]
    fn equivalent_local_spellings_never_unhide_an_installation() {
        let list = IgnoreList {
            paths: vec![r"C:\Program Files\Common Files".into()],
            ..Default::default()
        };
        for raw in [
            r#""c:\PROGRAM FILES\Common Files\Tool\ ""#,
            r"C:/Program Files//Common Files/Tool",
            r"C:\Program Files\Other\..\Common Files\Tool",
            r"\\?\C:\Program Files\Common Files\Tool",
            r"C:\Program Files\.\Common Files\Tool",
        ] {
            assert!(is_app_ignored(&list, "", "", raw), "{raw}");
        }
        assert!(!is_app_ignored(
            &list,
            "",
            "",
            r"C:\Program Files\Common FilesOld"
        ));
    }

    #[test]
    fn path_ignore_requires_segment_boundary() {
        // `C:\Foo` must not swallow `C:\Foobar`.
        let mut l = IgnoreList::default();
        l.paths.push(r"C:\Program Files\Vendor".into());
        assert!(is_path_ignored(&l, r"C:\Program Files\Vendor"));
        assert!(is_path_ignored(&l, r"C:\Program Files\Vendor\bin\tool.exe"));
        assert!(!is_path_ignored(&l, r"C:\Program Files\VendorExtra\bin"));
        assert!(!is_path_ignored(&l, r"C:\Program Files\Vendor2"));
    }

    #[test]
    fn removing_a_path_preserves_the_other_persisted_rules() {
        let root = crate::test_support::TempDir::new("remova-ignore-remove");
        let file = root.join("ignore.json");
        let before = IgnoreList {
            publishers: vec!["Fixture publisher".into()],
            names: vec![],
            paths: vec![r"C:\Shared".into(), r"C:\Shared\Keep".into()],
        };
        write_ignore_file(&file, &before).unwrap();
        remove_path_from_file(&file, "c:/shared").unwrap();
        let reloaded = read_ignore_file(&file).unwrap();
        assert_eq!(reloaded.publishers, before.publishers);
        assert!(!is_path_ignored(&reloaded, r"C:\Shared\app.exe"));
        assert!(is_path_ignored(&reloaded, r"C:\Shared\Keep\app.exe"));
    }
}
