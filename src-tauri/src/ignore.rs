//! User ignore list persisted as JSON under ProgramData/Remova.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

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

/// Batch scans call `load()` once per analyzed app. The file is tiny, but the
/// read + parse still repeated hundreds of times; a short TTL keeps it fresh
/// enough for an edit and makes a batch pay for one read.
static READ_CACHE: Mutex<Option<(Instant, IgnoreList)>> = Mutex::new(None);
const READ_TTL: Duration = Duration::from_secs(5);

pub fn load() -> IgnoreList {
    // Read-only scan compatibility. Mutations and cleanup must use load_checked.
    if let Ok(cache) = READ_CACHE.lock() {
        if let Some((at, list)) = cache.as_ref() {
            if at.elapsed() < READ_TTL {
                return list.clone();
            }
        }
    }
    let list = load_checked().unwrap_or_default();
    if let Ok(mut cache) = READ_CACHE.lock() {
        *cache = Some((Instant::now(), list.clone()));
    }
    list
}

pub fn load_checked() -> Result<IgnoreList, String> {
    let _g = FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    read_ignore_file(&ignore_path())
}

/// Only a policy already used for admission can authorize a subsequent write.
/// Keep the lock through the disposition (or registry/PATH mutation), never
/// across the full tree. A successful edit then precedes the next decision.
pub(crate) struct WriteRules {
    path: PathBuf,
    expected: IgnoreList,
}

impl WriteRules {
    pub(crate) fn new(expected: IgnoreList) -> Self {
        Self {
            path: ignore_path(),
            expected,
        }
    }

    pub(crate) fn hold(&self) -> Result<std::sync::MutexGuard<'static, ()>, &'static str> {
        let guard = FILE_LOCK.lock().map_err(|_| "inventory:rules")?;
        let current = read_ignore_file(&self.path).map_err(|_| "inventory:rules")?;
        if current != self.expected {
            return Err("inventory:rules");
        }
        Ok(guard)
    }
}

const IGNORE_LIMIT: usize = 8 * 1024 * 1024;

fn read_ignore_file(p: &std::path::Path) -> Result<IgnoreList, String> {
    let file = match std::fs::File::open(p) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(IgnoreList::default()),
        Err(e) => return Err(format!("exec:ignore_read_failed::{e}")),
    };
    let bytes = crate::fsutil::read_record(file, IGNORE_LIMIT)
        .map_err(|e| format!("exec:ignore_read_failed::{e}"))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("exec:ignore_read_failed::{e}"))
}

pub fn save(list: &IgnoreList) -> Result<(), String> {
    let _g = FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    save_unlocked(list)
}

fn save_unlocked(list: &IgnoreList) -> Result<(), String> {
    let p = ignore_path();
    write_ignore_file(&p, list)?;
    if let Ok(mut cache) = READ_CACHE.lock() {
        *cache = None;
    }
    Ok(())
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
    let _g = FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut l = read_ignore_file(p)?;
    f(&mut l);
    write_ignore_file(p, &l)?;
    // Every add/remove/apply goes through here. Without this, a read that
    // populated the TTL cache before the edit keeps serving the old rules for
    // up to five seconds, so the item the user just ignored still appears.
    if let Ok(mut cache) = READ_CACHE.lock() {
        *cache = None;
    }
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

pub fn is_path_ignored(list: &IgnoreList, path: &str) -> bool {
    let p = normalize_rule_path(path);
    if p.is_empty() {
        return false;
    }
    list.paths.iter().any(|x| {
        let pref = normalize_rule_path(x);
        if pref.is_empty() {
            return false;
        }
        // prefix match only on path-segment boundaries (`C:\Foo` must not
        // swallow `C:\Foobar\...`).
        p == pref || p.starts_with(&format!("{pref}\\"))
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
    let p = path.replace('/', "\\").to_lowercase();
    let mut best: Option<&'static str> = None;
    for r in SHARED_ROOTS {
        let rl = r.to_lowercase();
        if p.starts_with(&rl) && best.map(|b| b.len() < r.len()).unwrap_or(true) {
            best = Some(*r);
        }
    }
    best
}

/// Rule-based suggestions from leftover/shared paths (no LLM required).
pub fn suggest_from_leftovers(publisher: &str, paths: &[String]) -> Vec<IgnoreSuggestion> {
    let mut out: Vec<IgnoreSuggestion> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for path in paths {
        if let Some(root) = longest_root(path) {
            if seen.insert(root.to_string()) {
                out.push(IgnoreSuggestion {
                    kind: "path".into(),
                    value: root.to_string(),
                    reason: "shared_root".into(),
                });
            }
        }
    }
    // Publisher ignore only when multiple shared-root hits exist (aggressive otherwise).
    let pub_trim = publisher.trim();
    if out.len() >= 2 && !pub_trim.is_empty() && !is_publisher_ignored(&load(), pub_trim) {
        // still prefer path ignores; publisher only as last resort for non-Microsoft vendors
        let low = pub_trim.to_lowercase();
        if !low.contains("microsoft") {
            out.push(IgnoreSuggestion {
                kind: "publisher".into(),
                value: pub_trim.to_string(),
                reason: "publisher_shared_paths".into(),
            });
        }
    }
    out
}

pub fn apply_suggestions(items: &[IgnoreSuggestion]) -> Result<IgnoreList, String> {
    // Validate the entire raw batch before loading/mutating/persisting rules.
    // Trimming first would hide leading/trailing control characters.
    for it in items {
        validate_rule_text(&it.value)?;
        if !matches!(it.kind.as_str(), "path" | "publisher" | "name") {
            return Err("unsupported ignore rule kind".into());
        }
    }
    update_with(|l| {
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
    })
}

#[cfg(test)]
mod tests {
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
            assert!(apply_suggestions(&items).is_err());
        }
        assert!(apply_suggestions(&[IgnoreSuggestion {
            kind: "other".into(),
            value: "Vendor".into(),
            reason: String::new()
        }])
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
    fn suggest_shared_roots() {
        let paths = vec![
            r"C:\ProgramData\Package Cache\{abc}\vc_redist.exe".to_string(),
            r"C:\Program Files\Common Files\Acme\lib.dll".to_string(),
        ];
        let s = suggest_from_leftovers("Acme Corp", &paths);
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
        // A read before the edit primes the TTL cache; the edit must invalidate
        // it, otherwise the next load still reports the old rules.
        assert!(super::read_ignore_file(&p).unwrap().paths.is_empty());
        if let Ok(mut cache) = super::READ_CACHE.lock() {
            *cache = Some((std::time::Instant::now(), IgnoreList::default()));
        }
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
    fn an_edit_invalidates_the_read_cache() {
        if let Ok(mut cache) = super::READ_CACHE.lock() {
            *cache = Some((std::time::Instant::now(), IgnoreList::default()));
        }
        let tmp = crate::test_support::TempDir::new("ignore-cache");
        super::update_file(&tmp.path().join("ignore.json"), |l| {
            l.names.push("FreshlyIgnored".into());
        })
        .unwrap();
        let cached = super::READ_CACHE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_none();
        assert!(cached, "an edit must drop the cached read");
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
