//! Orphan leftover directory scan (-2) —no matching installed app.

use crate::apps::InstalledApp;
use crate::scanner::{CleanupItem, Confidence, Evidence, ItemKind, RiskLevel, SCORE_SUSPECTED_MIN};
use std::collections::BinaryHeap;
use std::path::PathBuf;

#[derive(Default)]
struct OrphanCandidates {
    // The sequence number preserves the stable sort order of equal folded keys.
    best: BinaryHeap<(String, usize, PathBuf)>,
    total: usize,
}

impl OrphanCandidates {
    fn push(&mut self, path: PathBuf) {
        let entry = (path.to_string_lossy().to_lowercase(), self.total, path);
        self.total += 1;
        if self.best.len() < crate::constants::ORPHAN_RESULT_CAP {
            self.best.push(entry);
        } else if let Some(mut last) = self.best.peek_mut() {
            if entry < *last {
                *last = entry;
            }
        }
    }

    fn finish(self) -> (Vec<PathBuf>, u32) {
        let omitted = self
            .total
            .saturating_sub(crate::constants::ORPHAN_RESULT_CAP);
        let mut ordered: Vec<_> = self
            .best
            .into_sorted_vec()
            .into_iter()
            .map(|(_, _, path)| path)
            .collect();
        if omitted == 0 {
            ordered.dedup();
        }
        (ordered, u32::try_from(omitted).unwrap_or(u32::MAX))
    }
}

fn slug_tokens(name: &str) -> Vec<String> {
    crate::scanner::slugify(name)
}

/// Heuristic stats for orphan candidate dirs (feeds judgment evidence).
fn dir_shape(p: &std::path::Path) -> (usize, bool, bool) {
    if crate::scan_task::cancelled() {
        return (0, false, false);
    }
    let Ok(rd) = std::fs::read_dir(p) else {
        return (0, false, false);
    };
    let mut files = 0;
    let mut has_exe = false;
    let mut has_config = false;
    for e in rd.flatten().take(40) {
        if crate::scan_task::cancelled() {
            break;
        }
        let n = e.file_name().to_string_lossy().to_lowercase();
        if n.ends_with(".exe") || n.ends_with(".msi") {
            has_exe = true;
        }
        if n.ends_with(".dll")
            || n.ends_with(".dat")
            || n.ends_with(".db")
            || n.ends_with(".json")
            || n.ends_with(".ini")
            || n.ends_with(".xml")
        {
            has_config = true;
        }
        if e.file_type().is_ok_and(|t| t.is_file()) {
            files += 1;
        }
    }
    (files, has_exe, has_config)
}

/// Heuristic: directory looks like an app leftover if it has an exe or many files.
fn looks_like_app_dir(p: &std::path::Path) -> bool {
    let (files, has_exe, _) = dir_shape(p);
    has_exe || files >= 3
}

fn scan_root_label(path: &str) -> Option<&'static str> {
    let p = path.replace('/', "\\").to_lowercase();
    if p.contains("\\program files (x86)\\") {
        return Some("Program Files (x86)");
    }
    if p.contains("\\program files\\") {
        return Some("Program Files");
    }
    if p.contains("\\appdata\\local\\") || p.contains("\\appdata\\roaming\\") {
        return Some("AppData");
    }
    if p.contains("\\programdata\\") {
        return Some("ProgramData");
    }
    None
}

fn modified_age_days(modified: std::time::SystemTime) -> Option<i64> {
    let age = std::time::SystemTime::now()
        .duration_since(modified)
        .ok()?
        .as_secs()
        / 86_400;
    Some(age as i64)
}

fn last_write_age_days(p: &std::path::Path) -> Option<i64> {
    let meta = std::fs::metadata(p).ok()?;
    modified_age_days(meta.modified().ok()?)
}

/// The newest write among the directory and its top-level entries. Writing an
/// existing file does not update the parent directory's mtime on Windows, so a
/// directory-only check misses active logs/config files.
fn recent_write_age_days(p: &std::path::Path) -> Option<i64> {
    let mut newest = last_write_age_days(p);
    let Ok(entries) = std::fs::read_dir(p) else {
        return newest;
    };
    for entry in entries.flatten().take(200) {
        if crate::scan_task::cancelled() {
            break;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        if let Some(age) = modified_age_days(modified) {
            newest = Some(newest.map_or(age, |current| current.min(age)));
        }
    }
    newest
}

/// Path prefix with segment boundary : `C:\App` must not own `C:\AppEvil`.
fn path_same_or_under(a: &str, b: &str) -> bool {
    let a = a.trim_end_matches('\\');
    let b = b.trim_end_matches('\\');
    if a == b {
        return true;
    }
    match (a.strip_prefix(b), b.strip_prefix(a)) {
        (Some(rest), _) | (_, Some(rest)) => rest.starts_with('\\'),
        (None, None) => false,
    }
}

struct InstalledMatch {
    roots: crate::protection::ProtectedRoots,
    tokens: Vec<String>,
}

fn install_locations(apps: &[InstalledApp]) -> impl Iterator<Item = &str> {
    apps.iter().map(|app| app.install_location.as_str())
}

fn build_match_index<'a>(
    installed: &[InstalledApp],
    install_roots: impl IntoIterator<Item = &'a str>,
) -> InstalledMatch {
    let roots =
        crate::protection::ProtectedRoots::collect(install_roots.into_iter().filter(|raw| {
            raw.contains('%')
                || raw
                    .replace('/', "\\")
                    .split('\\')
                    .filter(|s| !s.is_empty())
                    .count()
                    >= 2
        }));
    let tokens = installed
        .iter()
        .flat_map(|app| slug_tokens(&app.name))
        .filter(|token| token.len() >= 4)
        .collect();
    InstalledMatch { roots, tokens }
}

