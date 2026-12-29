//! Bound discovery itself, before the recursive size and cleanup budgets.
//! A stopped discovery cannot return a partial authorization.
use super::*;
use crate::scan_task::{cancelled, checkpoint};
use std::collections::BTreeMap;

type Root = (ToolDomain, PathBuf, &'static str, RuleMode);
const LIMIT: &str = "cache_discovery_truncated";
const VISITS: usize = TOOL_CACHE_ENTRY_BUDGET;

fn gap(degraded: &mut Vec<String>) {
    if !degraded.iter().any(|s| s == LIMIT) {
        degraded.push(LIMIT.into());
    }
}

#[cfg(test)]
mod probe {
    use std::cell::Cell;
    thread_local! {
        pub(super) static STOP:Cell<Option<(u32,usize)>>=const {Cell::new(None)};
        pub(super) static COUNTS:Cell<[usize;5]>=const{Cell::new([0;5])};
    }
    pub(super) fn note(i: usize, n: usize) {
        let mut counts = COUNTS.get();
        if i == 4 {
            counts[i] = counts[i].max(n);
        } else {
            counts[i] += 1;
        }
        COUNTS.set(counts);
        if let Some((id, limit)) = STOP.get() {
            if i == 2 && counts[2] == limit {
                STOP.set(None);
                assert!(crate::scan_task::cancel(id).unwrap());
            }
        }
    }
}

fn directory(path: &Path, degraded: &mut Vec<String>) -> bool {
    if cancelled() {
        return false;
    }
    let metadata = std::fs::symlink_metadata(path);
    #[cfg(test)]
    probe::note(2, 0);
    match metadata {
        Ok(meta) => meta.is_dir() && !crate::fsutil::is_reparse_metadata(&meta),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => {
            gap(degraded);
            false
        }
    }
}

fn discover(base: &Path, editor: bool, degraded: &mut Vec<String>, budget: usize) -> Vec<Root> {
    if !checkpoint("files", 0) {
        return vec![];
    }
    #[cfg(test)]
    probe::note(0, 0);
    let mut entries = match std::fs::read_dir(base) {
        Ok(rd) => rd,
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                degraded.push(crate::scanner::unreadable_root_code(base));
            }
            return vec![];
        }
    };
    // At most one extra entry is read to distinguish a complete root at
    // the limit from an incomplete one. Never sort or retain the full input.
    let mut best = BTreeMap::new();
    for n in 0..=budget {
        if !checkpoint("files", best.len()) {
            return vec![];
        }
        let Some(next) = entries.next() else { break };
        #[cfg(test)]
        probe::note(1, 0);
        if n == budget {
            gap(degraded);
            break;
        }
        let entry = match next {
            Ok(entry) => entry,
            Err(_) => {
                degraded.push(crate::scanner::unreadable_root_code(base));
                break;
            }
        };
        if !editor {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if name != "Default"
                && !name
                    .strip_prefix("Profile ")
                    .is_some_and(|v| !v.is_empty() && v.bytes().all(|c| c.is_ascii_digit()))
            {
                continue;
            }
        }
        if cancelled() {
            return vec![];
        }
        let Ok(meta) = entry.metadata() else {
            gap(degraded);
            continue;
        };
        if !meta.is_dir() || crate::fsutil::is_reparse_metadata(&meta) {
            continue;
        }
        let dir = entry.path();
        let mut keep = |path: PathBuf, label: &'static str, degraded: &mut Vec<String>| {
            let key = path.to_string_lossy().to_lowercase();
            if best.contains_key(&key) {
                return;
            }
            if best.len() == SPECIALTY_RESULT_CAP {
                gap(degraded);
                if best.last_key_value().is_some_and(|(last, _)| last <= &key) {
                    return;
                }
                best.pop_last();
            }
            best.entry(key)
                .or_insert((ToolDomain::Browser, path, label, RuleMode::Delete));
            #[cfg(test)]
            probe::note(4, best.len());
        };
        if editor {
            let cache = dir.join("Cache");
            let data = dir.join("CachedData");
            if directory(&cache, degraded) && directory(&data, degraded) && !cancelled() {
                keep(cache, "editor-cache", degraded);
                keep(data, "editor-cached-data", degraded);
            }
        } else {
            for leaf in CHROMIUM_PROFILE_CACHES {
                if cancelled() {
                    return vec![];
                }
                let path = dir.join(leaf);
                if directory(&path, degraded) {
                    keep(path, "browser-cache", degraded);
                }
            }
        }
    }
    if cancelled() {
        return vec![];
    }
    best.into_values().collect()
}

