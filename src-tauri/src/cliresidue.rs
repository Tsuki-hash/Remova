//! CLI residue diagnostics (M4E.4, read-only) — the evidence around global CLI
//! packages: prefix roots, shim files, empty scope dirs, PATH entries and the
//! user's `.npmrc` keys that mention them.
//!
//! Credential safety: `.npmrc` values that look like tokens or carry URL
//! credentials are never included — only the key name and a redacted flag.
//! PATH is read from the persisted Machine/User values, never the current
//! process snapshot.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliResidueEntry {
    /// `npm` | `pnpm` | `yarn`
    pub manager: String,
    /// `prefix_root` | `shim` | `shim_orphan` | `empty_scope_dir` |
    /// `path_entry` | `npmrc_key`
    pub kind: String,
    /// Name: shim stem, scope name, or the .npmrc key.
    pub name: String,
    /// Safe detail (a path or host); never a credential value.
    pub detail: String,
    /// True when the value would carry a credential and was redacted.
    pub redacted: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CliResidueReport {
    pub entries: Vec<CliResidueEntry>,
    #[serde(default)]
    pub completeness: crate::scan_contract::ScanCompleteness,
}

const SECRET_KEY_MARKERS: &[&str] = &[
    "token",
    "authtoken",
    "_auth",
    "password",
    "passwd",
    "secret",
    "certfile",
    "keyfile",
];

/// True when a `.npmrc` key names a credential-bearing setting.
fn is_secret_key(key_lower: &str) -> bool {
    SECRET_KEY_MARKERS.iter().any(|m| key_lower.contains(m))
}

/// Return only the origin of a valid HTTP(S) registry URL.
fn redact_registry_url(raw: &str) -> Option<String> {
    let raw = raw.trim().trim_matches(['"', '\'']);
    let (scheme, _) = raw.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let url = tauri::Url::parse(raw).ok()?;
    let host = url.host_str()?;
    let port = url
        .port()
        .map_or_else(String::new, |port| format!(":{port}"));
    Some(format!("{}://{host}{port}", url.scheme()))
}

fn read_npmrc_evidence(path: &Path, failed_roots: &mut Vec<String>) -> Option<String> {
    match crate::fsutil::read_local_scan_text(path) {
        Ok(raw) => Some(raw),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => {
            failed_roots.push("npm: .npmrc unreadable or over the scan limit".into());
            None
        }
    }
}

/// True when an expanded `.npmrc` value still looks credential-bearing after
/// environment expansion (`${VAR}` / `%VAR%` may resolve to a secret). A URL
/// with `@` may carry userinfo credentials.
fn value_looks_secret(expanded: &str) -> bool {
    let lower = expanded.to_lowercase();
    SECRET_KEY_MARKERS.iter().any(|m| lower.contains(m))
        || lower.contains("://") && expanded.contains('@')
}

fn npmrc_detail(key: &str, raw: &str) -> Option<String> {
    if is_secret_key(key) {
        return None;
    }
    let value = crate::cliglobals::expand_vars_with(
        raw.trim().trim_matches(['"', '\'']),
        NPMRC_FIELD_BYTES,
        |variable| {
            [
                "APPDATA",
                "LOCALAPPDATA",
                "USERPROFILE",
                "HOME",
                "PROGRAMFILES",
                "PROGRAMFILES(X86)",
                "SYSTEMDRIVE",
                "TEMP",
                "TMP",
            ]
            .iter()
            .any(|name| variable.eq_ignore_ascii_case(name))
            .then(|| std::env::var_os(variable))
            .flatten()
        },
    )?;
    if value.contains('%') || value.contains("${") || value_looks_secret(&value) {
        return None;
    }
    if key == "registry" || key.ends_with(":registry") {
        redact_registry_url(&value)
    } else if matches!(key, "prefix" | "store-dir" | "global-bin-dir")
        && crate::fsutil::is_local_drive_path(&value)
    {
        Some(value)
    } else {
        None
    }
}

/// Extract the exe path a shim/`Applications`-style command string points at:
/// the first quoted token, else the first whitespace-delimited token.
pub fn command_exe_path(command: &str) -> Option<String> {
    let command = command.trim();
    if let Some(rest) = command.strip_prefix('"') {
        let end = rest.find('"')?;
        let path = rest[..end].trim();
        return if path.is_empty() {
            None
        } else {
            Some(path.into())
        };
    }
    let token = command.split_whitespace().next()?;
    if token.len() < 4 {
        return None;
    }
    Some(token.into())
}