fn match_installed_index(index: &InstalledMatch, dir: &std::path::Path) -> bool {
    if crate::scan_task::cancelled() {
        return true;
    }
    if let Some(path) = crate::fsutil::path_key(dir) {
        if index.roots.overlaps(&path) {
            return true;
        }
    }
    dir.file_name().is_some_and(|name| {
        let leaf = name.to_string_lossy().to_lowercase();
        index
            .tokens
            .iter()
            .any(|token| crate::scanner::slug_boundary_hit(&leaf, token))
    })
}

pub(crate) const OWNER_CHANGED: &str = "orphan directory now has an installed owner; scan again";
pub(crate) const OWNER_UNVERIFIED: &str = "orphan ownership could not be verified; scan again";

/// A fresh read may only narrow the original orphan authorization.
pub(crate) struct CleanupOwnership(Result<InstalledMatch, &'static str>);

impl CleanupOwnership {
    pub(crate) fn verify_links(&self) -> Result<(), &'static str> {
        self.0
            .as_ref()
            .map_err(|_| OWNER_UNVERIFIED)?
            .roots
            .verify_links()
    }

    pub(crate) fn read() -> Self {
        let inventory = crate::apps::scan_install_owners();
        if inventory.completeness.status != crate::scan_contract::ScanStatus::Complete
            || !inventory.completeness.failed_roots.is_empty()
            || crate::scan_task::cancelled()
            || crate::executor::cleanup_cancelled()
        {
            return Self(Err(OWNER_UNVERIFIED));
        }
        Self(Ok(build_match_index(
            &inventory.apps,
            inventory.install_roots.iter().map(String::as_str),
        )))
    }

    pub(crate) fn verify(&self, path: &std::path::Path) -> Result<(), &'static str> {
        let index = self.0.as_ref().map_err(|error| *error)?;
        if crate::scan_task::cancelled() || crate::executor::cleanup_cancelled() {
            return Err(OWNER_UNVERIFIED);
        }
        if match_installed_index(index, path) {
            Err(OWNER_CHANGED)
        } else {
            Ok(())
        }
    }
}

/// the cap used to be invisible. The UI now says how many candidates
/// the result limit left out.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct OrphanScanResult {
    pub items: Vec<CleanupItem>,
    #[serde(default)]
    pub omitted: u32,
    #[serde(default)]
    pub completeness: crate::scan_contract::ScanCompleteness,
    /// Read-only when an incomplete ownership inventory could hide an owner.
    #[serde(default)]
    pub cleanup_allowed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_revision: Option<u64>,
}

fn orphan_roots() -> Vec<std::path::PathBuf> {
    #[cfg(test)]
    if let Some(roots) = test_roots() {
        return roots;
    }
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::{
            FOLDERID_LocalAppData, FOLDERID_ProgramData, FOLDERID_ProgramFiles,
            FOLDERID_ProgramFilesX86,
        };
        [
            &FOLDERID_ProgramFiles,
            &FOLDERID_ProgramFilesX86,
            &FOLDERID_LocalAppData,
            &FOLDERID_ProgramData,
        ]
        .into_iter()
        .filter_map(crate::sysops::known_folder)
        .collect()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

#[cfg(test)]
thread_local! {
    static TEST_ROOTS: std::cell::RefCell<Option<Vec<PathBuf>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn test_roots() -> Option<Vec<PathBuf>> {
    TEST_ROOTS.with_borrow(Clone::clone)
}

#[cfg(test)]
pub(crate) struct TestRootsGuard(Option<Vec<PathBuf>>);

#[cfg(test)]
impl Drop for TestRootsGuard {
    fn drop(&mut self) {
        TEST_ROOTS.with(|roots| roots.replace(self.0.take()));
    }
}

#[cfg(test)]
pub(crate) fn use_test_roots(roots: Vec<PathBuf>) -> TestRootsGuard {
    TestRootsGuard(TEST_ROOTS.with(|current| current.replace(Some(roots))))
}

/// User library roots (Documents / Downloads / Desktop) — candidates under
/// them are marked `user_library` so the gate treats them as confirm-class
/// instead of preselecting user files. Relocated Known Folders resolve here,
/// which is exactly the case a hardcoded `%USERPROFILE%\Documents` misses.
fn user_library_roots() -> Vec<std::path::PathBuf> {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads};
        [&FOLDERID_Documents, &FOLDERID_Downloads, &FOLDERID_Desktop]
            .into_iter()
            .filter_map(crate::sysops::known_folder)
            .collect()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

fn is_under_user_library(path: &str) -> bool {
    user_library_roots()
        .iter()
        .any(|root| path_same_or_under(path, root.to_string_lossy().as_ref()))
}

/// Top-level directories of every local fixed drive that the standard roots do
/// not already cover. The extended audit is opt-in: the shape probe keeps the
/// cost bounded, but a drive root can still hold hundreds of candidates.
fn extended_roots() -> Vec<std::path::PathBuf> {
    #[cfg(windows)]
    {
        let mut roots = Vec::new();
        let covered: std::collections::HashSet<String> = orphan_roots()
            .iter()
            .map(|p| p.to_string_lossy().to_lowercase())
            .collect();
        for letter in b'A'..=b'Z' {
            let c = letter as char;
            if !crate::diskradar::is_local_fixed_drive(c) {
                continue;
            }
            let Ok(rd) = std::fs::read_dir(format!("{c}:\\")) else {
                continue;
            };
            for entry in rd.flatten() {
                if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                    continue;
                }
                let p = entry.path();
                if covered.contains(&p.to_string_lossy().to_lowercase()) {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().to_lowercase();
                // System-owned roots: the standard roots or a future profile
                // scan own these, not the extended sweep. Per-user profiles
                // are excluded here, but the user's HOME top-level dot-dirs
                // and library folders are added below — that is where
                // shared-vendor residue hides (`.gemini/<product>` etc.).
                if matches!(
                    name.as_str(),
                    "remova"
                        | "windows"
                        | "program files"
                        | "program files (x86)"
                        | "programdata"
                        | "users"
                        | "$recycle.bin"
                        | "system volume information"
                        | "recovery"
                        | "perflogs"
                        | "intel"
                        | "drivers"
                        | "dumpstacklogs.tmp"
                ) || name.starts_with('.')
                {
                    continue;
                }
                roots.push(p);
            }
        }
        roots.extend(user_library_roots());
        // Shared-vendor product subdirs hide in HOME dot-dirs (`.gemini/<app>`
        // style): the drive-root sweep above skips dot-dirs, so the extended
        // audit adds the user profile's own top-level dot-dirs explicitly.
        // Their candidates are marked `shared` — a dot-dir also carries the
        // tool's own config/history, which must never read as residue.
        if let Some(home) = std::env::var_os("USERPROFILE").map(std::path::PathBuf::from) {
            if let Ok(rd) = std::fs::read_dir(&home) {
                for entry in rd.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if !name.starts_with('.') {
                        continue;
                    }
                    if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                        continue;
                    }
                    // Tooling internals that always look like leftovers.
                    if matches!(
                        name.to_lowercase().as_str(),
                        ".cargo" | ".rustup" | ".npm" | ".pnpm-store" | ".yarn" | ".cache"
                    ) {
                        continue;
                    }
                    roots.push(entry.path());
                }
            }
        }
        roots
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

pub fn scan_orphans(
    installed: &[InstalledApp],
    inventory: &crate::scan_contract::ScanCompleteness,
    extended: bool,
) -> OrphanScanResult {
    scan_orphans_with_install_roots(installed, install_locations(installed), inventory, extended)
}

pub(crate) fn scan_orphans_with_install_owners(
    inventory: &crate::apps::InstallInventory,
    extended: bool,
) -> OrphanScanResult {
    scan_orphans_with_install_roots(
        &inventory.apps,
        inventory.install_roots.iter().map(String::as_str),
        &inventory.completeness,
        extended,
    )
}

fn rules_unavailable() -> OrphanScanResult {
    OrphanScanResult {
        items: Vec::new(),
        omitted: 0,
        completeness: crate::scan_contract::ScanCompleteness::failed("inventory:rules".into()),
        cleanup_allowed: false,
        scope_revision: None,
    }
}

fn scan_orphans_with_install_roots<'a>(
    installed: &[InstalledApp],
    install_roots: impl IntoIterator<Item = &'a str>,
    inventory: &crate::scan_contract::ScanCompleteness,
    extended: bool,
) -> OrphanScanResult {
    if crate::scan_task::cancelled() {
        return OrphanScanResult {
            items: Vec::new(),
            omitted: 0,
            completeness: crate::scan_contract::ScanCompleteness::cancelled(0),
            cleanup_allowed: false,
            scope_revision: None,
        };
    }
    let Ok(ignore) = crate::ignore::load_checked() else {
        crate::scan_allow::retire_scan(crate::scan_allow::ORPHAN_SCAN_KEY);
        return rules_unavailable();
    };
    let mut roots = orphan_roots();
    let mut home_dotdirs = Vec::new();
    if extended {
        roots.extend(extended_roots());
        home_dotdirs.extend(
            roots
                .iter()
                .filter(|r| {
                    r.file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with('.'))
                })
                .cloned(),
        );
    }
    let index = build_match_index(installed, install_roots);
    scan_candidates(&index, &ignore, roots, &home_dotdirs, inventory, true)
}