/// Editor forks are identified by the two adjacent cache directories.
pub(super) fn vscode_family_caches(base: &Path, degraded: &mut Vec<String>) -> Vec<Root> {
    discover(base, true, degraded, VISITS)
}

// Preserve the original order when everything fits. Otherwise share
// the available rows between independent sources before the final sort.
fn merge(groups: Vec<Vec<Root>>, limit: usize, degraded: &mut Vec<String>) -> Vec<Root> {
    if cancelled() {
        return vec![];
    }
    let total = groups.iter().map(Vec::len).sum::<usize>();
    if total > limit {
        gap(degraded);
    }
    let limit = total.min(limit);
    let mut sources = groups.into_iter().map(Vec::into_iter).collect::<Vec<_>>();
    let mut rows = Vec::with_capacity(limit);
    while rows.len() < limit {
        if cancelled() {
            return vec![];
        }
        for src in &mut sources {
            if let Some(next) = src.next() {
                rows.push(next);
            }
            if rows.len() == limit {
                break;
            }
        }
    }
    rows
}

pub(super) fn chromium_profile_caches(local: &Path, degraded: &mut Vec<String>) -> Vec<Root> {
    let mut groups = Vec::new();
    for segments in CHROMIUM_USER_DATA_ROOTS {
        if cancelled() {
            return vec![];
        }
        let root = segments
            .iter()
            .fold(local.to_owned(), |p, part| p.join(part));
        groups.push(discover(&root, false, degraded, VISITS));
    }
    merge(groups, SPECIALTY_RESULT_CAP, degraded)
}