/// Command names the global tree's package.json `bin` fields can prove:
/// package dir names plus explicit bin map keys. A shim whose stem appears
/// here is alive even when its package is scoped or renamed.
const RESIDUE_DIRECTORY_BUDGET: usize = 12_000;
const RESIDUE_DIRECTORY_LIMIT: usize = 2_500;
const RESIDUE_RESULT_LIMIT: usize = 500;
const RESIDUE_RESULT_BYTES: usize = 1024 * 1024;
const NPMRC_FIELD_BYTES: usize = 8 * 1024;
const RESIDUE_MANIFEST_BYTES: usize = 8 * 1024 * 1024;
const RESIDUE_COMMAND_LIMIT: usize = 16_384;
const RESIDUE_COMMAND_BYTES: usize = 1024 * 1024;

struct ResidueBudget {
    remaining: usize,
    manifest_bytes: usize,
    command_limit: usize,
    command_bytes: usize,
    incomplete: bool,
    result_bytes: usize,
    result_capped: bool,
}

impl ResidueBudget {
    fn new(remaining: usize) -> Self {
        Self {
            remaining,
            manifest_bytes: RESIDUE_MANIFEST_BYTES,
            command_limit: RESIDUE_COMMAND_LIMIT,
            command_bytes: RESIDUE_COMMAND_BYTES,
            incomplete: false,
            result_bytes: RESIDUE_RESULT_BYTES,
            result_capped: false,
        }
    }

    fn read_dir(&mut self, path: &Path) -> std::io::Result<(crate::fsutil::LocalScanDir, bool)> {
        let (entries, capped) = crate::fsutil::read_local_scan_dir_capped(
            path,
            self.remaining.min(RESIDUE_DIRECTORY_LIMIT),
        )?;
        self.remaining -= entries.size_hint().0;
        self.incomplete |= capped;
        Ok((entries, capped))
    }

    fn add_command(&mut self, out: &mut HashSet<String>, command: &str) -> Option<()> {
        let command = command.to_lowercase();
        if out.contains(&command) {
            return Some(());
        }
        if self.command_limit == 0 || self.command_bytes < command.len() {
            self.incomplete = true;
            return None;
        }
        self.command_limit -= 1;
        self.command_bytes -= command.len();
        out.insert(command);
        Some(())
    }

    fn read_manifest(&mut self, path: &Path) -> Option<String> {
        if self.manifest_bytes == 0 {
            self.incomplete = true;
            return None;
        }
        let limit = self.manifest_bytes.min(1024 * 1024);
        let raw = crate::fsutil::read_local_scan_text_with_limit(path, limit).ok();
        self.incomplete |= raw.is_none() && limit == self.manifest_bytes;
        self.manifest_bytes -= raw.as_ref().map_or(limit, String::len);
        raw
    }
}

fn add_package_bins(
    dir: &Path,
    out: &mut HashSet<String>,
    budget: &mut ResidueBudget,
) -> Option<()> {
    let raw = budget.read_manifest(&dir.join("package.json"))?;
    let manifest: serde_json::Value = serde_json::from_str(&raw).ok()?;
    match manifest.as_object()?.get("bin") {
        Some(serde_json::Value::String(_)) => {
            let name = manifest.get("name")?.as_str()?.rsplit('/').next()?;
            budget.add_command(out, name)?;
        }
        Some(serde_json::Value::Object(map)) if map.values().all(|value| value.is_string()) => {
            for command in map.keys() {
                if crate::scan_task::cancelled() {
                    return None;
                }
                budget.add_command(out, command)?;
            }
        }
        None => {}
        _ => return None,
    }
    Some(())
}

fn package_bin_names(prefix: &Path, budget: &mut ResidueBudget) -> Option<HashSet<String>> {
    let nm = prefix.join("node_modules");
    let (read, capped) = budget.read_dir(&nm).ok()?;
    if capped {
        return None;
    }
    let mut out = HashSet::new();
    for entry in read {
        if crate::scan_task::cancelled() {
            return None;
        }
        let entry = entry.ok()?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let _pins = crate::fsutil::pin_local_scan_path(&entry.path()).ok()?;
        if !entry.file_type().ok()?.is_dir() {
            continue;
        }
        if name.starts_with('@') {
            let (scope, capped) = budget.read_dir(&entry.path()).ok()?;
            if capped {
                return None;
            }
            for scoped in scope {
                if crate::scan_task::cancelled() {
                    return None;
                }
                let scoped = scoped.ok()?;
                let _pins = crate::fsutil::pin_local_scan_path(&scoped.path()).ok()?;
                if scoped.file_type().ok()?.is_dir() {
                    add_package_bins(&scoped.path(), &mut out, budget)?;
                }
            }
        } else {
            add_package_bins(&entry.path(), &mut out, budget)?;
            budget.add_command(&mut out, &name)?;
        }
    }
    Some(out)
}