#[cfg(test)]
fn scan_orphans_in_roots(
    installed: &[InstalledApp],
    ignore: &crate::ignore::IgnoreList,
    roots: Vec<std::path::PathBuf>,
) -> OrphanScanResult {
    scan_orphans_in_roots_with(
        &build_match_index(installed, install_locations(installed)),
        ignore,
        roots,
        &[],
        &crate::scan_contract::ScanCompleteness::complete(),
    )
}

pub(crate) fn review_candidates(
    raw: &[InstalledApp],
    rules: &crate::ignore::IgnoreList,
    coverage: &crate::scan_contract::ScanCompleteness,
) -> OrphanScanResult {
    let index = build_match_index(raw, install_locations(raw));
    scan_candidates(&index, rules, orphan_roots(), &[], coverage, false)
}

/// `home_dotdirs` lists roots whose candidates are shared-vendor tooling —
/// those rows are marked `shared` (never default-select; the dot-dir also
/// carries the tool's own config/history).
#[cfg(test)]
fn scan_orphans_in_roots_with(
    index: &InstalledMatch,
    rules: &crate::ignore::IgnoreList,
    roots: Vec<PathBuf>,
    home: &[PathBuf],
    coverage: &crate::scan_contract::ScanCompleteness,
) -> OrphanScanResult {
    let tmp = crate::test_support::TempDir::new("orphan-snapshot");
    crate::ignore::with_test_ignore_path(tmp.join("rules.json"), || {
        crate::ignore::save(rules).unwrap();
        scan_candidates(index, rules, roots, home, coverage, true)
    })
}

