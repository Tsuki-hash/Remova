//! Toolchain / IDE audit (M4E.6, read-only) — evidence for "is this big
//! install still used?". Visual Studio family first: enumerate EVERY instance
//! (vswhere `-all`), probe workloads on the filesystem, and find project
//! consumers under user-chosen roots.
//!
//! The functional build probe is deliberately not implemented here: running a
//! compiler is a user-confirmed action with minutes of cost, and the
//! enumeration + consumer evidence answers most decisions. It stays on the
//! plan as a follow-up gated behind an explicit confirmation.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VsInstance {
    pub display_name: String,
    pub installation_path: String,
    pub installation_version: String,
    pub product_id: String,
    /// Filesystem workload probes (installer JSON does not list workloads).
    pub has_msvc: bool,
    pub has_msbuild: bool,
    pub has_ide: bool,
    #[serde(default)]
    pub size_kb: i64,
    #[serde(default)]
    pub size_capped: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ToolchainAuditResult {
    pub vswhere_available: bool,
    pub instances: Vec<VsInstance>,
    /// Read-only SDK presence probes: the tool resolved on PATH, or a stable
    /// "absent". Absence is only ever claimed from PATH resolution.
    #[serde(default)]
    pub sdks: Vec<SdkProbe>,
    /// Shared `C:\ProgramData\Package Cache` footprint (lower bound when
    /// capped): it backs repair/uninstall of every remaining instance and is
    /// only reclaimable when none are left.
    #[serde(default)]
    pub package_cache_kb: i64,
    #[serde(default)]
    pub package_cache_capped: bool,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub completeness: crate::scan_contract::ScanCompleteness,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SdkProbe {
    /// `dotnet` | `rustup` | `java`
    pub tool: String,
    pub present: bool,
    #[serde(default)]
    pub incomplete: bool,
    /// Resolved executable path (empty when the tool is absent from PATH).
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsumerHit {
    pub root: String,
    pub path: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ConsumerSearchResult {
    pub hits: Vec<ConsumerHit>,
    #[serde(default)]
    pub omitted: u32,
    #[serde(default)]
    pub completeness: crate::scan_contract::ScanCompleteness,
}

const CONSUMER_CAP: usize = 200;
const CONSUMER_DEPTH: usize = 7;
/// Hard ceiling on entries visited per search, so a huge tree cannot make the
/// bounded search effectively unbounded.
const CONSUMER_VISIT_BUDGET: usize = 200_000;

#[cfg(windows)]
fn vswhere_path() -> Option<std::path::PathBuf> {
    let root = crate::sysops::known_folder(&windows::Win32::UI::Shell::FOLDERID_ProgramFilesX86)?;
    Some(root.join(r"Microsoft Visual Studio\Installer\vswhere.exe"))
}

#[cfg(not(windows))]
fn vswhere_path() -> Option<std::path::PathBuf> {
    None
}

/// `is_dir` for directory workloads (MSVC/MSBuild); devenv.exe is a file, so
/// the IDE probe is an existence check — `is_dir` would always answer "no"
/// for every full IDE.
fn probe_path(instance: &str, rel: &str, want_file: bool) -> bool {
    if crate::scan_task::cancelled() {
        return false;
    }
    let joined = std::path::Path::new(instance).join(rel);
    if want_file {
        joined.is_file()
    } else {
        joined.is_dir()
    }
}

/// Prune names are matched against the lower-cased directory name, so every
/// entry here must be lower-case: `AppData` never matched and the search
/// descended into the whole profile AppData tree.
fn should_prune(name: &str) -> bool {
    matches!(
        name,
        "node_modules"
            | ".git"
            | "target"
            | ".venv"
            | "venv"
            | "cache"
            | "appdata"
            | ".cargo"
            | ".rustup"
    )
}

fn is_consumer_file(name_lower: &str) -> bool {
    name_lower.ends_with(".sln")
        || name_lower.ends_with(".csproj")
        || name_lower.ends_with(".vcxproj")
        || name_lower.ends_with(".fsproj")
        || name_lower.ends_with(".slnx")
        || name_lower.ends_with("cargo.toml")
}

/// Bounded consumer search: depth 7, prune dirs, cap hits, count the rest.
pub fn find_consumers(roots: &[String]) -> ConsumerSearchResult {
    use crate::scan_contract::{ScanCompleteness, ScanStatus};
    use std::collections::{HashSet, VecDeque};
    let mut result = ConsumerSearchResult::default();
    let mut directories = HashSet::new();
    let mut failed = Vec::new();
    let mut roots_scanned = 0u32;
    let mut visited = 0usize;
    let mut queue = VecDeque::new();
    let mut truncated = false;

    // Multi-source breadth first: an explicitly selected nested root is
    // always visited at depth zero, regardless of the order of the inputs.
    for root in roots.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if crate::scan_task::cancelled() {
            break;
        }
        queue.push_back((std::path::PathBuf::from(root), root, 0usize));
    }
    'search: while let Some((dir, root, depth)) = queue.pop_front() {
        if crate::scan_task::cancelled() {
            break;
        }
        let Ok(pins) = crate::fsutil::pin_local_scan_path(&dir) else {
            failed.push(dir.to_string_lossy().into_owned());
            continue;
        };
        #[cfg(windows)]
        let identity = pins.last().and_then(|pin| pin.file_identity().ok());
        #[cfg(not(windows))]
        let identity = Some(dir.clone());
        let Some(identity) = identity else {
            failed.push(dir.to_string_lossy().into_owned());
            continue;
        };
        if directories.contains(&identity) {
            continue;
        }
        let Ok(read) = std::fs::read_dir(&dir) else {
            failed.push(dir.to_string_lossy().into_owned());
            continue;
        };
        directories.insert(identity);
        if depth == 0 {
            roots_scanned += 1;
        }
        let mut incomplete = false;
        for entry in read {
            if visited >= CONSUMER_VISIT_BUDGET {
                truncated = true;
                break 'search;
            }
            if visited.is_multiple_of(256) && crate::scan_task::cancelled() {
                break 'search;
            }
            visited += 1;
            let Ok(entry) = entry else {
                incomplete = true;
                continue;
            };
            let Ok(meta) = entry.metadata() else {
                incomplete = true;
                continue;
            };
            if crate::fsutil::is_reparse_metadata(&meta) {
                continue;
            }
            let path = entry.path();
            let lower = entry.file_name().to_string_lossy().to_lowercase();
            if meta.is_dir() {
                if depth < CONSUMER_DEPTH && !should_prune(&lower) {
                    queue.push_back((path, root, depth + 1));
                }
            } else if meta.is_file() && is_consumer_file(&lower) {
                if result.hits.len() >= CONSUMER_CAP {
                    result.omitted += 1;
                } else {
                    result.hits.push(ConsumerHit {
                        root: root.to_owned(),
                        path: path.to_string_lossy().into_owned(),
                    });
                }
            }
        }
        if incomplete {
            failed.push(dir.to_string_lossy().into_owned());
        }
    }
    result.hits.sort_by(|a, b| a.path.cmp(&b.path));
    result.completeness = ScanCompleteness {
        roots_scanned,
        status: if crate::scan_task::cancelled() {
            ScanStatus::Cancelled
        } else if !failed.is_empty() || truncated || result.omitted > 0 {
            ScanStatus::Partial
        } else {
            ScanStatus::Complete
        },
        failed_roots: failed,
    };
    result
}

/// The SDK audit reports the resolved local file without starting it.
#[cfg(windows)]
fn probe_sdk(tool: &str, dirs: impl IntoIterator<Item = std::path::PathBuf>) -> SdkProbe {
    let executable = format!("{tool}.exe");
    let mut unreadable = false;
    let found = dirs
        .into_iter()
        .take_while(|_| !crate::scan_task::cancelled())
        .find_map(|dir| {
            let candidate = dir.join(&executable);
            match crate::fsutil::pin_local_scan_path(&candidate).and_then(|pins| {
                let leaf = pins
                    .last()
                    .ok_or_else(|| std::io::Error::other("missing leaf"))?;
                crate::fsutil::pin_metadata(leaf)
            }) {
                Ok(metadata) => metadata.is_file().then_some(candidate),
                Err(error) => {
                    unreadable |= error.kind() != std::io::ErrorKind::NotFound;
                    None
                }
            }
        });
    SdkProbe {
        tool: tool.into(),
        incomplete: found.is_none() && unreadable,
        present: found.is_some(),
        detail: found
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
    }
}

fn pin_vswhere(
    path: Option<std::path::PathBuf>,
) -> Result<(std::path::PathBuf, Vec<crate::fsutil::DirPin>), &'static str> {
    let path = path.ok_or("vswhere_failed")?;
    let pins = crate::fsutil::pin_local_scan_path(&path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            "vswhere_missing"
        } else {
            "vswhere_failed"
        }
    })?;
    path.is_file()
        .then_some((path, pins))
        .ok_or("vswhere_failed")
}