fn npm_shim_stem(name: &str) -> Option<&str> {
    let (stem, ext) = name.rsplit_once('.')?;
    (ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("ps1")).then_some(stem)
}

/// True when a shim stem matches no bin evidence in the global tree. An
/// unreadable tree never claims orphan (fail closed).
#[cfg(test)]
fn shim_target_missing(prefix: &Path, stem: &str) -> bool {
    package_bin_names(prefix, &mut ResidueBudget::new(RESIDUE_DIRECTORY_BUDGET))
        .map(|bins| !bins.contains(&stem.to_lowercase()))
        .unwrap_or(false)
}

fn push(out: &mut Vec<CliResidueEntry>, budget: &mut ResidueBudget, entry: CliResidueEntry) {
    if out.len() >= RESIDUE_RESULT_LIMIT {
        budget.result_capped = true;
        return;
    }
    // Account for JSON escaping and the separator between rows.
    let bytes = serde_json::to_vec(&entry)
        .expect("residue entries serialize")
        .len()
        + 1;
    if bytes > budget.result_bytes {
        budget.result_capped = true;
        return;
    }
    budget.result_bytes -= bytes;
    out.push(entry);
}

/// Read the persisted Machine/User PATH and report entries that match a
/// manager root. Bounded reads via `regscan::read_string`.
fn path_entries_for(
    out: &mut Vec<CliResidueEntry>,
    budget: &mut ResidueBudget,
    manager: &str,
    root_lower: &str,
) {
    for (alias, key) in [
        (
            "Machine",
            r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
        ),
        ("User", r"HKCU\Environment"),
    ] {
        let Some(path_value) = crate::regscan::read_string(key, "Path") else {
            continue;
        };
        for segment in path_value.split(';') {
            let segment = segment.trim();
            if segment.is_empty() {
                continue;
            }
            let expanded = crate::regops::expand_env_string(segment);
            if expanded
                .to_lowercase()
                .replace('/', "\\")
                .starts_with(root_lower)
            {
                push(
                    out,
                    budget,
                    CliResidueEntry {
                        manager: manager.into(),
                        kind: "path_entry".into(),
                        name: alias.to_string(),
                        detail: expanded,
                        redacted: false,
                    },
                );
            }
        }
    }
}