fn scan_candidates(
    match_index: &InstalledMatch,
    ignore: &crate::ignore::IgnoreList,
    roots: Vec<std::path::PathBuf>,
    home_dotdirs: &[std::path::PathBuf],
    inventory: &crate::scan_contract::ScanCompleteness,
    publish: bool,
) -> OrphanScanResult {
    use crate::scan_contract::ScanStatus;

    let cleanup_allowed = inventory.status == ScanStatus::Complete;
    let mut out = Vec::new();
    let mut candidates = OrphanCandidates::default();
    let mut failed_roots: Vec<_> = inventory
        .failed_roots
        .iter()
        .map(|root| format!("inventory:{root}"))
        .collect();
    if !cleanup_allowed && failed_roots.is_empty() {
        failed_roots.push("inventory".into());
    }
    let mut roots_scanned = 0u32;
    for root in roots {
        if !crate::scan_task::checkpoint("files", candidates.total) {
            return OrphanScanResult {
                items: out,
                omitted: 0,
                completeness: crate::scan_contract::ScanCompleteness::cancelled(roots_scanned),
                cleanup_allowed: false,
                scope_revision: None,
            };
        }
        let Ok(_pins) = crate::fsutil::pin_local_scan_path(&root) else {
            failed_roots.push(root.to_string_lossy().into_owned());
            continue;
        };
        let rd = match std::fs::read_dir(&root) {
            Ok(rd) => {
                roots_scanned += 1;
                rd
            }
            Err(_) => {
                failed_roots.push(root.to_string_lossy().into_owned());
                continue;
            }
        };
        for e in rd {
            if !crate::scan_task::checkpoint("files", candidates.total) {
                return OrphanScanResult {
                    items: out,
                    omitted: 0,
                    completeness: crate::scan_contract::ScanCompleteness::cancelled(roots_scanned),
                    cleanup_allowed: false,
                    scope_revision: None,
                };
            }
            let e = match e {
                Ok(e) => e,
                Err(_) => {
                    failed_roots.push(root.to_string_lossy().into_owned());
                    continue;
                }
            };
            if !e.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            // skip obvious system / installer cache folders
            if matches!(
                name.to_lowercase().as_str(),
                "remova"
                    | "windows"
                    | "windowsapps"
                    | "common files"
                    | "microsoft"
                    | "reference assemblies"
                    | "package cache"
                    | "installshield installation information"
                    | "windows kits"
                    | "internet explorer"
                    | "windows defender"
                    | "windows security"
                    | "windows powershell"
                    | "dotnet"
                    | "msbuild"
                    | "nuget"
                    | "temp"
                    | "tmp"
                    | "cache"
                    | "fontcache"
                    | "gpucache"
                    | "shadercache"
                    | "d3dshadercache"
                    | "code cache"
                    | "crashdumps"
                    | "squirreltemp"
            ) {
                continue;
            }
            if match_installed_index(match_index, &p) {
                continue;
            }
            // honor ignore path rules for orphan candidates.
            if crate::ignore::should_skip_leftover_path(ignore, &p.to_string_lossy()) {
                continue;
            }
            candidates.push(p);
        }
    }
    let (ordered, omitted) = candidates.finish();
    for p in ordered {
        if !crate::scan_task::checkpoint("files", out.len()) {
            return OrphanScanResult {
                items: out,
                omitted,
                completeness: crate::scan_contract::ScanCompleteness::cancelled(roots_scanned),
                cleanup_allowed: false,
                scope_revision: None,
            };
        }
        let Ok(_pins) = crate::fsutil::pin_local_scan_path(&p) else {
            continue;
        };
        // The expensive shape probe runs only for what the cap keeps.
        if !looks_like_app_dir(&p) {
            continue;
        }
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let score = SCORE_SUSPECTED_MIN + 10;
        let (files, has_exe, has_config) = dir_shape(&p);
        let mut evidence = vec![Evidence {
            code: "orphan_no_owner".into(),
            label: "No matching uninstall entry".into(),
            weight: score,
            detail: format!("folder `{name}` not matched to installed software"),
        }];
        if has_exe {
            evidence.push(Evidence {
                code: "orphan_has_exe".into(),
                label: "Contains executable".into(),
                weight: 10,
                detail: "found .exe/.msi under folder".into(),
            });
        } else if files >= 3 {
            evidence.push(Evidence {
                code: "orphan_many_files".into(),
                label: "Multi-file app-like folder".into(),
                weight: 5,
                detail: format!("{files} files in top level"),
            });
        }
        if has_config {
            evidence.push(Evidence {
                code: "orphan_has_config".into(),
                label: "Contains config/data files".into(),
                weight: 4,
                detail: "dll/dat/db/json/ini/xml present".into(),
            });
        }
        if let Some(root) = scan_root_label(&p.to_string_lossy()) {
            evidence.push(Evidence {
                code: "orphan_root".into(),
                label: "Install-root location".into(),
                weight: 2,
                detail: root.into(),
            });
        }
        let write_age_days = recent_write_age_days(&p);
        if let Some(days) = write_age_days {
            evidence.push(Evidence {
                code: "orphan_mtime".into(),
                label: "Last write age".into(),
                weight: 0,
                detail: format!("{days} day(s) ago"),
            });
            // a directory still being written is active data, not a
            // leftover. Keep-class (high risk) rather than a hard refusal: the
            // user can still inspect and confirm it explicitly.
            if days < 3 {
                evidence.push(Evidence {
                    code: "orphan_recent".into(),
                    label: "Recently written (active data)".into(),
                    weight: 0,
                    detail: format!("written {days} day(s) ago"),
                });
            }
        }
        // Orphans stay Suspected/Medium —never auto-select; user must confirm.
        let recent = write_age_days.is_some_and(|days| days < 3);
        let path_str = p.to_string_lossy().to_string();
        out.push(CleanupItem {
            path: path_str.clone(),
            kind: ItemKind::Dir,
            score,
            confidence: Confidence::Suspected,
            risk: if recent {
                RiskLevel::High
            } else {
                RiskLevel::Medium
            },
            reason: "Orphan app-like folder (no matching uninstall entry)".into(),
            evidence,
            // A candidate directly under a HOME dot-dir is shared-vendor
            // tooling territory: the dot-dir also carries the tool's own
            // config/history, so the row stays out of default selection.
            shared: home_dotdirs
                .iter()
                .any(|d| path_same_or_under(&path_str, d.to_string_lossy().as_ref())),
            service_bound: false,
            user_data: false,
            // A candidate under a user library is confirm-class: the gate and
            // the UI never preselect user files, even app-shaped ones.
            user_library: is_under_user_library(&path_str),
            size_kb: None,
            size_capped: false,
            bucket: None,
        });
    }
    if !crate::scan_task::checkpoint("sizes", out.len()) {
        return OrphanScanResult {
            items: out,
            omitted,
            completeness: crate::scan_contract::ScanCompleteness::cancelled(roots_scanned),
            cleanup_allowed: false,
            scope_revision: None,
        };
    }
    // Orphan rows otherwise bypass the app analyzer's service-bound marking.
    crate::scanner::reg_scans::mark_service_bound(&mut out);
    crate::scanner::fill_item_sizes(&mut out);
    if !crate::scan_task::checkpoint("finalizing", out.len()) {
        return OrphanScanResult {
            items: out,
            omitted,
            completeness: crate::scan_contract::ScanCompleteness::cancelled(roots_scanned),
            cleanup_allowed: false,
            scope_revision: None,
        };
    }
    crate::scanner::fill_item_buckets(&mut out, "");
    // Replace the previous allow-list too: an older complete scan cannot
    // authorize a request after this scan encountered unreadable owners.
    let scope_revision = if publish {
        match crate::scan_allow::remember_checked(
            crate::scan_allow::ORPHAN_SCAN_KEY,
            None,
            if cleanup_allowed { &mut out } else { &mut [] },
            ignore,
        ) {
            Ok(revision) => revision,
            Err(_) => return rules_unavailable(),
        }
    } else {
        None
    };
    let completeness = if failed_roots.is_empty() {
        crate::scan_contract::ScanCompleteness {
            status: crate::scan_contract::ScanStatus::Complete,
            roots_scanned,
            failed_roots,
        }
    } else {
        crate::scan_contract::ScanCompleteness::partial(roots_scanned, failed_roots)
    };
    OrphanScanResult {
        items: out,
        omitted,
        completeness,
        cleanup_allowed: publish && cleanup_allowed,
        scope_revision,
    }
}