/// Read-only Visual Studio family audit. Notes carry the evidence quality.
pub fn audit_toolchains() -> ToolchainAuditResult {
    let mut result = ToolchainAuditResult::default();
    if crate::scan_task::cancelled() {
        result.completeness = crate::scan_contract::ScanCompleteness::cancelled(0);
        return result;
    }
    #[cfg(windows)]
    {
        let path = std::env::var_os("PATH").unwrap_or_default();
        result.sdks = ["dotnet", "rustup", "java"]
            .into_iter()
            .map(|tool| probe_sdk(tool, std::env::split_paths(&path)))
            .collect();
        for sdk in result.sdks.iter().filter(|probe| probe.incomplete) {
            result
                .completeness
                .failed_roots
                .push(format!("sdk:{}", sdk.tool));
        }
        if crate::scan_task::cancelled() {
            result.completeness = crate::scan_contract::ScanCompleteness::cancelled(0);
            return result;
        }
    }
    let (vswhere, _vswhere_pins) = match pin_vswhere(vswhere_path()) {
        Ok(found) => found,
        Err(reason) => {
            result.notes.push(reason.into());
            result.completeness.status = crate::scan_contract::ScanStatus::Partial;
            result.completeness.failed_roots.push("vswhere".into());
            return result;
        }
    };
    // The binary resolved: the audit can enumerate instances. Without this the
    // panel showed the "vswhere missing" warning even next to a full list.
    let mut vswhere_cmd = std::process::Command::new(&vswhere);
    vswhere_cmd
        .current_dir(vswhere.parent().expect("VS installer directory"))
        .env_remove("PATH")
        .args(["-all", "-prerelease", "-products", "*", "-format", "json"]);
    let output = crate::bounded_cmd::run_bounded(
        vswhere_cmd,
        crate::bounded_cmd::PROBE_TIMEOUT,
        crate::bounded_cmd::PROBE_OUTPUT_CAP,
    );
    let stopped = || ToolchainAuditResult {
        completeness: crate::scan_contract::ScanCompleteness::cancelled(0),
        ..Default::default()
    };
    if crate::scan_task::cancelled() {
        return stopped();
    }
    let (vs_stdout, vs_success, vs_code) = match output {
        crate::bounded_cmd::BoundedOutput::Finished {
            status_code,
            success,
            stdout,
            ..
        } => (stdout, success, status_code),
        crate::bounded_cmd::BoundedOutput::TimedOut => {
            result.notes.push("vswhere_timeout".into());
            result.completeness.status = crate::scan_contract::ScanStatus::Partial;
            result.completeness.failed_roots.push("vswhere".into());
            return result;
        }
        crate::bounded_cmd::BoundedOutput::Failed(_) => {
            result.notes.push("vswhere_failed".into());
            result.completeness.status = crate::scan_contract::ScanStatus::Partial;
            result.completeness.failed_roots.push("vswhere".into());
            return result;
        }
    };
    if !vs_success {
        result
            .notes
            .push(format!("vswhere_exit:{}", vs_code.unwrap_or(-1)));
        result.completeness.status = crate::scan_contract::ScanStatus::Partial;
        result.completeness.failed_roots.push("vswhere".into());
        return result;
    }
    result.completeness.roots_scanned += 1;
    #[derive(serde::Deserialize)]
    struct VsWhereInstance {
        #[serde(rename = "displayName")]
        display_name: Option<String>,
        #[serde(rename = "installationPath")]
        installation_path: Option<String>,
        #[serde(rename = "installationVersion")]
        installation_version: Option<String>,
        #[serde(rename = "productId")]
        product_id: Option<String>,
    }
    let parsed: Vec<VsWhereInstance> = match serde_json::from_str(&vs_stdout) {
        Ok(list) => list,
        Err(e) => {
            result.notes.push(format!("vswhere_parse:{e}"));
            result.completeness.status = crate::scan_contract::ScanStatus::Partial;
            result.completeness.failed_roots.push("vswhere".into());
            return result;
        }
    };
    // Only flag the tool as available after it has actually answered — a
    // vswhere that resolved but failed to run would leave the flag true with
    // zero instances, and the panel would show a contradictory "no instances
    // found" alongside the failure notice.
    result.vswhere_available = true;
    for instance in parsed {
        if crate::scan_task::cancelled() {
            return stopped();
        }
        let path = instance.installation_path.unwrap_or_default();
        if path.is_empty() {
            continue;
        }
        let (size_kb, size_capped) =
            crate::dirsize::walk_size_kb_capped(std::path::Path::new(&path));
        if crate::scan_task::cancelled() {
            return stopped();
        }
        result.instances.push(VsInstance {
            display_name: instance
                .display_name
                .unwrap_or_else(|| "Visual Studio".into()),
            installation_path: path.clone(),
            installation_version: instance.installation_version.unwrap_or_default(),
            product_id: instance.product_id.unwrap_or_default(),
            has_msvc: probe_path(&path, r"VC\Tools\MSVC", false),
            has_msbuild: probe_path(&path, r"MSBuild\Current\Bin", false),
            has_ide: probe_path(&path, r"Common7\IDE\devenv.exe", true),
            size_kb,
            size_capped,
        });
    }
    if crate::scan_task::cancelled() {
        return stopped();
    }
    // M4E.6 acceptance: the shared Package Cache backs repair/modify/uninstall
    // of EVERY remaining instance — report its footprint (a capped walk is a
    // lower bound, marked as such) so "drop the IDE" can be weighed against a
    // tight drive. Only reclaimable when no instance is left.
    let (cache_kb, cache_capped) =
        crate::dirsize::walk_size_kb_capped(std::path::Path::new(r"C:\ProgramData\Package Cache"));
    if crate::scan_task::cancelled() {
        return stopped();
    }
    result.package_cache_kb = cache_kb;
    result.package_cache_capped = cache_capped;
    result.completeness.status = if result.completeness.failed_roots.is_empty() {
        crate::scan_contract::ScanStatus::Complete
    } else {
        crate::scan_contract::ScanStatus::Partial
    };
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_toolchain_check_skips_workload_probes() {
        let tmp = crate::test_support::TempDir::new("tool-probe-stop");
        let path = tmp.path().to_str().unwrap();
        std::fs::write(tmp.join("fixture.exe"), b"metadata").unwrap();
        tmp.subdir("fixture");
        let probes = || {
            [
                probe_path(path, "fixture.exe", true),
                probe_path(path, "fixture", false),
            ]
        };
        assert_eq!(probes(), [true, true]);
        let id = crate::scan_task::begin().unwrap();
        let mut visited = None;
        let result = crate::scan_task::run(id, || {
            crate::scan_task::cancel(id).unwrap();
            visited = Some(probes());
        });
        assert_eq!(result.unwrap_err(), "scan:cancelled");
        assert_eq!(visited, Some([false, false]));
    }

    #[cfg(windows)]
    #[test]
    fn locked_sdk_is_distinct_from_missing_and_retries_without_execution() {
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = crate::test_support::TempDir::new("sdk-state");
        let dir = tmp.path().to_owned();
        let other = tmp.subdir("also");
        let path = dir.join("dotnet.exe");
        let check = || serde_json::to_value(probe_sdk("dotnet", [dir.clone()])).unwrap();
        let missing = check();
        assert_eq!(missing["present"], false);
        assert_ne!(missing["incomplete"], true);
        std::fs::write(&path, b"not a program").unwrap();
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        let busy = check();
        std::fs::write(other.join("dotnet.exe"), b"metadata only").unwrap();
        let later = probe_sdk("dotnet", [dir.clone(), other.clone()]);
        assert!(later.present);
        assert_eq!(
            std::path::Path::new(&later.detail),
            other.join("dotnet.exe")
        );
        drop(lock);
        let found = check();
        assert_eq!(found["present"], true);
        assert_ne!(found["incomplete"], true);
        eprintln!(
            "sdk missing={missing} occupied={busy} found={}",
            found["present"]
        );
        assert_eq!(busy["present"], false);
        assert_eq!(busy["incomplete"], true);
    }

    #[cfg(windows)]
    #[test]
    fn only_an_absent_executable_reports_vswhere_missing() {
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = crate::test_support::TempDir::new("probe-state");
        let path = tmp.path().join("probe.exe");
        let check = || pin_vswhere(Some(path.clone()));
        assert_eq!(pin_vswhere(None).err(), Some("vswhere_failed"));
        assert_eq!(
            pin_vswhere(Some(tmp.path().into())).err(),
            Some("vswhere_failed")
        );
        assert_eq!(check().err(), Some("vswhere_missing"));
        std::fs::write(&path, b"metadata fixture").unwrap();
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert_eq!(check().err(), Some("vswhere_failed"));
        drop(lock);
        let (found, pins) = check().unwrap();
        assert_eq!(found, path);
        assert!(!pins.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn sdk_probe_reports_local_path_without_running_it() {
        let tmp = crate::test_support::TempDir::new("sdk-probe");
        let candidate = tmp.path().join("dotnet.exe");
        std::fs::write(&candidate, b"metadata fixture").unwrap();
        let sdk = probe_sdk("dotnet", [std::path::PathBuf::from("."), tmp.path().into()]);
        assert!(sdk.present);
        assert_eq!(std::path::Path::new(&sdk.detail), candidate);
        let missing = probe_sdk("java", [tmp.path().into()]);
        assert!(!missing.present);
        assert!(missing.detail.is_empty());
    }

    #[test]
    fn consumer_prune_list_blocks_dependency_and_vcs_dirs() {
        for name in ["node_modules", ".git", "target", ".venv", "appdata"] {
            assert!(should_prune(name), "{name} must be pruned");
        }
        assert!(!should_prune("projects"));
    }

    #[cfg(windows)]
    #[test]
    fn consumer_search_is_unique_for_overlapping_roots_in_both_orders() {
        let tmp = crate::test_support::TempDir::new("tool-overlap");
        let sub = tmp.subdir("Inner");
        let outside = tmp.join("Sibling.sln");
        std::fs::write(&outside, b"project").unwrap();
        for i in 0..105 {
            std::fs::write(sub.join(format!("p{i}.sln")), b"project").unwrap();
        }
        let root = tmp.path().display().to_string();
        let child = sub.display().to_string();
        for input in [
            vec![root.clone(), child.clone(), root.clone()],
            vec![child.clone(), root.clone(), child.clone()],
        ] {
            let result = find_consumers(&input);
            assert_eq!(result.hits.len(), 106);
            assert_eq!(result.omitted, 0);
            assert_eq!(
                result
                    .hits
                    .iter()
                    .map(|hit| &hit.path)
                    .collect::<std::collections::HashSet<_>>()
                    .len(),
                106
            );
            assert_eq!(
                result.completeness.status,
                crate::scan_contract::ScanStatus::Complete
            );
        }
        for i in 105..205 {
            std::fs::write(sub.join(format!("p{i}.sln")), b"project").unwrap();
        }
        let result = find_consumers(&[root, child]);
        assert_eq!(result.hits.len(), CONSUMER_CAP);
        assert_eq!(result.omitted, 6);
        assert_eq!(
            result.completeness.status,
            crate::scan_contract::ScanStatus::Partial
        );
    }

    #[test]
    fn consumer_search_bounds_hits_and_reports_omitted() {
        let tmp = crate::test_support::TempDir::new("tool-audit");
        let root = tmp.path().to_string_lossy().into_owned();
        for i in 0..5 {
            std::fs::write(tmp.path().join(format!("p{i}.sln")), b"sln").unwrap();
        }
        std::fs::create_dir_all(tmp.path().join("node_modules").join("deep")).unwrap();
        std::fs::write(
            tmp.path()
                .join("node_modules")
                .join("deep")
                .join("nested.sln"),
            b"hidden",
        )
        .unwrap();
        let result = find_consumers(&[root]);
        assert_eq!(result.hits.len(), 5, "pruned dir must not be searched");
        assert_eq!(result.omitted, 0);
        assert_eq!(
            result.completeness.status,
            crate::scan_contract::ScanStatus::Complete
        );
    }

    #[test]
    fn consumer_search_marks_missing_roots_partial() {
        let result = find_consumers(&[r"C:\definitely-not-a-root-xyz".into()]);
        assert_eq!(
            result.completeness.status,
            crate::scan_contract::ScanStatus::Partial
        );
        assert_eq!(result.completeness.failed_roots.len(), 1);
    }
}