/// Collect residue entries over the same injected roots the inventory uses.
pub fn scan_residue_with(roots: &crate::cliglobals::CliRoots) -> CliResidueReport {
    let mut entries = Vec::new();
    let mut budget = ResidueBudget::new(RESIDUE_DIRECTORY_BUDGET);
    let mut roots_scanned = 0u32;
    let mut failed_roots = Vec::new();
    if crate::scan_task::cancelled() {
        return CliResidueReport {
            completeness: crate::scan_contract::ScanCompleteness::cancelled(0),
            entries,
        };
    }

    // npm: prefix root, shims, empty scope dirs, PATH, npmrc keys.
    // A root that could not be resolved leaves no npm evidence at all. The
    // package list reports that source as not scanned; without the same word
    // here the diagnostics looked complete over an empty branch.
    if let Some(reason) = &roots.npm_unresolved {
        failed_roots.push(reason.clone());
    }
    if let Some(npm) = roots.npm_prefix.as_deref() {
        if let Ok(_npm_pins) = crate::fsutil::pin_local_scan_path(npm) {
            if !crate::fsutil::local_scan_is_dir(npm) {
                failed_roots.push("npm".into());
            } else {
                roots_scanned += 1;
                push(
                    &mut entries,
                    &mut budget,
                    CliResidueEntry {
                        manager: "npm".into(),
                        kind: "prefix_root".into(),
                        name: "npm".into(),
                        detail: npm.to_string_lossy().into_owned(),
                        redacted: false,
                    },
                );
                let nm = npm.join("node_modules");
                // One evidence snapshot per prefix, not a full tree walk per shim.
                // An unreadable descendant is unknown and cannot prove an orphan.
                let bins = package_bin_names(npm, &mut budget);
                if bins.is_none() {
                    failed_roots.push("npm: package evidence incomplete".into());
                }
                if let Ok((read, _)) = budget.read_dir(npm) {
                    for entry in read {
                        let entry = match entry {
                            Ok(entry) => entry,
                            Err(_) => {
                                failed_roots.push("npm: child unreadable".into());
                                continue;
                            }
                        };
                        // Cancel lands between packages: large global trees must
                        // not outlive an abandoned scan.
                        if crate::scan_task::cancelled() {
                            return CliResidueReport {
                                entries,
                                completeness: crate::scan_contract::ScanCompleteness::cancelled(
                                    roots_scanned,
                                ),
                            };
                        }
                        if entry.file_type().is_ok_and(|t| t.is_dir()) {
                            // `prefix` holds command shims and the
                            // `node_modules` tree; an ordinary directory here is
                            // not an npm package. Package manifests are checked
                            // under `node_modules` below.
                            continue;
                        }
                        let name = entry.file_name().to_string_lossy().into_owned();
                        if let Some(stem) = npm_shim_stem(&name) {
                            let kind = if bins
                                .as_ref()
                                .is_some_and(|bins| !bins.contains(&stem.to_lowercase()))
                            {
                                "shim_orphan"
                            } else {
                                "shim"
                            };
                            push(
                                &mut entries,
                                &mut budget,
                                CliResidueEntry {
                                    manager: "npm".into(),
                                    kind: kind.into(),
                                    name: stem.to_owned(),
                                    detail: entry.path().to_string_lossy().into_owned(),
                                    redacted: false,
                                },
                            );
                        }
                    }
                } else {
                    failed_roots.push("npm: prefix unreadable".into());
                }
                if let Ok((read, _)) = budget.read_dir(&nm) {
                    for entry in read {
                        if crate::scan_task::cancelled() {
                            break;
                        }
                        let entry = match entry {
                            Ok(entry) => entry,
                            Err(_) => {
                                failed_roots.push("npm: child unreadable".into());
                                continue;
                            }
                        };
                        let name = entry.file_name().to_string_lossy().into_owned();
                        if !name.starts_with('@') {
                            // An unscoped package directory under `node_modules`
                            // must carry a manifest; without one it is a broken
                            // install, not a working package.
                            if !name.starts_with('.') && entry.file_type().is_ok_and(|t| t.is_dir())
                            {
                                let manifest = entry.path().join("package.json");
                                if matches!(
                                    crate::fsutil::local_scan_file_exists(&manifest),
                                    Ok(false)
                                ) {
                                    push(
                                        &mut entries,
                                        &mut budget,
                                        CliResidueEntry {
                                            manager: "npm".into(),
                                            kind: "pkg_no_manifest".into(),
                                            name,
                                            detail: entry.path().to_string_lossy().into_owned(),
                                            redacted: false,
                                        },
                                    );
                                }
                            }
                            continue;
                        }
                        let Ok((scope_read, scope_capped)) = budget.read_dir(&entry.path()) else {
                            failed_roots.push("npm: scope unreadable".into());
                            continue;
                        };
                        let empty = !scope_capped && scope_read.size_hint().0 == 0;
                        for scoped in scope_read {
                            if crate::scan_task::cancelled() {
                                break;
                            }
                            let scoped = match scoped {
                                Ok(scoped) => scoped,
                                Err(_) => {
                                    failed_roots.push("npm: scoped child unreadable".into());
                                    continue;
                                }
                            };
                            let scoped_name = scoped.file_name().to_string_lossy().into_owned();
                            if scoped_name.starts_with('.') {
                                continue;
                            }
                            // A package directory without package.json is not a
                            // working package: leftover or a broken install.
                            let manifest = scoped.path().join("package.json");
                            if matches!(crate::fsutil::local_scan_file_exists(&manifest), Ok(false))
                            {
                                push(
                                    &mut entries,
                                    &mut budget,
                                    CliResidueEntry {
                                        manager: "npm".into(),
                                        kind: "pkg_no_manifest".into(),
                                        name: format!("{name}/{scoped_name}"),
                                        detail: scoped.path().to_string_lossy().into_owned(),
                                        redacted: false,
                                    },
                                );
                            }
                        }
                        if empty {
                            push(
                                &mut entries,
                                &mut budget,
                                CliResidueEntry {
                                    manager: "npm".into(),
                                    kind: "empty_scope_dir".into(),
                                    name,
                                    detail: entry.path().to_string_lossy().into_owned(),
                                    redacted: false,
                                },
                            );
                        }
                    }
                } else {
                    failed_roots.push("npm: node_modules unreadable".into());
                }
                let root_lower = npm.to_string_lossy().to_lowercase().replace('/', "\\");
                path_entries_for(
                    &mut entries,
                    &mut budget,
                    "npm",
                    root_lower.trim_end_matches('\\'),
                );
            }
        } else {
            failed_roots.push("npm".into());
        }
    }

    // pnpm/yarn roots: prefix-only visibility (shims already in the inventory).
    for (manager, root) in [
        ("pnpm", roots.pnpm_home.as_deref()),
        ("yarn", roots.yarn_global.as_deref()),
    ] {
        if let Some(root) = root {
            if let Ok(_pins) = crate::fsutil::pin_local_scan_path(root) {
                if !crate::fsutil::local_scan_is_dir(root) {
                    failed_roots.push(manager.into());
                } else {
                    roots_scanned += 1;
                    push(
                        &mut entries,
                        &mut budget,
                        CliResidueEntry {
                            manager: manager.into(),
                            kind: "prefix_root".into(),
                            name: manager.into(),
                            detail: root.to_string_lossy().into_owned(),
                            redacted: false,
                        },
                    );
                }
            } else {
                failed_roots.push(manager.into());
            }
        }
    }

    // .npmrc keys — key names only; secret values never leave this module.
    if let Some(npmrc) = crate::cliglobals::npmrc_path() {
        if let Some(raw) = read_npmrc_evidence(&npmrc, &mut failed_roots) {
            for line in raw.lines() {
                let line = line.trim().trim_start_matches('\u{feff}');
                if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                    continue;
                }
                let Some((key, value)) = line.split_once('=') else {
                    continue;
                };
                let key = key.trim();
                if key.len() > NPMRC_FIELD_BYTES {
                    budget.result_capped = true;
                    continue;
                }
                let key_lower = key.to_lowercase();
                let interesting = ["prefix", "registry", "global-bin-dir", "store-dir"]
                    .iter()
                    .any(|k| key_lower == *k || key_lower.ends_with(k))
                    || is_secret_key(&key_lower);
                if !interesting {
                    continue;
                }
                if value.len() > NPMRC_FIELD_BYTES {
                    budget.result_capped = true;
                    continue;
                }
                let detail = npmrc_detail(&key_lower, value);
                let redacted = detail.is_none();
                push(
                    &mut entries,
                    &mut budget,
                    CliResidueEntry {
                        manager: "npm".into(),
                        kind: "npmrc_key".into(),
                        name: key.to_string(),
                        detail: detail.unwrap_or_else(|| "<redacted>".into()),
                        redacted,
                    },
                );
            }
        }
    }

    if budget.incomplete {
        failed_roots.push("CLI residue: evidence scan limit reached".into());
    }
    if budget.result_capped {
        failed_roots.push("CLI residue: result limit reached".into());
    }
    let completeness = if crate::scan_task::cancelled() {
        crate::scan_contract::ScanCompleteness::cancelled(roots_scanned)
    } else if failed_roots.is_empty() {
        crate::scan_contract::ScanCompleteness {
            status: crate::scan_contract::ScanStatus::Complete,
            roots_scanned,
            failed_roots,
        }
    } else {
        crate::scan_contract::ScanCompleteness::partial(roots_scanned, failed_roots)
    };
    CliResidueReport {
        entries,
        completeness,
    }
}