pub(super) fn combine(
    fixed: Vec<Root>,
    roaming: &Path,
    local: &Path,
    degraded: &mut Vec<String>,
) -> Vec<Root> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for row in fixed {
        if cancelled() {
            return vec![];
        }
        if crate::fsutil::path_key(&row.1).is_some_and(|key| seen.insert(key)) {
            match row.1.try_exists() {
                Ok(true) => out.push(row),
                Ok(false) => {}
                Err(_) => degraded.push(crate::scanner::unreadable_root_code(&row.1)),
            }
        }
    }
    let editors = vscode_family_caches(roaming, degraded);
    if cancelled() {
        return vec![];
    }
    let browsers = chromium_profile_caches(local, degraded);
    if cancelled() {
        return vec![];
    }
    let mut sources = [editors, browsers];
    for group in &mut sources {
        group.retain(|row| crate::fsutil::path_key(&row.1).is_some_and(|key| seen.insert(key)));
    }
    let available = SPECIALTY_RESULT_CAP.saturating_sub(out.len());
    if cancelled() {
        return vec![];
    }
    if sources.iter().map(Vec::len).sum::<usize>() <= available {
        #[cfg(test)]
        probe::note(3, 0);
        sources[1].sort_by_cached_key(|r| r.1.to_string_lossy().to_lowercase());
        out.extend(sources.into_iter().flatten());
    } else {
        out.extend(merge(Vec::from(sources), available, degraded));
    }
    if cancelled() {
        return vec![];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;
    use std::fs;
    #[test]
    fn no_matches_still_have_a_visit_budget_and_a_read_error_is_not_absence() {
        let base = TempDir::new("empty-profiles");
        let mut gaps = vec![];
        let file = base.join("not-a-directory");
        for index in 0..21 {
            fs::create_dir(base.join(format!("other-{index}"))).unwrap();
        }
        probe::COUNTS.set([0; 5]);
        assert!(discover(&base, false, &mut gaps, 20).is_empty());
        assert_eq!(gaps, [LIMIT]);
        assert_eq!(probe::COUNTS.get(), [1, 21, 0, 0, 0]);
        gaps.clear();
        assert!(discover(&base, false, &mut gaps, 21).is_empty());
        assert!(gaps.is_empty());
        assert!(discover(&file, false, &mut gaps, 1).is_empty());
        assert!(gaps.is_empty());
        fs::write(&file, b"not a directory").unwrap();
        assert!(discover(&file, false, &mut gaps, 1).is_empty());
        assert!(!gaps.is_empty());
    }
    #[test]
    fn cancellation_stops_discovery_before_the_next_probe_and_releases_the_scan() {
        let base = TempDir::new("stopped-caches");
        let roaming = base.subdir("roaming");
        let local = base.subdir("local");
        for folder in [
            "roaming/Code",
            "local/Google/Chrome/User Data/Default",
            "local/Microsoft/Edge/User Data/Default",
        ] {
            for name in ["Cache", "CachedData", "Code Cache", "GPUCache"] {
                base.subdir(&format!("{folder}/{name}"));
            }
        }
        for (after, roots) in [(1, 1), (2, 1), (3, 2), (4, 2), (5, 2), (6, 3)] {
            let id = crate::scan_task::begin().unwrap();
            probe::COUNTS.set([0; 5]);
            probe::STOP.set(Some((id, after)));
            let result =
                crate::scan_task::run(id, || combine(vec![], &roaming, &local, &mut vec![]));
            assert!(result.is_err());
            let counts = probe::COUNTS.get();
            println!("stop after={after} observed={counts:?}");
            assert_eq!(counts[0], roots);
            assert_eq!(counts[2], after);
            assert_eq!(counts[3], 0);
            assert!(counts[4] <= SPECIALTY_RESULT_CAP);
        }
        let id = crate::scan_task::begin().unwrap();
        let fixed = (
            ToolDomain::Browser,
            roaming.join("Code/Cache"),
            "same",
            RuleMode::Delete,
        );
        let rows =
            crate::scan_task::run(id, || combine(vec![fixed], &roaming, &local, &mut vec![]))
                .unwrap();
        assert_eq!(rows.len(), 8);
        assert_eq!(
            rows.iter().filter(|r| r.1.ends_with("Code/Cache")).count(),
            1
        );
    }
    #[test]
    fn a_wide_source_keeps_the_other_browsers_and_editors_visible() {
        let base = TempDir::new("many-profiles");
        let roaming = base.subdir("roaming");
        let local = base.subdir("local");
        for n in 0..50 {
            for leaf in ["Cache", "CachedData"] {
                base.subdir(&format!("roaming/Editor-{n}/{leaf}"));
            }
            for leaf in CHROMIUM_PROFILE_CACHES {
                base.subdir(&format!("local/Google/Chrome/User Data/Profile {n}/{leaf}"));
            }
        }
        let independent = base.subdir("local/Microsoft/Edge/User Data/Default/Cache");
        let mut gaps = vec![];
        probe::COUNTS.set([0; 5]);
        let rows = combine(vec![], &roaming, &local, &mut gaps);
        assert_eq!(rows.len(), SPECIALTY_RESULT_CAP);
        assert!(rows.iter().any(|r| r.1 == independent));
        assert!(rows.iter().any(|r| r.1.starts_with(&roaming)));
        assert!(rows.iter().any(|r| r.1.starts_with(local.join("Google"))));
        assert_eq!(gaps, [LIMIT]);
        assert_eq!(probe::COUNTS.get()[4], SPECIALTY_RESULT_CAP);
    }
}