#[cfg(test)]
pub(crate) fn remember_orphan_items(items: &[CleanupItem]) -> Option<u64> {
    crate::scan_allow::remember_uninstall_items(crate::scan_allow::ORPHAN_SCAN_KEY, items)
}

/// Used at IPC admission and by both preview/full policy.
pub fn was_recent_orphan_item(item: &CleanupItem) -> bool {
    crate::scan_allow::app_item_was_reported(crate::scan_allow::ORPHAN_SCAN_KEY, item)
}

#[cfg(test)]
pub fn was_recent_orphan_path(path: &str) -> bool {
    crate::scan_allow::app_path_was_reported(crate::scan_allow::ORPHAN_SCAN_KEY, path)
}

#[cfg(test)]
fn remember_orphan_paths(paths: &std::collections::HashSet<String>) {
    let items: Vec<CleanupItem> = paths
        .iter()
        .map(|path| CleanupItem {
            path: path.clone(),
            kind: ItemKind::Dir,
            score: 30,
            confidence: Confidence::Suspected,
            risk: RiskLevel::Medium,
            reason: String::new(),
            evidence: vec![],
            shared: false,
            service_bound: false,
            user_data: false,
            user_library: false,
            size_kb: None,
            size_capped: false,
            bucket: None,
        })
        .collect();
    remember_orphan_items(&items);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::InstalledApp;

    fn app(name: &str, loc: &str) -> InstalledApp {
        InstalledApp {
            name: name.into(),
            version: String::new(),
            publisher: String::new(),
            install_location: loc.into(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            source: "HKCU".into(),
            registry_key: "k".into(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        }
    }

    #[test]
    fn match_installed_by_path() {
        let installed = [app("Foo", r"C:\Program Files\FooApp")];
        // Exercise the PRODUCTION index path, not a parallel copy: a regression
        // in build_match_index would otherwise leave this test green.
        let index = build_match_index(&installed, install_locations(&installed));
        let p = std::path::Path::new(r"C:\Program Files\FooApp");
        assert!(match_installed_index(&index, p));
        let p2 = std::path::Path::new(r"C:\Program Files\OtherThing");
        assert!(!match_installed_index(&index, p2));
    }

    #[cfg(windows)]
    #[test]
    fn orphan_roots_ignore_environment_overrides() {
        let _g = crate::test_support::EnvLock::new();
        let _local = crate::test_support::EnvVar::set("LOCALAPPDATA", r"D:\");
        let _pf = crate::test_support::EnvVar::set("ProgramFiles", r"D:\");
        let roots = super::orphan_roots();
        assert!(!roots.is_empty(), "Known Folder roots must resolve");
        assert!(roots.iter().all(|p| p.is_absolute()));
        assert!(
            roots.iter().all(|p| p != std::path::Path::new(r"D:\")),
            "a rewritten environment variable must not become a scan root"
        );
    }

    #[test]
    fn match_installed_requires_path_segment_boundary() {
        let installed = [app("App", r"C:\Program Files\App")];
        let index = build_match_index(&installed, install_locations(&installed));
        // Sibling that merely shares a string prefix must not match.
        let evil = std::path::Path::new(r"C:\Program Files\AppEvil");
        assert!(!match_installed_index(&index, evil));
        let child = std::path::Path::new(r"C:\Program Files\App\bin");
        assert!(match_installed_index(&index, child));
        // A drive-root install location must not claim the whole drive.
        let root = [app("RootApp", "C:\\")];
        let root_index = build_match_index(&root, install_locations(&root));
        assert!(!match_installed_index(
            &root_index,
            std::path::Path::new(r"C:\Users\Other\Data")
        ));
    }

    #[test]
    fn orphan_evidence_builder_includes_no_owner_and_shape() {
        let tmp = std::env::temp_dir().join(format!("remova_orphan_ev_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(tmp.join("app.exe"), b"mz").unwrap();
        std::fs::write(tmp.join("config.json"), b"{}").unwrap();
        assert!(looks_like_app_dir(&tmp));
        let (files, has_exe, has_config) = dir_shape(&tmp);
        assert!(has_exe);
        assert!(has_config);
        assert!(files >= 2);
        let path_str = r"C:\Program Files\FakeVendor\Leaf".to_string();
        assert_eq!(scan_root_label(&path_str), Some("Program Files"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn orphan_allow_list_normalizes_case_and_trailing_slash() {
        let _guard = crate::scan_allow::test_lock();
        // Case / trailing `\` / slash style must not bypass the allow-list.
        use std::collections::HashSet;
        let mut set = HashSet::new();
        set.insert(r"C:\Program Files\SomeVendor\App".to_string());
        remember_orphan_paths(&set);
        assert!(was_recent_orphan_path(r"C:\Program Files\SomeVendor\App"));
        assert!(was_recent_orphan_path(r"c:\program files\somevendor\app"));
        assert!(was_recent_orphan_path(r"C:\Program Files\SomeVendor\App\"));
        assert!(was_recent_orphan_path(r"C:/Program Files/SomeVendor/App"));
        assert!(!was_recent_orphan_path(r"C:\Program Files\Other\App"));
        assert!(!was_recent_orphan_path(r"C:\Program Files\SomeVendor"));
    }

    #[test]
    fn unavailable_ignore_rules_revoke_orphan_scope_until_a_fresh_read() {
        use crate::scan_contract::{ScanCompleteness, ScanStatus};
        let _guard = crate::scan_allow::test_lock();
        let tmp = crate::test_support::TempDir::new("orphan-rule-state");
        let file = tmp.join("rules.json");
        let root = tmp.subdir("apps");
        let candidate = root.join("ZetaWidget");
        std::fs::create_dir(&candidate).unwrap();
        let sentinel = candidate.join("app.exe");
        std::fs::write(&sentinel, b"kept").unwrap();
        let _roots = use_test_roots(vec![root]);
        let rules = crate::ignore::IgnoreList {
            paths: vec![candidate.to_string_lossy().into_owned()],
            ..Default::default()
        };
        crate::ignore::with_test_ignore_path(file.clone(), || {
            let scan = || {
                let id = crate::scan_task::begin().unwrap();
                crate::scan_task::run_scoped(id, "orphan-rules-test", || {
                    scan_orphans(&[], &ScanCompleteness::complete(), false)
                })
                .unwrap()
            };
            crate::ignore::save(&Default::default()).unwrap();
            let initial = scan();
            assert_eq!(initial.items.len(), 1);
            let item = &initial.items[0];
            assert!(was_recent_orphan_item(item));
            std::fs::write(&file, b"{").unwrap();
            let blocked = scan();
            assert!(
                blocked.items.is_empty(),
                "unreadable rules exposed a directory"
            );
            assert_eq!(blocked.completeness.status, ScanStatus::Failed);
            assert!(!blocked.cleanup_allowed);
            assert!(blocked.scope_revision.is_none());
            assert!(!was_recent_orphan_item(item));
            assert!(crate::scan_allow::resolve_app_files(
                crate::scan_allow::ORPHAN_SCAN_KEY,
                initial.scope_revision,
                &initial.items
            )
            .is_err());
            assert_eq!(std::fs::read(&file).unwrap(), b"{");
            std::fs::write(&file, serde_json::to_vec(&rules).unwrap()).unwrap();
            let restored = scan();
            assert_eq!(restored.completeness.status, ScanStatus::Complete);
            assert!(restored.items.is_empty());
            assert!(!was_recent_orphan_item(item));
            std::fs::remove_file(&file).unwrap();
            std::fs::create_dir(&file).unwrap();
            let denied = scan();
            assert_eq!(denied.completeness.status, ScanStatus::Failed);
            assert!(!denied.cleanup_allowed && denied.items.is_empty());
            std::fs::remove_dir(&file).unwrap();
            let visible = scan();
            assert_eq!(visible.items.len(), 1);
            assert!(visible.cleanup_allowed && was_recent_orphan_item(item));
            assert_ne!(visible.scope_revision, initial.scope_revision);
            assert_eq!(std::fs::read(sentinel).unwrap(), b"kept");
        });
    }

    #[test]
    fn orphan_rules_changed_before_publication_never_issue_a_new_scope() {
        let _guard = crate::scan_allow::test_lock();
        let tmp = crate::test_support::TempDir::new("orphan-live-edit");
        let path = tmp.subdir("PrivateApp");
        let sentinel = path.join("app.exe");
        std::fs::write(&sentinel, b"safe").unwrap();
        let _roots = use_test_roots(vec![tmp.path().to_path_buf()]);
        let complete = crate::scan_contract::ScanCompleteness::complete();
        crate::ignore::with_test_ignore_path(tmp.join("ignore.json"), || {
            let original = scan_orphans(&[], &complete, false);
            assert_eq!(original.items.len(), 1);
            let saved = crate::ignore::load_checked().unwrap();
            let index = build_match_index(&[], []);
            crate::ignore::save(&crate::ignore::IgnoreList {
                paths: vec![path.to_string_lossy().into_owned()],
                ..Default::default()
            })
            .unwrap();
            let stale = scan_candidates(&index, &saved, orphan_roots(), &[], &complete, true);
            assert!(
                stale.items.is_empty() && !stale.cleanup_allowed && stale.scope_revision.is_none()
            );
            assert_eq!(stale.completeness.failed_roots, ["inventory:rules"]);
            assert!(!was_recent_orphan_item(&original.items[0]));
            assert_eq!(std::fs::read(sentinel).unwrap(), b"safe");
        });
    }

    #[test]
    fn orphan_scan_publishes_shared_guard_and_replaces_old_paths() {
        let _guard = crate::scan_allow::test_lock();
        let root = crate::test_support::TempDir::new("orphan_snapshot");
        let vendor = root.subdir(".vendor");
        let candidate = vendor.join("FixtureApp");
        std::fs::create_dir(&candidate).unwrap();
        std::fs::write(candidate.join("app.exe"), b"fixture").unwrap();
        let result = scan_orphans_in_roots_with(
            &build_match_index(&[], []),
            &crate::ignore::IgnoreList::default(),
            vec![vendor.clone()],
            &[vendor],
            &crate::scan_contract::ScanCompleteness::complete(),
        );
        assert_eq!(result.items.len(), 1, "must reach the production scanner");
        let item = result.items[0].clone();
        assert!(
            item.shared,
            "the production dot-directory classifier must run"
        );
        assert!(was_recent_orphan_item(&item));
        let mut forged = item.clone();
        forged.shared = false;
        assert!(!was_recent_orphan_item(&forged));
        let id = crate::scan_task::begin().unwrap();
        let cancelled = crate::scan_task::run_scoped(id, "orphan-fixture", || {
            crate::scan_task::cancel(id).unwrap();
            remember_orphan_items(&[]);
        });
        assert!(cancelled.is_err());
        assert!(
            was_recent_orphan_item(&item),
            "cancelled scan must not publish"
        );
        remember_orphan_items(&[]);
        assert!(
            !was_recent_orphan_item(&item),
            "new snapshot replaces old paths"
        );
    }

    #[test]
    fn incomplete_owner_inventory_keeps_orphans_read_only_and_retires_prior_authorization() {
        use crate::scan_contract::{ScanCompleteness, ScanStatus};

        let _guard = crate::scan_allow::test_lock();
        let root = crate::test_support::TempDir::new("orphan_inventory");
        let candidate = root.subdir("Candidate");
        std::fs::write(candidate.join("app.exe"), b"fixture").unwrap();
        let ignore = crate::ignore::IgnoreList::default();
        let roots = vec![root.path().to_path_buf()];
        let complete = scan_orphans_in_roots(&[], &ignore, roots.clone());
        assert!(complete.cleanup_allowed);
        assert_eq!(complete.items.len(), 1);
        assert!(was_recent_orphan_item(&complete.items[0]));

        for failed_root in ["HKCU", crate::apps::STORE_INVENTORY_ROOT] {
            let partial = scan_orphans_in_roots_with(
                &build_match_index(&[], []),
                &ignore,
                roots.clone(),
                &[],
                &ScanCompleteness::partial(3, vec![failed_root.into()]),
            );
            assert!(!partial.cleanup_allowed);
            assert_eq!(partial.completeness.status, ScanStatus::Partial);
            assert_eq!(
                partial.completeness.failed_roots,
                [format!("inventory:{failed_root}")]
            );
            assert_eq!(partial.items.len(), 1);
            assert!(!was_recent_orphan_item(&partial.items[0]));
            assert!(!was_recent_orphan_item(&complete.items[0]));
        }
    }

    #[test]
    fn independent_install_roots_never_gain_orphan_authorization() {
        let _guard = crate::scan_allow::test_lock();
        let root = crate::test_support::TempDir::new("orphan_owner_roots");
        let owned = root.subdir("OwnedComponent");
        let alternate = root.subdir("AlternateLocation");
        let orphan = root.subdir("OwnedComponentLeftover");
        for dir in [&owned, &alternate, &orphan] {
            std::fs::write(dir.join("app.exe"), b"fixture").unwrap();
        }
        let registered_roots = [owned.to_str().unwrap(), alternate.to_str().unwrap()];
        let index = build_match_index(&[app("Example Product", "")], registered_roots);
        let result = scan_orphans_in_roots_with(
            &index,
            &crate::ignore::IgnoreList::default(),
            vec![root.path().to_path_buf()],
            &[],
            &crate::scan_contract::ScanCompleteness::complete(),
        );
        assert!(result.cleanup_allowed);
        assert_eq!(result.items.len(), 1);
        assert_eq!(result.items[0].path, orphan.to_str().unwrap());
        assert!(was_recent_orphan_item(&result.items[0]));
        for path in registered_roots {
            assert!(!was_recent_orphan_path(path));
        }
    }

    #[test]
    fn orphan_authorization_binds_security_classification_to_latest_snapshot() {
        let _guard = crate::scan_allow::test_lock();
        let mut item = CleanupItem {
            path: r"C:\Users\alice\.vendor\tool".into(),
            kind: ItemKind::Dir,
            score: 30,
            confidence: Confidence::Suspected,
            risk: RiskLevel::Medium,
            reason: "orphan".into(),
            evidence: vec![],
            shared: true,
            service_bound: true,
            user_data: false,
            user_library: false,
            size_kb: None,
            size_capped: false,
            bucket: None,
        };
        remember_orphan_items(&[item.clone()]);
        assert!(was_recent_orphan_item(&item));
        for mutate in [
            |row: &mut CleanupItem| row.shared = false,
            |row: &mut CleanupItem| row.service_bound = false,
            |row: &mut CleanupItem| row.kind = ItemKind::File,
        ] {
            let mut forged = item.clone();
            mutate(&mut forged);
            assert!(!was_recent_orphan_item(&forged));
        }
        item.shared = false;
        remember_orphan_items(&[item.clone()]);
        assert!(was_recent_orphan_item(&item));
    }

    #[test]
    fn orphan_allow_list_matches_win32_on_trailing_dots_and_spaces() {
        let _guard = crate::scan_allow::test_lock();
        use std::collections::HashSet;
        let mut set = HashSet::new();
        set.insert(r"C:\Program Files\SomeVendor\App.".to_string());
        remember_orphan_paths(&set);
        assert!(was_recent_orphan_path(r"C:\Program Files\SomeVendor\App"));
        assert!(was_recent_orphan_path(r"c:/program files/somevendor/app "));
        // An unnameable path never authorizes.
        let mut blank = HashSet::new();
        blank.insert("  ".to_string());
        remember_orphan_paths(&blank);
        assert!(!was_recent_orphan_path("  "));
    }

    #[cfg(windows)]
    #[test]
    fn scan_orphans_runs() {
        let _guard = crate::scan_allow::test_lock();
        let inventory = crate::apps::scan_install_owners();
        let items = scan_orphans_with_install_owners(&inventory, false).items;
        for it in &items {
            assert_eq!(it.kind, ItemKind::Dir);
            assert!(it.path.len() > 3);
            assert!(
                !it.evidence.is_empty(),
                "orphan items must carry judgment evidence"
            );
            assert!(it
                .evidence
                .iter()
                .any(|e| e.code == "orphan_no_owner" || e.code == "orphan_dir"));
        }
    }

    /// The orphan cap used to be applied while pushing, so which folders were
    /// reported depended on `read_dir` order. Collecting every candidate first
    /// and ordering through `order_candidates` makes the reported subset — and
    /// the allow-list armed from it — reproducible.
    ///
    /// the fixture names make the filesystem's enumeration order the
    /// *reverse* of the sort order. NTFS compares names case-insensitively on
    /// upper-cased code units, so `_` (0x5F) enumerates after `Z` (0x5A);
    /// `order_candidates` sorts lower-cased strings, where `_` (0x5F) comes
    /// before `z` (0x7A). A `take(cap)` applied during enumeration therefore
    /// keeps a subset disjoint from the sorted one. The old `Leftover###`
    /// names enumerated in the same order they sorted, so the test stayed
    /// green even with the ordering reverted.
    #[test]
    fn orphan_heap_matches_stable_sort_on_large_reversed_input() {
        let cap = crate::constants::ORPHAN_RESULT_CAP;
        let paths: Vec<_> = (0..150_000)
            .rev()
            .flat_map(|i| {
                [
                    PathBuf::from(format!("a{i:06}")),
                    PathBuf::from(format!("A{i:06}")),
                ]
            })
            .collect();
        let mut candidates = OrphanCandidates::default();
        for path in &paths {
            candidates.push(path.clone());
            assert!(candidates.best.len() <= cap);
        }
        let mut expected = paths;
        expected.sort_by_cached_key(|path| path.to_string_lossy().to_lowercase());
        let omitted = expected.len() - cap;
        expected.truncate(cap);
        assert_eq!(candidates.finish(), (expected, omitted as u32));
    }

    #[test]
    fn orphan_cap_selects_a_deterministic_subset() {
        let _guard = crate::scan_allow::test_lock();
        let cap = crate::constants::ORPHAN_RESULT_CAP;
        let root = crate::test_support::TempDir::new("orphan_cap");
        // `cap + 12` orphan-like folders. The `_Anchor` ones sort first but
        // enumerate last; reversing the production ordering flips which subset
        // survives the cap.
        const EARLY_IN_SORT_ORDER: usize = 12;
        let names = (0..EARLY_IN_SORT_ORDER)
            .map(|i| format!("_Anchor{i:03}"))
            .chain((0..cap).map(|i| format!("Zulu{i:03}")));
        for name in names {
            let dir = root.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("app.exe"), b"mz").unwrap();
        }

        let result = scan_orphans_in_roots(
            &[],
            &crate::ignore::IgnoreList::default(),
            vec![root.path().to_path_buf()],
        );
        let rows = result.items;

        assert_eq!(rows.len(), cap);
        assert_eq!(
            result.omitted, EARLY_IN_SORT_ORDER as u32,
            "candidates the cap dropped must be reported, not silently lost"
        );
        let paths: Vec<&str> = rows.iter().map(|it| it.path.as_str()).collect();
        let mut sorted = paths.clone();
        sorted.sort_by_key(|p| p.to_lowercase());
        assert_eq!(
            paths, sorted,
            "the reported subset must be in a stable order"
        );
        // The cap keeps the alphabetically-first folders, not whichever subset
        // the filesystem happened to enumerate first.
        assert!(
            paths.iter().any(|p| p.ends_with("_Anchor000")),
            "a folder that sorts first must survive the cap even though NTFS enumerates it last"
        );
        assert!(
            !paths.iter().any(|p| p.ends_with("Zulu079")),
            "a folder that sorts last must be the one the cap drops"
        );
        // Every reported row is authorized; a dropped candidate is not.
        for it in &rows {
            assert!(was_recent_orphan_path(&it.path), "{}", it.path);
        }
        assert!(!was_recent_orphan_path(
            &root.join("Zulu079").to_string_lossy()
        ));
    }

    #[test]
    fn recent_write_activity_includes_top_level_files() {
        let root = crate::test_support::TempDir::new("orphan_recent_file");
        let dir = root.join("App");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("app.log"), b"live").unwrap();
        assert_eq!(super::recent_write_age_days(&dir), Some(0));
    }

    #[test]
    fn recently_written_orphans_are_keep_class() {
        let _guard = crate::scan_allow::test_lock();
        let root = crate::test_support::TempDir::new("orphan_recent");
        let dir = root.join("FreshLeftover");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("app.exe"), b"mz").unwrap();

        let result = scan_orphans_in_roots(
            &[],
            &crate::ignore::IgnoreList::default(),
            vec![root.path().to_path_buf()],
        );
        let row = result
            .items
            .iter()
            .find(|it| it.path.ends_with("FreshLeftover"))
            .expect("fixture must be reported");
        assert_eq!(
            row.risk,
            RiskLevel::High,
            "a directory written moments ago is active data, not a plain leftover"
        );
        assert!(row.evidence.iter().any(|e| e.code == "orphan_recent"));
    }

    #[test]
    fn hidden_installed_products_never_gain_orphan_authorization() {
        let _guard = crate::scan_allow::test_lock();
        let root = std::env::temp_dir().join(format!(
            "remova-owned-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let product = root.join("OwnedProduct");
        std::fs::create_dir_all(&product).unwrap();
        std::fs::write(product.join("app.exe"), b"mz").unwrap();
        let path = product.to_string_lossy().into_owned();
        let mut owner = app("OwnedProduct", &path);
        owner.publisher = "OwnedVendor".into();
        owner.uninstall_string.clear();
        owner.quiet_uninstall_string.clear();
        let inventory = vec![owner];
        for ignore in [
            crate::ignore::IgnoreList::default(),
            crate::ignore::IgnoreList {
                names: vec!["OwnedProduct".into()],
                ..Default::default()
            },
            crate::ignore::IgnoreList {
                publishers: vec!["OwnedVendor".into()],
                ..Default::default()
            },
        ] {
            let mut visible = inventory.clone();
            crate::apps::filter_visible_apps(&mut visible, &ignore);
            assert!(visible.is_empty());
            let rows = scan_orphans_in_roots(&inventory, &ignore, vec![root.clone()]).items;
            assert!(rows.is_empty());
            assert!(!was_recent_orphan_path(&path));
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