pub fn scan_cli_residue() -> CliResidueReport {
    scan_residue_with(&crate::cliglobals::roots_from_env())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn residue_result_budget_includes_escaped_json_and_reports_omissions() {
        let entry = || CliResidueEntry {
            manager: "npm".into(),
            kind: "npmrc_key".into(),
            name: "registry".into(),
            detail: "\t".repeat(128),
            redacted: false,
        };
        let mut budget = ResidueBudget::new(1);
        budget.result_bytes = serde_json::to_vec(&entry()).unwrap().len() + 1;
        let mut out = Vec::new();
        push(&mut out, &mut budget, entry());
        assert!(!budget.result_capped);
        push(&mut out, &mut budget, entry());
        assert!(budget.result_capped);
        assert_eq!(out.len(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn exhausted_residue_budget_cannot_prove_a_missing_command() {
        let temp = crate::test_support::TempDir::new("cli_residue_budget");
        let scope = temp.subdir("node_modules/@team");
        std::fs::create_dir(scope.join("tool")).unwrap();
        std::fs::write(
            scope.join("tool/package.json"),
            br#"{"name":"tool","bin":{"run":"index.js"}}"#,
        )
        .unwrap();
        let mut budget = ResidueBudget::new(1);
        assert!(package_bin_names(temp.path(), &mut budget).is_none());
        assert!(budget.incomplete);
    }

    #[cfg(windows)]
    #[test]
    fn cumulative_cli_manifest_and_command_limits_fail_closed() {
        let tmp = crate::test_support::TempDir::new("cli-command-budgets");
        let manifest = br#"{"bin":{"cmd":"index.js"}}"#;
        for name in ["alpha", "beta"] {
            let package = tmp.subdir(&format!("node_modules/{name}"));
            std::fs::write(package.join("package.json"), manifest).unwrap();
        }
        let mut bytes = ResidueBudget::new(16);
        bytes.manifest_bytes = 2 * manifest.len() - 1;
        assert!(package_bin_names(tmp.path(), &mut bytes).is_none());
        assert!(bytes.incomplete);
        let mut names = ResidueBudget::new(16);
        names.command_limit = 2;
        assert!(package_bin_names(tmp.path(), &mut names).is_none());
        assert!(names.incomplete);
        let mut retained = ResidueBudget::new(16);
        retained.command_bytes = 3;
        assert!(package_bin_names(tmp.path(), &mut retained).is_none());
        assert!(retained.incomplete);
        assert_eq!(
            package_bin_names(tmp.path(), &mut ResidueBudget::new(16))
                .unwrap()
                .len(),
            3
        );
    }

    #[cfg(windows)]
    #[test]
    fn local_scan_residue_refuses_config_and_descendant_links_without_orphan_claims() {
        let _env = crate::test_support::EnvLock::new();
        let tmp = crate::test_support::TempDir::new("cli-residue-links");
        let foreign = tmp.subdir("foreign");
        std::fs::write(foreign.join(".npmrc"), "prefix=must-not-read\n").unwrap();
        let junction = |link: &Path, target: &Path| {
            assert!(
                std::process::Command::new(crate::regops::sys_tool("cmd.exe"))
                    .args(["/c", "mklink", "/J"])
                    .arg(link.to_string_lossy().replace('/', "\\"))
                    .arg(target.to_string_lossy().replace('/', "\\"))
                    .status()
                    .unwrap()
                    .success()
            );
        };
        let home = tmp.path().join("home");
        junction(&home, &foreign);
        let _home = crate::test_support::EnvVar::set("USERPROFILE", &home);
        let prefix = tmp.subdir("npm");
        let nm = prefix.join("node_modules");
        std::fs::create_dir(&nm).unwrap();
        junction(&nm.join("@scope"), &foreign);
        std::fs::write(prefix.join("unproven.cmd"), b"fixture").unwrap();
        assert_eq!(
            package_bin_names(&prefix, &mut ResidueBudget::new(RESIDUE_DIRECTORY_BUDGET)),
            None
        );
        assert!(!shim_target_missing(&prefix, "unproven"));
        let report = scan_residue_with(&crate::cliglobals::CliRoots {
            npm_prefix: Some(prefix),
            ..Default::default()
        });
        assert!(report.entries.iter().all(|e| e.kind != "npmrc_key"
            && e.kind != "shim_orphan"
            && e.kind != "empty_scope_dir"));
    }

    /// The diagnostics and the package list share the npm root resolution. A
    /// configuration that cannot be read leaves the list without npm, so the
    /// diagnostics must say so instead of looking complete over an empty branch.
    #[cfg(windows)]
    #[test]
    fn an_unresolved_npm_root_is_reported_by_the_diagnostics_too() {
        use crate::scan_contract::ScanStatus;
        use crate::test_support::{EnvLock, EnvVar, TempDir};
        let _guard = EnvLock::new();
        let tmp = TempDir::new("residue-npm-unresolved");
        let _home = EnvVar::set("USERPROFILE", tmp.path());
        let _roaming = EnvVar::set("APPDATA", tmp.subdir("roaming"));
        let _pnpm = EnvVar::set("PNPM_HOME", tmp.subdir("pnpm"));
        std::fs::write(tmp.join("pnpm/tool.cmd"), b"@echo off").unwrap();
        let _yarn = EnvVar::set("YARN_GLOBAL_FOLDER", tmp.subdir("yarn"));
        let _no_override = EnvVar::set("npm_config_prefix", "");
        let configured = tmp.join("global.ini");
        let _named = EnvVar::set("NPM_CONFIG_GLOBALCONFIG", &configured);
        let npm = tmp.subdir("npm");
        std::fs::create_dir(npm.join("node_modules")).unwrap();

        // A missing file, then a directory in its place.
        for round in 0..2 {
            let inventory = crate::cliglobals::scan_cli_globals();
            let residue = scan_cli_residue();
            assert_eq!(inventory.completeness.status, ScanStatus::Partial);
            assert_eq!(inventory.completeness.failed_roots, ["npm"]);
            assert_eq!(residue.completeness.status, ScanStatus::Partial);
            assert_eq!(
                residue.completeness.failed_roots,
                ["npm: global config unreadable"]
            );
            assert!(residue.entries.iter().all(|entry| entry.manager != "npm"));
            // The other managers keep their own results.
            assert!(inventory
                .items
                .iter()
                .any(|item| item.manager == "pnpm" && item.name == "tool"));
            assert!(residue
                .entries
                .iter()
                .any(|entry| entry.manager == "pnpm" && entry.kind == "prefix_root"));
            if round == 0 {
                std::fs::create_dir(&configured).unwrap();
            }
        }

        // Readable again: both sides see the same root and are complete.
        std::fs::remove_dir(&configured).unwrap();
        std::fs::write(&configured, format!("prefix={}", npm.display())).unwrap();
        let inventory = crate::cliglobals::scan_cli_globals();
        let residue = scan_cli_residue();
        assert_eq!(inventory.completeness.status, ScanStatus::Complete);
        assert_eq!(
            residue.completeness.status,
            ScanStatus::Complete,
            "{:?}",
            residue.completeness.failed_roots
        );
        assert!(residue
            .entries
            .iter()
            .any(|entry| entry.kind == "prefix_root"
                && entry.manager == "npm"
                && entry.detail == npm.to_string_lossy()));
    }

    #[cfg(windows)]
    #[test]
    fn unreadable_prefix_shim_keeps_readable_residue_and_reports_partial() {
        use std::os::windows::fs::OpenOptionsExt;
        let _env = crate::test_support::EnvLock::new();
        let tmp = crate::test_support::TempDir::new("residue-unreadable-child");
        let _home = crate::test_support::EnvVar::set("USERPROFILE", tmp.path());
        let prefix = tmp.subdir("npm");
        std::fs::create_dir(prefix.join("node_modules")).unwrap();
        std::fs::write(prefix.join("good.cmd"), b"fixture").unwrap();
        let blocked = prefix.join("blocked.cmd");
        std::fs::write(&blocked, b"fixture").unwrap();
        let lock = std::fs::OpenOptions::new()
            .write(true)
            .share_mode(7)
            .open(&blocked)
            .unwrap();
        let roots = crate::cliglobals::CliRoots {
            npm_prefix: Some(prefix),
            ..Default::default()
        };
        let report = scan_residue_with(&roots);
        assert!(report.entries.iter().any(|e| e.name == "good"));
        assert!(!report.entries.iter().any(|e| e.name == "blocked"));
        assert!(report
            .completeness
            .failed_roots
            .iter()
            .any(|r| r.contains("child unreadable")));
        assert_ne!(
            report.completeness.status,
            crate::scan_contract::ScanStatus::Complete
        );
        drop(lock);
        let complete = scan_residue_with(&roots);
        assert!(complete.completeness.failed_roots.is_empty());
        assert!(complete.entries.iter().any(|e| e.name == "blocked"));
    }

    #[cfg(windows)]
    #[test]
    fn invalid_manifest_shapes_keep_residue_unknown_and_partial() {
        let _env = crate::test_support::EnvLock::new();
        let tmp = crate::test_support::TempDir::new("residue-invalid-manifest");
        let _home = crate::test_support::EnvVar::set("USERPROFILE", tmp.path());
        let prefix = tmp.subdir("npm");
        let package = prefix.join("node_modules/pkg");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(prefix.join("unmatched.cmd"), b"fixture").unwrap();
        for raw in [
            "null",
            "[]",
            "true",
            "42",
            r#""scalar""#,
            r#"{"bin":null}"#,
            r#"{"bin":[]}"#,
            r#"{"bin":3}"#,
            r#"{"bin":{"tool":null}}"#,
        ] {
            std::fs::write(package.join("package.json"), raw).unwrap();
            assert_eq!(
                package_bin_names(&prefix, &mut ResidueBudget::new(RESIDUE_DIRECTORY_BUDGET)),
                None,
                "{raw}"
            );
            let report = scan_residue_with(&crate::cliglobals::CliRoots {
                npm_prefix: Some(prefix.clone()),
                ..Default::default()
            });
            assert!(
                report.entries.iter().all(|e| e.kind != "shim_orphan"),
                "{raw}"
            );
            assert!(
                report
                    .completeness
                    .failed_roots
                    .iter()
                    .any(|r| r.contains("evidence incomplete")),
                "{raw}"
            );
        }
    }

    #[test]
    fn secret_keys_are_redacted_and_registry_urls_keep_the_origin() {
        assert!(is_secret_key("authtoken"));
        assert!(is_secret_key("//registry.npmjs.org/:_authToken"));
        assert_eq!(
            redact_registry_url(
                "https://user:pass@registry.example.com:8443/path?sample=test#fragment"
            )
            .as_deref(),
            Some("https://registry.example.com:8443")
        );
        assert_eq!(
            redact_registry_url("https://registry.example.com#sample-fragment").as_deref(),
            Some("https://registry.example.com")
        );
        assert_eq!(redact_registry_url("registry.npmjs.org"), None);
        assert_eq!(redact_registry_url("invalid fixture value"), None);
    }

    #[cfg(windows)]
    #[test]
    fn npmrc_read_failures_are_distinct_from_an_absent_config() {
        let fixture = crate::test_support::TempDir::new("npmrc_diagnostics");
        let npmrc = fixture.join(".npmrc");
        let mut failed = Vec::new();
        assert!(read_npmrc_evidence(&npmrc, &mut failed).is_none());
        assert!(failed.is_empty());
        std::fs::write(&npmrc, vec![b'x'; 1_048_577]).unwrap();
        assert!(read_npmrc_evidence(&npmrc, &mut failed).is_none());
        assert_eq!(failed.len(), 1);
    }

    #[test]
    fn diagnostic_paths_expose_only_local_paths_from_known_variables() {
        assert_eq!(
            npmrc_detail("prefix", r"C:\Tools"),
            Some(r"C:\Tools".into())
        );
        assert_eq!(npmrc_detail("prefix", "opaque-fixture"), None);
        assert_eq!(npmrc_detail("prefix", r"C:\Tools\%CUSTOM_VALUE%"), None);
        assert_eq!(npmrc_detail("prefix", r"C:\Tools\${AUTH_TOKEN}"), None);
        assert_eq!(npmrc_detail("other-prefix", r"C:\Tools"), None);
    }

    #[test]
    fn command_exe_path_handles_quoted_and_bare_tokens() {
        assert_eq!(
            command_exe_path(r#""C:\Tools\gone app.exe" "%*""#),
            Some(r"C:\Tools\gone app.exe".into())
        );
        assert_eq!(
            command_exe_path(r"C:\Tools\gone.exe --flag"),
            Some(r"C:\Tools\gone.exe".into())
        );
        assert_eq!(command_exe_path(""), None);
    }

    /// The bin index is built once per prefix: many shims must not multiply
    /// manifest reads, and each command must be found by its own manifest.
    #[test]
    fn bin_evidence_is_built_once_per_prefix() {
        let tmp = crate::test_support::TempDir::new("cli-residue-index");
        let prefix = tmp.path().join("npm");
        let nm = prefix.join("node_modules");
        std::fs::create_dir_all(&nm).unwrap();
        for i in 0..5 {
            let pkg = nm.join(format!("pkg{i}"));
            std::fs::create_dir_all(&pkg).unwrap();
            std::fs::write(
                pkg.join("package.json"),
                format!(r#"{{"name":"pkg{i}","bin":{{"cmd{i}":"cli.js"}}}}"#),
            )
            .unwrap();
            for ext in [".cmd", ".ps1"] {
                std::fs::write(prefix.join(format!("cmd{i}{ext}")), b"shim").unwrap();
            }
        }
        let bins = package_bin_names(&prefix, &mut ResidueBudget::new(RESIDUE_DIRECTORY_BUDGET))
            .expect("the tree is readable");
        // The index holds each package directory name AND each explicit bin
        // key: five packages contribute ten distinct command names.
        assert_eq!(bins.len(), 10);
        for i in 0..5 {
            assert!(bins.contains(&format!("cmd{i}")));
        }
    }

    #[test]
    fn shim_targets_missing_requires_bin_evidence() {
        let tmp = crate::test_support::TempDir::new("cli-residue");
        let prefix = tmp.path().join("npm");
        let present = prefix.join("node_modules").join("present");
        std::fs::create_dir_all(&present).unwrap();
        std::fs::write(
            present.join("package.json"),
            r#"{"name":"present","bin":{"present":"cli.js"}}"#,
        )
        .unwrap();
        // Scoped package whose bin names a different command.
        let scoped = prefix.join("node_modules").join("@scope").join("tool");
        std::fs::create_dir_all(&scoped).unwrap();
        std::fs::write(
            scoped.join("package.json"),
            r#"{"name":"@scope/tool","bin":{"tool-cli":"cli.js"}}"#,
        )
        .unwrap();
        std::fs::create_dir_all(prefix.join("node_modules").join("@scope")).unwrap();
        for (name, expected) in [
            ("PRESENT.cMd", "PRESENT"),
            ("present.pS1", "present"),
            ("present.CMD", "present"),
        ] {
            assert_eq!(npm_shim_stem(name), Some(expected));
            assert!(!shim_target_missing(&prefix, expected));
        }
        assert!(
            !shim_target_missing(&prefix, "tool-cli"),
            "scoped bin evidence counts"
        );
        assert!(shim_target_missing(&prefix, "absent"));
        assert!(
            shim_target_missing(&prefix, "some-cli"),
            "no bin evidence anywhere"
        );
        // An unreadable tree never claims orphan.
        let missing = tmp.path().join("nope");
        assert!(!shim_target_missing(&missing, "anything"));
    }
}
