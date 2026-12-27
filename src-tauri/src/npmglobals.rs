//! Conservative Windows npm global removal. Packages live in prefix/node_modules;
//! global shims live directly in prefix. Unknown shim formats fail closed.
//! Authorization, backup and deletion all retain the same immutable file handles.

use crate::fsutil::PinnedLocalDeleteTree;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NpmPackageRef {
    pub name: String,
    pub version: Option<String>,
    pub path: Option<String>,
    pub object_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NpmCleanupReport {
    pub removed: Vec<String>,
    pub failed: Vec<String>,
    pub backup_dir: String,
}

fn safe_bin_stem(stem: &str) -> bool {
    if stem.is_empty()
        || stem.ends_with(['.', ' '])
        || stem.starts_with('.')
        || !stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return false;
    }
    let base = stem.split('.').next().unwrap_or("").to_ascii_uppercase();
    !matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$")
        && !(base.len() == 4
            && (base.starts_with("COM") || base.starts_with("LPT"))
            && matches!(base.as_bytes()[3], b'1'..=b'9'))
}

pub(crate) fn package_path(node_modules: &Path, name: &str) -> Result<PathBuf, String> {
    let parts: Vec<_> = name.split('/').collect();
    let valid = match parts.as_slice() {
        [pkg] => safe_bin_stem(pkg),
        [scope, pkg] => scope.strip_prefix('@').is_some_and(safe_bin_stem) && safe_bin_stem(pkg),
        _ => false,
    };
    if !valid {
        return Err(format!("invalid npm package name: {name}"));
    }
    Ok(parts
        .iter()
        .fold(node_modules.to_path_buf(), |p, part| p.join(part)))
}

pub(crate) fn bin_entries(raw: &str, name: &str) -> Result<Vec<(String, String)>, String> {
    let v: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| format!("invalid manifest: {e}"))?;
    manifest_bins(&v, name)
}

fn manifest_bins(v: &serde_json::Value, name: &str) -> Result<Vec<(String, String)>, String> {
    if !v.is_object() {
        return Err("manifest must be an object".into());
    }
    let mut entries = match v.get("bin") {
        None => vec![],
        Some(serde_json::Value::String(target)) => {
            vec![(name.rsplit('/').next().unwrap().into(), target.clone())]
        }
        Some(serde_json::Value::Object(map)) => map
            .iter()
            .map(|(stem, target)| {
                target
                    .as_str()
                    .map(|t| (stem.clone(), t.to_string()))
                    .ok_or("bin target must be a string".to_string())
            })
            .collect::<Result<Vec<_>, _>>()?,
        _ => return Err("invalid manifest bin field".into()),
    };
    for (stem, target) in &mut entries {
        // npm normalizes a leading ./ before it generates the global shims.
        if let Some(relative) = target.strip_prefix("./") {
            *target = relative.to_string();
        }
        if !safe_bin_stem(stem) || target.is_empty() || target.split('/').any(|s| !safe_bin_stem(s))
        {
            return Err(format!("unsafe bin entry: {stem}"));
        }
    }
    Ok(entries)
}

/// Recognize complete cmd-shim templates, not a substring (which could be a
/// comment in another package's shim). Only the standard no-argument node and
/// direct-exec layouts are supported. Custom/legacy formats remain untouched
/// and the request reports an error, never a successful partial uninstall.
fn shim_templates(relative: &str, node: bool) -> [String; 3] {
    let win = relative.replace('/', "\\");
    let head = "@ECHO off\nGOTO start\n:find_dp0\nSET dp0=%~dp0\nEXIT /b\n:start\nSETLOCAL\nCALL :find_dp0\n";
    let cmd = if node {
        format!("{head}\nIF EXIST \"%dp0%\\node.exe\" (\n  SET \"_prog=%dp0%\\node.exe\"\n) ELSE (\n  SET \"_prog=node\"\n  SET PATHEXT=%PATHEXT:;.JS;=;%\n)\n\nendLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\{win}\" %*\n")
    } else {
        format!("{head}\"%dp0%\\{win}\"   %*\n")
    };
    let sh_head = "#!/bin/sh\nbasedir=$(dirname \"$(echo \"$0\" | sed -e 's,\\\\,/,g')\")\n\ncase `uname` in\n    *CYGWIN*|*MINGW*|*MSYS*)\n        if command -v cygpath > /dev/null 2>&1; then\n            basedir=`cygpath -w \"$basedir\"`\n        fi\n    ;;\nesac\n\n";
    let sh = if node {
        format!("{sh_head}if [ -x \"$basedir/node\" ]; then\n  exec \"$basedir/node\"  \"$basedir/{relative}\" \"$@\"\nelse \n  exec node  \"$basedir/{relative}\" \"$@\"\nfi\n")
    } else {
        format!("{sh_head}exec \"$basedir/{relative}\"   \"$@\"\n")
    };
    let ps_head = "#!/usr/bin/env pwsh\n$basedir=Split-Path $MyInvocation.MyCommand.Definition -Parent\n\n$exe=\"\"\nif ($PSVersionTable.PSVersion -lt \"6.0\" -or $IsWindows) {\n  # Fix case when both the Windows and Linux builds of Node\n  # are installed in the same directory\n  $exe=\".exe\"\n}\n";
    let ps = if node {
        format!("{ps_head}$ret=0\nif (Test-Path \"$basedir/node$exe\") {{\n  # Support pipeline input\n  if ($MyInvocation.ExpectingInput) {{\n    $input | & \"$basedir/node$exe\"  \"$basedir/{relative}\" $args\n  }} else {{\n    & \"$basedir/node$exe\"  \"$basedir/{relative}\" $args\n  }}\n  $ret=$LASTEXITCODE\n}} else {{\n  # Support pipeline input\n  if ($MyInvocation.ExpectingInput) {{\n    $input | & \"node$exe\"  \"$basedir/{relative}\" $args\n  }} else {{\n    & \"node$exe\"  \"$basedir/{relative}\" $args\n  }}\n  $ret=$LASTEXITCODE\n}}\nexit $ret\n")
    } else {
        format!("{ps_head}# Support pipeline input\nif ($MyInvocation.ExpectingInput) {{\n  $input | & \"$basedir/{relative}\"   $args\n}} else {{\n  & \"$basedir/{relative}\"   $args\n}}\nexit $LASTEXITCODE\n")
    };
    [cmd, ps, sh]
}

struct PackageTargets {
    name: String,
    // Package last: if a shim delete fails, do not remove the package.
    files: Vec<PinnedLocalDeleteTree>,
}

fn collect_targets(
    prefix: &Path,
    node_modules: &Path,
    wanted: &[NpmPackageRef],
) -> Result<Vec<PackageTargets>, String> {
    if node_modules != prefix.join("node_modules") {
        return Err("not a Windows npm global layout".into());
    }
    let _prefix = crate::fsutil::pin_local_scan_path(prefix).map_err(|e| e.to_string())?;
    let mut seen_names = std::collections::HashSet::new();
    let mut seen_paths = std::collections::HashSet::new();
    let mut targets = vec![];
    for w in wanted {
        if !seen_names.insert(w.name.to_ascii_lowercase()) {
            return Err("duplicate package selection".into());
        }
        let dir = package_path(node_modules, &w.name)?;
        let pkg = PinnedLocalDeleteTree::new(&dir)
            .map_err(|e| format!("not an admitted npm global package {}: {e}", w.name))?;
        if !pkg.is_dir() {
            return Err("package is not an ordinary directory".into());
        }
        if w.path.as_deref().is_some_and(|path| Path::new(path) != dir) {
            return Err("npm:package_changed".into());
        }
        #[cfg(windows)]
        if let Some(expected) = &w.object_id {
            if pkg.root_pin().object_id().ok().as_ref() != Some(expected) {
                return Err("npm:package_changed".into());
            }
        }
        let raw = pkg
            .read_text(&dir.join("package.json"))
            .map_err(|e| format!("manifest: {e}"))?;
        // An in-place upgrade can keep both the path and the directory ID.
        // Read version and shims from the same pinned manifest before backup.
        let manifest: serde_json::Value =
            serde_json::from_str(&raw).map_err(|e| format!("invalid manifest: {e}"))?;
        let version = match manifest.get("version") {
            None => None,
            Some(serde_json::Value::String(v)) if v.len() <= 256 => Some(v.as_str()),
            _ => return Err("npm:package_changed".into()),
        };
        if version != w.version.as_deref() {
            return Err("npm:package_changed".into());
        }
        let mut files = vec![];
        for (stem, target) in manifest_bins(&manifest, &w.name)? {
            // The entry itself must be an ordinary file in this held package.
            if !pkg.contains_file(&dir.join(target.replace('/', std::path::MAIN_SEPARATOR_STR))) {
                return Err("bin entry is not an ordinary file in the selected package".into());
            }
            let relative = format!("node_modules/{}/{target}", w.name);
            let node_templates = shim_templates(&relative, true);
            let direct_templates = shim_templates(&relative, false);
            for (i, ext) in [".cmd", ".ps1", ""].iter().enumerate() {
                let path = prefix.join(format!("{stem}{ext}"));
                // Prefix remains held; metadata of the final link never follows it.
                match crate::fsutil::local_scan_exists(&path) {
                    Ok(false) => continue,
                    Err(e) => return Err(format!("shim metadata: {e}")),
                    Ok(true) => {}
                }
                if !seen_paths.insert(path.to_string_lossy().to_ascii_lowercase()) {
                    return Err("overlapping shim claims".into());
                }
                let shim =
                    PinnedLocalDeleteTree::new(&path).map_err(|e| format!("shim snapshot: {e}"))?;
                let text = shim
                    .read_text(&path)
                    .map_err(|e| format!("shim read: {e}"))?
                    .replace("\r\n", "\n");
                if text != node_templates[i] && text != direct_templates[i] {
                    return Err(format!(
                        "shim ownership/format not proven: {}",
                        path.display()
                    ));
                }
                files.push(shim);
            }
        }
        files.push(pkg);
        targets.push(PackageTargets {
            name: w.name.clone(),
            files,
        });
    }
    if targets.is_empty() {
        return Err("no packages selected".into());
    }
    Ok(targets)
}

#[cfg(windows)]
fn admit_backup_shapes(
    shapes: impl IntoIterator<Item = (usize, usize)>,
    budget: usize,
) -> Result<(), String> {
    // The published tree also contains its root, files, registry, path map and manifest.
    let mut remaining = budget
        .checked_sub(5)
        .ok_or("npm backup has no space for its manifest")?;
    for (nodes, depth) in shapes {
        if depth + 2 > usize::from(crate::backup::SECURE_TREE_DEPTH) || nodes > remaining {
            return Err("npm backup exceeds the publication tree limit".into());
        }
        remaining -= nodes;
    }
    Ok(())
}

/// Dedicated handle-backed backup: generic backup_items reopens sources and its
/// copy_dir creates source markers, incompatible with immutable sharing pins.
fn backup_targets(targets: &[PackageTargets], session: &Path) -> Result<(), String> {
    backup_targets_with(
        targets,
        session,
        crate::backup::SECURE_TREE_BUDGET as usize,
        |_, _| Ok(()),
        |_| Ok(()),
    )
}

fn backup_targets_with(
    targets: &[PackageTargets],
    session: &Path,
    node_budget: usize,
    before_copy: impl FnOnce(&Path, &Path) -> Result<(), String>,
    before_seal: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    #[cfg(not(windows))]
    {
        let _ = (targets, session, node_budget, before_copy, before_seal);
        Err("Windows backup required".into())
    }
    #[cfg(windows)]
    {
        let files = || targets.iter().flat_map(|target| &target.files);
        admit_backup_shapes(
            files().map(PinnedLocalDeleteTree::backup_shape),
            node_budget,
        )?;
        let planned: Vec<_> = files()
            .enumerate()
            .map(|(index, file)| (format!("{index}_npm"), file))
            .collect();
        let map = planned
            .iter()
            .map(|(key, file)| (key.clone(), file.path().to_string_lossy().into_owned()))
            .collect();
        let registry = std::collections::BTreeMap::new();
        crate::path_seal::check_manifest_seal_capacity(session, &map, &registry)?;
        let stage = crate::path_seal::backup_stage()?;
        let directory = stage.path().join("files");
        std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
        before_copy(stage.path(), session)?;
        for (key, file) in planned {
            file.copy_to(&directory.join(key))
                .map_err(|e| format!("copy: {e}"))?;
        }
        stage.verify_snapshots()?;
        std::fs::create_dir(stage.path().join("registry")).map_err(|e| e.to_string())?;
        crate::backup::publish_verified_stage(stage.path(), session, &map, &registry, before_seal)
    }
}

fn remove_with(
    prefix: &Path,
    node_modules: &Path,
    wanted: &[NpmPackageRef],
) -> Result<NpmCleanupReport, String> {
    remove_with_backup(prefix, node_modules, wanted, backup_targets)
}

fn remove_with_backup(
    prefix: &Path,
    node_modules: &Path,
    wanted: &[NpmPackageRef],
    backup: impl FnOnce(&[PackageTargets], &Path) -> Result<(), String>,
) -> Result<NpmCleanupReport, String> {
    let targets = collect_targets(prefix, node_modules, wanted)?;
    // A shim lives outside the package. Keep the package decision in force
    // even when the first object to be removed is a sibling command.
    #[cfg(windows)]
    let libraries = crate::safety::libraries::Guard::new();
    #[cfg(windows)]
    for target in &targets {
        for file in &target.files {
            libraries
                .check_pin(file.path(), file.root_pin())
                .map_err(|e| e.to_string())?;
        }
    }
    let session = crate::backup::create_session("npm-globals")
        .map_err(|e| format!("backup session failed: {e}"))?;
    if let Err(error) = backup(&targets, &session) {
        // Keep all partially published material available for recovery.
        let _ = crate::fsutil::remove_empty_backup_session(&session);
        return Err(format!("backup failed; npm packages kept: {error}"));
    }
    #[cfg(windows)]
    let (seal, _seal_pin) = crate::path_seal::hold_verified_seal(&session)?;
    #[cfg(windows)]
    let copies = crate::backup::PublishedFiles::open(&session, &seal)?;
    let mut report = NpmCleanupReport {
        backup_dir: session.to_string_lossy().into_owned(),
        ..Default::default()
    };
    for target in targets {
        // A package and all its shims need recoverable copies before any of
        // them are removed. Keep the copies open for the entire group.
        #[cfg(windows)]
        let _held_copies = match target
            .files
            .iter()
            .map(|tree| copies.hold(copies.key_for(tree.path())?))
            .collect::<std::io::Result<Vec<_>>>()
        {
            Ok(held) => held,
            Err(error) => {
                report.failed.push(format!(
                    "{}: backup copy could not be verified: {error}",
                    target.name
                ));
                continue;
            }
        };
        #[cfg(windows)]
        let package = package_path(node_modules, &target.name)?;
        #[cfg(windows)]
        let verify_package = {
            let root = target
                .files
                .last()
                .filter(|file| file.is_dir() && file.path() == package)
                .ok_or("npm:package_changed")?;
            match libraries.bind_pin(&package, root.root_pin()) {
                Ok(check) => check,
                Err(error) => {
                    report.failed.push(format!("{}: {error}", target.name));
                    continue;
                }
            }
        };
        let mut error = None;
        // An entry point and the package are separate trees but share one
        // reported outcome. A later refusal cannot undo an earlier close.
        for (completed, file) in target.files.into_iter().enumerate() {
            let result = if crate::executor::cleanup_cancelled() {
                Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "cleanup cancelled",
                ))
            } else {
                #[cfg(windows)]
                {
                    file.remove_backed_up_checked(&verify_package)
                }
                #[cfg(not(windows))]
                {
                    file.remove_backed_up()
                }
            };
            if let Err(e) = result {
                let reason = e.to_string();
                let partial = crate::fsutil::RemovalInterrupted::MESSAGE;
                error = Some(if completed > 0 && reason != partial {
                    format!("{partial}: {reason}")
                } else {
                    reason
                });
                break;
            }
        }
        if let Some(e) = error {
            report.failed.push(format!("{}: {e}", target.name));
        } else {
            report.removed.push(target.name);
        }
    }
    Ok(report)
}

/// Re-derive roots and inventory rather than accepting frontend paths.
pub fn remove_npm_globals(wanted: &[NpmPackageRef]) -> Result<NpmCleanupReport, String> {
    let _guard = crate::executor::CLEANUP_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    crate::executor::begin_cleanup_control();
    if crate::executor::reboot::any_pending() {
        return Err(crate::executor::reboot::PENDING_MESSAGE.to_string());
    }
    let roots = crate::cliglobals::roots_from_env();
    let fresh = crate::cliglobals::scan_with(&roots);
    let prefix = roots.npm_prefix.ok_or("npm global folder not found")?;
    for w in wanted {
        if w.path.is_none()
            || w.object_id.is_none()
            || !fresh.items.iter().any(|i| {
                i.manager == "npm"
                    && i.name == w.name
                    && i.version == w.version
                    && Some(i.path.as_str()) == w.path.as_deref()
                    && i.object_id == w.object_id
            })
        {
            return Err("npm:package_changed".into());
        }
    }
    remove_with(&prefix, &prefix.join("node_modules"), wanted)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn seed(root: &Path, name: &str) -> (PathBuf, PathBuf) {
        let prefix = root.join("prefix");
        let nm = prefix.join("node_modules");
        let pkg = package_path(&nm, name).unwrap();
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(pkg.join("package.json"), r#"{"bin":{"tool":"cli.js"}}"#).unwrap();
        std::fs::write(
            pkg.join("cli.js"),
            b"#!/usr/bin/env node\nconsole.log('fixture');\n",
        )
        .unwrap();
        for (ext, text) in [".cmd", ".ps1", ""]
            .iter()
            .zip(shim_templates(&format!("node_modules/{name}/cli.js"), true))
        {
            std::fs::write(
                prefix.join(format!("tool{ext}")),
                text.replace('\n', "\r\n"),
            )
            .unwrap();
        }
        (prefix, nm)
    }
    fn wanted(name: &str) -> Vec<NpmPackageRef> {
        vec![NpmPackageRef {
            name: name.into(),
            version: None,
            path: None,
            object_id: None,
        }]
    }
    fn intact(prefix: &Path, nm: &Path, name: &str) {
        assert_eq!(
            std::fs::read(nm.join(name).join("cli.js")).unwrap(),
            b"#!/usr/bin/env node\nconsole.log('fixture');\n"
        );
        for ext in [".cmd", ".ps1", ""] {
            assert!(prefix.join(format!("tool{ext}")).is_file());
        }
    }

    /// Removal re-derives the root the same way the list does. When the
    /// configuration cannot name one, nothing is removed from a guessed folder.
    #[cfg(windows)]
    #[test]
    fn removal_refuses_while_the_root_cannot_be_resolved() {
        use crate::test_support::{EnvLock, EnvVar, TempDir};
        let _guard = EnvLock::new();
        let tmp = TempDir::new("npm-removal-unresolved");
        let _home = EnvVar::set("USERPROFILE", tmp.path());
        let _roaming = EnvVar::set("APPDATA", tmp.subdir("roaming"));
        let _no_override = EnvVar::set("npm_config_prefix", "");
        let (prefix, nm) = seed(tmp.path(), "tool");
        let config = tmp.join("user.ini");
        let _named = EnvVar::set("NPM_CONFIG_USERCONFIG", &config);

        // The named configuration is missing.
        assert_eq!(
            remove_npm_globals(&wanted("tool")),
            Err("npm global folder not found".into())
        );
        // It holds a prefix npm would not read as a path.
        std::fs::write(&config, "prefix\n").unwrap();
        assert_eq!(
            remove_npm_globals(&wanted("tool")),
            Err("npm global folder not found".into())
        );
        intact(&prefix, &nm, "tool");

        // Readable: the request is re-checked against the root it names, and a
        // reference without a path is still refused.
        std::fs::write(&config, format!("prefix={}", prefix.display())).unwrap();
        assert_eq!(
            remove_npm_globals(&wanted("tool")),
            Err("npm:package_changed".into())
        );
        intact(&prefix, &nm, "tool");
    }

    #[cfg(windows)]
    #[test]
    fn backup_admission_accounts_for_wrapping_and_every_package() {
        let budget = crate::backup::SECURE_TREE_BUDGET as usize;
        let available = budget - 5;
        assert!(admit_backup_shapes([(1, 62), (available - 1, 0)], budget).is_ok());
        assert!(admit_backup_shapes([(1, 63)], budget).is_err());
        assert!(admit_backup_shapes(
            [(available / 2, 1), (available - available / 2 + 1, 1)],
            budget
        )
        .is_err());
    }

    #[test]
    fn over_budget_batch_and_deep_package_fail_before_any_copy() {
        let tmp = crate::test_support::TempDir::new("npm-batch-budget");
        let (prefix, nm) = seed(tmp.path(), "one");
        let second = nm.join("two");
        std::fs::create_dir(&second).unwrap();
        std::fs::write(second.join("package.json"), "{}").unwrap();
        let selected = [wanted("one").remove(0), wanted("two").remove(0)];
        let check = |budget| {
            let targets = collect_targets(&prefix, &nm, &selected).unwrap();
            let session = tmp.join("session");
            let error = backup_targets_with(
                &targets,
                &session,
                budget,
                |_, _| panic!("over-budget sources reached copy"),
                |_| panic!("over-budget sources reached publication"),
            )
            .unwrap_err();
            assert!(error.contains("publication tree limit"), "{error}");
            assert!(!session.exists());
            intact(&prefix, &nm, "one");
            assert!(second.join("package.json").is_file());
        };
        // Each package fits on its own. Together the two trees and three shims exceed 12 nodes.
        check(12);
        let mut deep = second.clone();
        for _ in 0..63 {
            deep.push("d");
        }
        std::fs::create_dir_all(deep).unwrap();
        check(crate::backup::SECURE_TREE_BUDGET as usize);
    }

    #[test]
    fn long_target_map_exceeding_the_seal_is_rejected_before_copy() {
        let tmp = crate::test_support::TempDir::new("npm-target-map");
        let mut root = tmp.path().to_owned();
        for _ in 0..4 {
            root.push("a".repeat(150));
        }
        std::fs::create_dir_all(&root).unwrap();
        let mut files = Vec::new();
        for index in 0..256 {
            let path = root.join(format!("shim-{index}.cmd"));
            std::fs::write(&path, b"fixture").unwrap();
            files.push(PinnedLocalDeleteTree::new(&path).unwrap());
        }
        let targets = [PackageTargets {
            name: "fixture".into(),
            files,
        }];
        let session = tmp.join("session");
        let error = backup_targets_with(
            &targets,
            &session,
            crate::backup::SECURE_TREE_BUDGET as usize,
            |_, _| panic!("oversized seal reached backup copying"),
            |_| panic!("oversized seal reached publication"),
        )
        .unwrap_err();
        assert_eq!(error, "seal:v2_input_too_large");
        assert!(!session.exists());
        assert_eq!(
            std::fs::read(root.join("shim-255.cmd")).unwrap(),
            b"fixture"
        );
    }

    #[test]
    fn npm_reports_progress_across_package_and_shim_boundaries() {
        let _lock = crate::backup::lock_backup_env();
        let mut wrong = vec![];
        for (interruption, limit) in [
            ("library", 1),
            ("library", 3),
            ("cancel", 1),
            ("cancel", 3),
            ("cancel", 4),
        ] {
            let tmp = crate::test_support::TempDir::new("partial-package");
            let _backup = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", tmp.join("Backup"));
            let _store = crate::path_seal::TestStore::new(tmp.join("seals"));
            let name = "toolkit";
            let (prefix, nm) = seed(tmp.path(), name);
            let folder = nm.join(name);
            let identity = crate::fsutil::local_directory_id(&folder).unwrap();
            let members = ["package.json", "cli.js"]
                .map(|name| (name, std::fs::read(folder.join(name)).unwrap()));
            let commands = ["tool.cmd", "tool.ps1", "tool"].map(|name| {
                let path = prefix.join(name);
                let bytes = std::fs::read(&path).unwrap();
                (path, bytes)
            });
            let closes = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            let writes = closes.clone();
            crate::executor::begin_cleanup_control();
            let report = crate::safety::with_test_libraries(vec![], || {
                let current = folder.clone();
                crate::fsutil::with_delete_observer(
                    move |entry, done| {
                        if done {
                            writes.borrow_mut().push(entry.to_owned());
                            if writes.borrow().len() == limit {
                                if interruption == "library" {
                                    crate::safety::replace_test_libraries(vec![current.clone()]);
                                } else {
                                    crate::executor::cancel_cleanup_operation();
                                }
                            }
                        }
                    },
                    || remove_with(&prefix, &nm, &wanted(name)),
                )
                .unwrap()
            });
            crate::executor::begin_cleanup_control();
            let changed = closes.borrow();
            assert_eq!(changed.len(), limit);
            assert_eq!(changed[0], prefix.join("tool.cmd"));
            assert!(folder.is_dir());
            for member in [
                prefix.join("tool.cmd"),
                prefix.join("tool.ps1"),
                prefix.join("tool"),
                folder.join("package.json"),
                folder.join("cli.js"),
            ] {
                assert_eq!(member.exists(), !changed.contains(&member));
            }
            assert!(report.removed.is_empty());
            assert_eq!(report.failed.len(), 1);
            eprintln!(
                "partial {interruption} closes={limit} report={:?}",
                report.failed
            );
            if !report.failed[0].starts_with(&format!(
                "{name}: {}",
                crate::fsutil::RemovalInterrupted::MESSAGE
            )) {
                wrong.push((interruption, limit));
            }
            let session = Path::new(&report.backup_dir);
            let seal = crate::path_seal::verified_seal(session).unwrap();
            let copies = crate::backup::PublishedFiles::open(session, &seal).unwrap();
            for path in changed.iter().filter(|path| path.parent() == Some(&prefix)) {
                copies.hold(copies.key_for(path).unwrap()).unwrap();
            }
            let key = copies.key_for(&folder).unwrap();
            let separate = tmp.join("Recovered");
            let missing: Vec<_> = changed
                .iter()
                .filter(|path| path.parent() == Some(&folder))
                .collect();
            assert_eq!(missing.len(), limit.saturating_sub(3));
            if let Some(member) = missing.first() {
                // A readable command backup must not suffice for a broken
                // package. Move just the missing member out of this fixture.
                let member_name = member.file_name().unwrap();
                let payload = session.join(key).join(member_name);
                let held = tmp.join("HeldBack");
                std::fs::rename(&payload, &held).unwrap();
                assert!(copies.hold(key).is_err());
                std::fs::rename(&held, &payload).unwrap();
                eprintln!("partial package missing={member_name:?}, damaged payload refused");
            }
            // Check the actual package bytes even when it cannot be merged
            // into the existing directory. Only use an empty fixture target.
            copies.hold(key).unwrap().copy_to(&separate).unwrap();
            for (name, bytes) in &members {
                assert_eq!(&std::fs::read(separate.join(name)).unwrap(), bytes);
            }
            drop(copies);
            let sentinel = folder.join("user-note");
            std::fs::write(&sentinel, b"later").unwrap();
            let notes = crate::restore::restore_session(session).unwrap();
            let skipped = |p: &Path| format!("skipped existing restore target: {}", p.display());
            assert!(notes.contains(&skipped(&folder)), "{notes:?}");
            assert_eq!(std::fs::read(&sentinel).unwrap(), b"later");
            assert_eq!(
                crate::fsutil::local_directory_id(&folder).unwrap(),
                identity
            );
            for (path, bytes) in &commands {
                let expected = if changed.contains(path) {
                    format!("restored {}", path.display())
                } else {
                    skipped(path)
                };
                assert!(notes.contains(&expected), "{notes:?}");
                assert_eq!(&std::fs::read(path).unwrap(), bytes);
            }
            assert_eq!(notes.len(), 4);
            for (name, bytes) in &members {
                let path = folder.join(name);
                if changed.contains(&path) {
                    assert!(!path.exists());
                } else {
                    assert_eq!(&std::fs::read(&path).unwrap(), bytes);
                }
            }
            if !missing.is_empty() {
                // Preserve the occupied tree. A second restore may publish
                // the original package only after its exact name is free.
                let previous = tmp.join("Partial");
                std::fs::rename(&folder, &previous).unwrap();
                let second = crate::restore::restore_session(session).unwrap();
                assert!(
                    second.contains(&format!("restored {}", folder.display())),
                    "{second:?}"
                );
                assert_eq!(second.len(), 4);
                for (path, bytes) in &commands {
                    assert!(second.contains(&skipped(path)));
                    assert_eq!(&std::fs::read(path).unwrap(), bytes);
                }
                for (name, bytes) in &members {
                    assert_eq!(&std::fs::read(folder.join(name)).unwrap(), bytes);
                    assert_eq!(
                        previous.join(name).exists(),
                        !changed.contains(&folder.join(name))
                    );
                }
                assert_eq!(std::fs::read(previous.join("user-note")).unwrap(), b"later");
                assert_eq!(
                    crate::fsutil::local_directory_id(&previous).unwrap(),
                    identity
                );
                assert!(!sentinel.exists());
                eprintln!("occupied package skipped; both original members recovered at free name");
            }
        }
        assert!(wrong.is_empty(), "missing partial reports: {wrong:?}");
    }

    #[test]
    fn npm_rechecks_a_new_library_link_before_the_first_disposition() {
        let _lock = crate::backup::lock_backup_env();
        let mut affected = Vec::new();
        for mode in ["ordinary", "missing", "ancestor", "sibling"] {
            let tmp = crate::test_support::TempDir::new("npm-library-transition");
            let _backup = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", tmp.join("Backup"));
            let _store = crate::path_seal::TestStore::new(tmp.join("seals"));
            let name = "toolkit";
            let (prefix, nm) = seed(tmp.path(), name);
            let folder = nm.join(name);
            let data = if mode == "sibling" {
                tmp.subdir("Other")
            } else {
                folder.clone()
            };
            let marker = data.join("photos").join("note.txt");
            std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
            std::fs::write(&marker, b"personal").unwrap();
            let external = tmp.subdir("External");
            let link = external.join("Library");
            if mode != "missing" {
                tmp.subdir("External/Library/photos");
            }
            let setting = if mode == "ancestor" {
                link.join("photos")
            } else {
                link.clone()
            };
            let previous = external.join("previous");
            let closes = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            let writes = closes.clone();
            let mut switched = false;
            crate::executor::begin_cleanup_control();
            crate::safety::with_test_libraries(vec![setting], || {
                let path = folder.to_str().unwrap();
                assert!(!crate::safety::is_user_data_path(path));
                let current = link.clone();
                let report = crate::fsutil::with_delete_observer(
                    move |entry, done| {
                        if done {
                            writes.borrow_mut().push(entry.to_owned());
                        } else if !switched {
                            switched = true;
                            if mode != "missing" {
                                std::fs::rename(&link, &previous).unwrap();
                            }
                            let status =
                                std::process::Command::new(crate::regops::sys_tool("cmd.exe"))
                                    .args(["/D", "/C", "mklink", "/J"])
                                    .arg(&link)
                                    .arg(&data)
                                    .output()
                                    .unwrap();
                            assert!(status.status.success());
                        }
                    },
                    || remove_with(&prefix, &nm, &wanted(name)),
                )
                .unwrap();
                assert!(crate::fsutil::is_reparse_point(&current));
                let blocked = crate::safety::is_user_data_path(path);
                let kept = std::fs::read(&marker).ok().as_deref() == Some(&b"personal"[..]);
                let count = closes.borrow().len();
                eprintln!(
                    "transition {mode} protected={blocked} closes={count} kept={kept} removed={:?}",
                    report.removed
                );
                let session = Path::new(&report.backup_dir);
                crate::path_seal::verified_seal(session).unwrap();
                if mode == "sibling" {
                    assert!(!blocked && kept && report.failed.is_empty());
                    assert_eq!(report.removed, [name]);
                    assert_eq!(count, 6);
                    assert!(!folder.exists());
                    crate::restore::restore_session(session).unwrap();
                } else if !blocked || !kept || count != 0 || !report.removed.is_empty() {
                    affected.push(mode);
                    return;
                } else {
                    assert_eq!(report.failed.len(), 1);
                    assert!(report.failed[0].starts_with("toolkit: "));
                }
                intact(&prefix, &nm, name);
            });
        }
        assert!(
            affected.is_empty(),
            "library changed under operation: {affected:?}"
        );
    }

    #[test]
    fn npm_keeps_a_physical_package_containing_a_linked_library() {
        let _lock = crate::backup::lock_backup_env();
        let mut affected = vec![];
        for mode in ["link", "child", "elsewhere"] {
            let tmp = crate::test_support::TempDir::new("npm-library-link");
            let _backup = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", tmp.join("Backup"));
            let _store = crate::path_seal::TestStore::new(tmp.join("seals"));
            let name = "toolkit";
            let (prefix, nm) = seed(tmp.path(), name);
            let folder = nm.join(name);
            let data = if mode == "elsewhere" {
                tmp.subdir("Elsewhere")
            } else {
                folder.clone()
            };
            let marker = data.join("photos").join("note.txt");
            std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
            std::fs::write(&marker, b"protect").unwrap();
            let link = tmp.join("Library");
            let status = std::process::Command::new(crate::regops::sys_tool("cmd.exe"))
                .args(["/D", "/C", "mklink", "/J"])
                .arg(&link)
                .arg(&data)
                .output()
                .unwrap();
            assert!(
                status.status.success(),
                "{}",
                String::from_utf8_lossy(&status.stderr)
            );
            let location = if mode == "child" {
                link.join("photos")
            } else {
                link.clone()
            };
            assert!(!crate::fsutil::is_local_drive_path(
                location.to_str().unwrap()
            ));
            let closes = std::rc::Rc::new(std::cell::Cell::new(0));
            let seen = closes.clone();
            crate::executor::begin_cleanup_control();
            crate::safety::with_test_libraries(vec![location], || {
                let blocked = crate::safety::is_user_data_path(folder.to_str().unwrap());
                let result = crate::fsutil::with_delete_observer(
                    move |_, done| {
                        if done {
                            seen.set(seen.get() + 1)
                        }
                    },
                    || remove_with(&prefix, &nm, &wanted(name)),
                );
                let kept = std::fs::read(&marker).ok().as_deref() == Some(&b"protect"[..]);
                eprintln!(
                    "linked package {mode} protected={blocked} closes={} kept={kept}",
                    closes.get()
                );
                if mode == "elsewhere" {
                    assert!(!blocked && kept);
                    assert_eq!(closes.get(), 6);
                    let report = result.unwrap();
                    assert_eq!(report.removed, [name]);
                    crate::restore::restore_session(Path::new(&report.backup_dir)).unwrap();
                    intact(&prefix, &nm, name);
                } else if !blocked || !kept || closes.get() != 0 {
                    affected.push(mode);
                } else {
                    assert!(result.is_err());
                    intact(&prefix, &nm, name);
                }
            });
        }
        assert!(affected.is_empty(), "linked library affected: {affected:?}");
    }

    #[test]
    fn package_and_command_names_do_not_turn_user_tools_into_libraries() {
        let _lock = crate::backup::lock_backup_env();
        let mut failed = vec![];
        for (name, command) in [
            ("music", "tool"),
            ("@scope/app", "desktop"),
            ("cli", "tool"),
        ] {
            let tmp = crate::test_support::TempDir::new("package-name");
            let _backup = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", tmp.join("Backup"));
            let _store = crate::path_seal::TestStore::new(tmp.join("seals"));
            let home = tmp.subdir("Users").join("Sample");
            let actual = home.join("Desktop");
            std::fs::create_dir_all(&actual).unwrap();
            let note = actual.join("note.txt");
            std::fs::write(&note, b"personal").unwrap();
            let (prefix, nm) = seed(&home.join("AppData/Roaming/npm"), name);
            let pkg = nm.join(name);
            if command != "tool" {
                let manifest = serde_json::json!({"bin":{(command):"cli.js"}}).to_string();
                std::fs::write(pkg.join("package.json"), manifest).unwrap();
                for suffix in [".cmd", ".ps1", ""] {
                    std::fs::rename(
                        prefix.join(format!("tool{suffix}")),
                        prefix.join(format!("{command}{suffix}")),
                    )
                    .unwrap();
                }
            }
            let launcher = prefix.join(command);
            let original = std::fs::read(&launcher).unwrap();
            crate::executor::begin_cleanup_control();
            crate::safety::with_test_libraries(vec![actual.clone()], || {
                let result = remove_with(&prefix, &nm, &wanted(name));
                assert_eq!(std::fs::read(&note).unwrap(), b"personal");
                assert!(crate::safety::is_user_data_path(actual.to_str().unwrap()));
                let Ok(report) = result else {
                    failed.push(name);
                    return;
                };
                assert_eq!(report.removed, [name]);
                assert!(!launcher.exists() && !pkg.exists());
                crate::restore::restore_session(Path::new(&report.backup_dir)).unwrap();
                assert_eq!(std::fs::read(&launcher).unwrap(), original);
                assert!(pkg.join("cli.js").is_file());
                for suffix in [".cmd", ".ps1", ""] {
                    assert!(prefix.join(format!("{command}{suffix}")).is_file());
                }
            });
        }
        assert!(failed.is_empty(), "incorrectly refused {failed:?}");
    }

    #[test]
    fn npm_preserves_personal_libraries_and_package_shims_as_a_group() {
        let _lock = crate::backup::lock_backup_env();
        let mut unexpected = vec![];
        for mode in ["root", "child", "after_backup", "before_write", "separate"] {
            let tmp = crate::test_support::TempDir::new("npm-library");
            let _backup = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", tmp.join("Backup"));
            let _store = crate::path_seal::TestStore::new(tmp.join("seals"));
            let name = "@scope/test";
            let (prefix, nm) = seed(tmp.path(), name);
            let folder = nm.join(name);
            let library = match mode {
                "root" => folder.clone(),
                "separate" => tmp.subdir("other"),
                _ => folder.join("personal"),
            };
            std::fs::create_dir_all(&library).unwrap();
            let marker = library.join("my-note.txt");
            std::fs::write(&marker, b"keep").unwrap();
            let id = crate::fsutil::pin_local_scan_path(&folder)
                .unwrap()
                .last()
                .unwrap()
                .object_id()
                .unwrap();
            let selected = serde_json::from_value::<NpmPackageRef>(
                serde_json::json!({"name":name,"path":folder,"object_id":id,"version":null}),
            )
            .unwrap();
            let roots = if matches!(mode, "before_write" | "after_backup") {
                vec![]
            } else {
                vec![library.clone()]
            };
            let writes = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            let seen = writes.clone();
            crate::executor::begin_cleanup_control();
            crate::safety::with_test_libraries(roots, || {
                let redirected = library.clone();
                let result = crate::fsutil::with_delete_observer(
                    move |path, done| {
                        if done {
                            seen.borrow_mut().push(path.to_owned());
                        } else if mode == "before_write" {
                            crate::safety::replace_test_libraries(vec![library.clone()]);
                        }
                    },
                    || {
                        remove_with_backup(&prefix, &nm, &[selected], |targets, session| {
                            backup_targets(targets, session)?;
                            if mode == "after_backup" {
                                crate::safety::replace_test_libraries(vec![redirected]);
                            }
                            Ok(())
                        })
                    },
                );
                let count = writes.borrow().len();
                let removed = result
                    .as_ref()
                    .is_ok_and(|report| !report.removed.is_empty());
                let kept = std::fs::read(&marker).as_deref().ok() == Some(&b"keep"[..]);
                eprintln!("npm {mode} removed={removed} closes={count} marker={kept}");
                if mode == "separate" {
                    let report = result.unwrap();
                    assert_eq!(report.removed, [name]);
                    assert!(report.failed.is_empty());
                    assert_eq!(count, 6);
                    assert!(!folder.exists() && kept);
                    let session = Path::new(&report.backup_dir);
                    crate::path_seal::verified_seal(session).unwrap();
                    crate::restore::restore_session(session).unwrap();
                    intact(&prefix, &nm, name);
                } else if count != 0 || removed || !kept {
                    unexpected.push(mode);
                } else {
                    intact(&prefix, &nm, name);
                    if matches!(mode, "before_write" | "after_backup") {
                        let report = result.unwrap();
                        assert_eq!(report.failed.len(), 1);
                        crate::path_seal::verified_seal(Path::new(&report.backup_dir)).unwrap();
                    } else {
                        assert!(result.is_err());
                        assert!(!tmp.join("Backup").exists());
                    }
                }
            });
        }
        assert!(
            unexpected.is_empty(),
            "protected packages affected: {unexpected:?}"
        );
    }

    #[test]
    fn npm_selection_carries_the_version_to_the_pinned_manifest() {
        let _lock = crate::backup::lock_backup_env();
        let root = crate::test_support::TempDir::new("npm-version");
        let _backup = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", root.join("Backup"));
        let _store = crate::path_seal::TestStore::new(root.join("seals"));
        let name = "@scope/test";
        let (prefix, nm) = seed(root.path(), name);
        let folder = nm.join(name);
        let file = folder.join("package.json");
        let version = |v: &str| {
            serde_json::json!({"name":name,"version":v,"bin":{"tool":"cli.js"}}).to_string()
        };
        std::fs::write(&file, version("1.0.0")).unwrap();
        let object_id = || {
            crate::fsutil::pin_local_scan_path(&folder)
                .unwrap()
                .last()
                .unwrap()
                .object_id()
                .unwrap()
        };
        let id = object_id();
        let selected = |expected: Option<&str>| {
            serde_json::from_value::<NpmPackageRef>(
                serde_json::json!({"name":name,"path":folder,"object_id":id,"version":expected}),
            )
            .unwrap()
        };
        let requested = [selected(Some("1.0.0"))];
        let later = nm.join("another");
        std::fs::create_dir(&later).unwrap();
        std::fs::write(later.join("package.json"), b"{}").unwrap();
        for raw in [version("2.0.0"), "{}".into(), "{".into()] {
            std::fs::write(&file, &raw).unwrap();
            assert_eq!(object_id(), id);
            let writes = std::cell::Cell::new(0);
            let batch = [wanted("another")[0].clone(), requested[0].clone()];
            let refused = remove_with_backup(&prefix, &nm, &batch, |_, _| {
                writes.set(writes.get() + 1);
                Err("unexpected backup".into())
            });
            assert!(refused.is_err());
            assert_eq!(
                writes.get(),
                0,
                "the entire request is checked before backup"
            );
            assert!(later.join("package.json").is_file());
            assert_eq!(std::fs::read_to_string(&file).unwrap(), raw);
            intact(&prefix, &nm, name);
        }
        std::fs::write(&file, version("1.0.0")).unwrap();
        assert!(collect_targets(&prefix, &nm, &[selected(None)]).is_err());
        crate::executor::begin_cleanup_control();
        let writes = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = writes.clone();
        let report = crate::fsutil::with_delete_observer(
            move |p, done| {
                if done {
                    seen.borrow_mut().push(p.to_owned())
                }
            },
            || remove_with(&prefix, &nm, &requested),
        )
        .unwrap();
        assert_eq!(report.removed, [name]);
        assert!(report.failed.is_empty());
        assert!(!folder.exists());
        for expected in [
            folder.clone(),
            file.clone(),
            folder.join("cli.js"),
            prefix.join("tool"),
            prefix.join("tool.cmd"),
            prefix.join("tool.ps1"),
        ] {
            assert_eq!(
                writes.borrow().iter().filter(|p| **p == expected).count(),
                1
            );
        }
        let session = Path::new(&report.backup_dir);
        crate::path_seal::verified_seal(session).unwrap();
        crate::restore::restore_session(session).unwrap();
        intact(&prefix, &nm, name);
        assert_eq!(std::fs::read_to_string(file).unwrap(), version("1.0.0"));
    }

    #[test]
    fn same_name_in_another_prefix_does_not_match_the_confirmed_package() {
        let tmp = crate::test_support::TempDir::new("npm_confirmation");
        let (first, one) = seed(&tmp.subdir("one"), "tool");
        let (second, two) = seed(&tmp.subdir("two"), "tool");
        let dir = one.join("tool");
        let pins = crate::fsutil::pin_local_scan_path(&dir).unwrap();
        let wanted = [NpmPackageRef {
            name: "tool".into(),
            version: None,
            path: Some(dir.to_str().unwrap().into()),
            object_id: Some(pins.last().unwrap().object_id().unwrap()),
        }];
        drop(pins);
        assert!(collect_targets(&second, &two, &wanted).is_err());
        let changed = [NpmPackageRef {
            path: Some(two.join("tool").to_str().unwrap().into()),
            ..wanted[0].clone()
        }];
        assert!(collect_targets(&second, &two, &changed).is_err());
        assert!(collect_targets(&first, &one, &wanted).is_ok());
        intact(&first, &one, "tool");
        intact(&second, &two, "tool");
    }

    #[test]
    fn npm_backup_refuses_named_streams_and_keeps_the_package() {
        let _env = crate::backup::lock_backup_env();
        let tmp = crate::test_support::TempDir::new("npm-named-streams");
        let _store = crate::path_seal::TestStore::new(tmp.join("seals"));
        let _backup = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", tmp.join("vault"));
        let (prefix, nm) = seed(tmp.path(), "fixture");
        let stream = nm.join("fixture/cli.js:FixtureMetadata");
        std::fs::write(&stream, b"keep this stream").unwrap();

        let error = remove_with(&prefix, &nm, &wanted("fixture")).unwrap_err();
        assert!(error.contains("named data streams"), "{error}");
        intact(&prefix, &nm, "fixture");
        assert_eq!(std::fs::read(stream).unwrap(), b"keep this stream");
    }

    #[test]
    fn generated_cmd_shim_matches_supported_templates() {
        // Opt-in compatibility fixture generated by an installed cmd-shim.
        // The standard suite does not require npm/node to be installed.
        let Some(generator) = std::env::var_os("REMOVA_TEST_CMD_SHIM") else {
            return;
        };
        let _env = crate::backup::lock_backup_env();
        let tmp = crate::test_support::TempDir::new("npm-real-shims");
        let _store = crate::path_seal::TestStore::new(tmp.path().join("seals"));
        let _backup =
            crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", tmp.path().join("vault"));
        for node in [true, false] {
            let root = tmp.subdir(if node { "node" } else { "direct" });
            let (prefix, nm) = seed(&root, "@scope/good");
            // Exercise npm's ordinary leading ./ manifest spelling.
            std::fs::write(
                nm.join("@scope/good/package.json"),
                r#"{"bin":{"tool":"./cli.js"}}"#,
            )
            .unwrap();
            if !node {
                std::fs::write(nm.join("@scope/good/cli.js"), b"plain executable fixture").unwrap();
            }
            let status = std::process::Command::new("node")
                .arg("-e").arg("require(process.argv[1])(process.argv[2], process.argv[3]).catch(e=>{console.error(e);process.exitCode=1})")
                .arg(&generator).arg(nm.join("@scope/good/./cli.js")).arg(prefix.join("tool"))
                .status().unwrap();
            assert!(status.success());
            let held = collect_targets(&prefix, &nm, &wanted("@scope/good")).unwrap();
            assert_eq!(held[0].files.len(), 4);
            let originals: std::collections::BTreeMap<_, _> = [".cmd", ".ps1", ""]
                .iter()
                .map(|ext| {
                    let path = prefix.join(format!("tool{ext}"));
                    (
                        path.to_string_lossy().into_owned(),
                        std::fs::read(path).unwrap(),
                    )
                })
                .collect();
            drop(held);
            let manifest_bytes = std::fs::read(nm.join("@scope/good/package.json")).unwrap();
            let error =
                remove_with_backup(&prefix, &nm, &wanted("@scope/good"), |targets, session| {
                    backup_targets_with(
                        targets,
                        session,
                        crate::backup::SECURE_TREE_BUDGET as usize,
                        |stage, _| {
                            std::fs::write(stage.join("files/0_npm"), b"copy collision").unwrap();
                            Ok(())
                        },
                        |_| panic!("copy collision must fail before sealing"),
                    )
                })
                .unwrap_err();
            assert!(error.contains("copy:"), "{error}");
            assert_eq!(
                std::fs::read(nm.join("@scope/good/package.json")).unwrap(),
                manifest_bytes
            );
            for (original, bytes) in &originals {
                assert_eq!(std::fs::read(original).unwrap(), *bytes);
            }
            let report =
                remove_with_backup(&prefix, &nm, &wanted("@scope/good"), |targets, session| {
                    backup_targets(targets, session)?;
                    let files = session.join("files");
                    let map: std::collections::BTreeMap<String, String> = serde_json::from_slice(
                        &std::fs::read(files.join("path_map.json")).unwrap(),
                    )
                    .unwrap();
                    let shim = map
                        .iter()
                        .find(|(_, original)| Path::new(original) == prefix.join("tool.cmd"));
                    let (key, _) = shim.expect("command shim is backed up");
                    std::fs::remove_file(files.join(key)).unwrap();
                    Ok(())
                })
                .unwrap();
            assert!(report.removed.is_empty());
            assert_eq!(report.failed.len(), 1);
            assert!(report.failed[0].contains("backup copy could not be verified"));
            assert_eq!(
                std::fs::read(nm.join("@scope/good/package.json")).unwrap(),
                manifest_bytes
            );
            for (original, bytes) in &originals {
                assert_eq!(std::fs::read(original).unwrap(), *bytes);
            }
            let report = remove_with(&prefix, &nm, &wanted("@scope/good")).unwrap();
            assert!(report.failed.is_empty(), "{:?}", report.failed);
            assert_eq!(report.removed, ["@scope/good"]);
            let session = Path::new(&report.backup_dir);
            assert!(session.starts_with(tmp.path()));
            let seal = crate::path_seal::verified_seal(session).unwrap();
            let manifest = crate::path_seal::read_file_manifest(
                session,
                seal.file_manifest_digest
                    .as_deref()
                    .expect("npm payload seal"),
            )
            .unwrap();
            let map: std::collections::BTreeMap<String, String> = serde_json::from_slice(
                &std::fs::read(session.join("files/path_map.json")).unwrap(),
            )
            .unwrap();
            // Restore only this fixture's shim bytes by the exported path map;
            // this is not a claim that the public restore IPC was executed.
            for (rel, original) in map {
                assert!(manifest.contains_key(&format!("files/{rel}")));
                if let Some(expected) = originals.get(&original) {
                    let bytes = std::fs::read(session.join("files").join(rel)).unwrap();
                    assert_eq!(&bytes, expected);
                    std::fs::write(&original, bytes).unwrap();
                    assert_eq!(std::fs::read(original).unwrap(), *expected);
                }
            }
        }
    }

    #[test]
    fn bin_keys_are_single_safe_file_stems() {
        for stem in [
            "../outside",
            r"..\outside",
            r"C:\outside",
            "C:outside",
            "shim:stream",
            "CON",
            "nul.js",
            "COM1",
            "lpt9.cmd",
            "tool.",
            "tool ",
            ".",
            "..",
            "",
        ] {
            assert!(!safe_bin_stem(stem), "unsafe key: {stem}");
        }
        for stem in ["tool", "tool-cli", "tool_2", "tool.js", "COM10"] {
            assert!(safe_bin_stem(stem));
        }
    }

    #[test]
    fn manifest_and_foreign_shim_fail_closed() {
        let tmp = crate::test_support::TempDir::new("npm-admission");
        let (prefix, nm) = seed(tmp.path(), "good");
        std::fs::write(
            prefix.join("tool.cmd"),
            shim_templates("node_modules/other/cli.js", true)[0].as_bytes(),
        )
        .unwrap();
        assert!(collect_targets(&prefix, &nm, &wanted("good"))
            .err()
            .unwrap()
            .contains("ownership"));
        assert!(collect_targets(&prefix, &nm, &wanted("../good")).is_err());
        for raw in [
            "{",
            r#"{"bin":{"../escape":"cli.js"}}"#,
            r#"{"bin":{"CON":"cli.js"}}"#,
            r#"{"bin":{"tool":"../other/cli.js"}}"#,
            r#"{"bin":{"tool":3}}"#,
        ] {
            std::fs::write(nm.join("good/package.json"), raw).unwrap();
            assert!(collect_targets(&prefix, &nm, &wanted("good")).is_err());
        }
        intact(&prefix, &nm, "good");
    }

    #[test]
    fn isolated_backup_then_exact_handle_delete() {
        let _env = crate::backup::lock_backup_env();
        let tmp = crate::test_support::TempDir::new("npm-remove");
        let _store = crate::path_seal::TestStore::new(tmp.path().join("seals"));
        let _backup =
            crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", tmp.path().join("vault"));
        let (prefix, nm) = seed(tmp.path(), "@scope/good");
        std::fs::create_dir_all(nm.join(".bin")).unwrap();
        std::fs::write(nm.join(".bin/tool.cmd"), b"unrelated local layout").unwrap();
        let report = remove_with(&prefix, &nm, &wanted("@scope/good")).unwrap();
        assert_eq!(report.removed, ["@scope/good"]);
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        assert!(!nm.join("@scope/good").exists());
        assert!(!prefix.join("tool.cmd").exists());
        assert!(nm.join(".bin/tool.cmd").exists());
        let session = Path::new(&report.backup_dir);
        assert!(session.starts_with(tmp.path()));
        assert!(crate::path_seal::verified_seal(session).is_ok());
        let map: std::collections::BTreeMap<String, String> =
            serde_json::from_slice(&std::fs::read(session.join("files/path_map.json")).unwrap())
                .unwrap();
        assert_eq!(map.len(), 4);
        for (rel, original) in map {
            let saved = session.join("files").join(rel);
            if original.ends_with("good") {
                assert!(saved.join("cli.js").is_file());
            } else {
                assert!(saved.is_file());
            }
        }
    }

    #[test]
    fn admitted_package_survives_session_copy_and_seal_failures() {
        let _env = crate::backup::lock_backup_env();
        let tmp = crate::test_support::TempDir::new("npm-backup-fail");
        let seals = tmp.path().join("seals");
        let _store = crate::path_seal::TestStore::new(seals.clone());
        let (prefix, nm) = seed(tmp.path(), "keepme");
        let snapshot = || {
            let mut paths = vec![nm.join("keepme/package.json"), nm.join("keepme/cli.js")];
            paths.extend(
                [".cmd", ".ps1", ""]
                    .iter()
                    .map(|ext| prefix.join(format!("tool{ext}"))),
            );
            paths
                .into_iter()
                .map(|p| (p.clone(), std::fs::read(p).unwrap()))
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let original = snapshot();
        let blocked = tmp.path().join("blocked");
        std::fs::write(&blocked, b"not a directory").unwrap();
        {
            let _backup = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", &blocked);
            let e = remove_with(&prefix, &nm, &wanted("keepme")).unwrap_err();
            assert!(e.contains("backup session failed"), "{e}");
            assert_eq!(snapshot(), original);
            intact(&prefix, &nm, "keepme");
        }
        let _backup =
            crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", tmp.path().join("vault"));
        for _ in 0..2 {
            let mut created = PathBuf::new();
            let error = remove_with_backup(&prefix, &nm, &wanted("keepme"), |_, session| {
                created = session.to_owned();
                Err("capacity limit".into())
            })
            .unwrap_err();
            assert!(error.contains("capacity limit") && !created.exists());
            assert_eq!(original, snapshot());
        }
        let mut partial = PathBuf::new();
        remove_with_backup(&prefix, &nm, &wanted("keepme"), |_, session| {
            partial = session.join("partial-copy");
            std::fs::write(&partial, "preserved").unwrap();
            Err("incomplete backup".into())
        })
        .unwrap_err();
        assert_eq!(std::fs::read(partial).unwrap(), b"preserved");
        let e = remove_with_backup(&prefix, &nm, &wanted("keepme"), |targets, session| {
            backup_targets_with(
                targets,
                session,
                crate::backup::SECURE_TREE_BUDGET as usize,
                |stage, _| {
                    std::fs::write(stage.join("files/0_npm"), b"copy collision").unwrap();
                    Ok(())
                },
                |_| panic!("copy failure must precede seal"),
            )
        })
        .unwrap_err();
        assert!(e.contains("backup failed") && e.contains("copy:"), "{e}");
        assert_eq!(snapshot(), original);
        intact(&prefix, &nm, "keepme");
        let e = remove_with_backup(&prefix, &nm, &wanted("keepme"), |targets, session| {
            backup_targets_with(
                targets,
                session,
                crate::backup::SECURE_TREE_BUDGET as usize,
                |_, _| Ok(()),
                |session| {
                    assert!(
                        session.join("files/path_map.json").is_file(),
                        "copy reached publication"
                    );
                    std::fs::create_dir(seals.join(format!(
                        "{}.seal.json",
                        session.file_name().unwrap().to_string_lossy()
                    )))
                    .unwrap();
                    Ok(())
                },
            )
        })
        .unwrap_err();
        assert!(e.contains("backup failed"), "{e}");
        assert_eq!(snapshot(), original);
        intact(&prefix, &nm, "keepme");
    }

    #[test]
    fn no_bin_preserves_unrelated_prefix_shims_and_links_are_refused() {
        let _env = crate::backup::lock_backup_env();
        let tmp = crate::test_support::TempDir::new("npm-no-bin");
        let _store = crate::path_seal::TestStore::new(tmp.path().join("seals"));
        let _backup =
            crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", tmp.path().join("vault"));
        let (prefix, nm) = seed(tmp.path(), "quiet");
        std::fs::write(nm.join("quiet/package.json"), b"{}").unwrap();
        let bytes = std::fs::read(prefix.join("tool.cmd")).unwrap();
        let report = remove_with(&prefix, &nm, &wanted("quiet")).unwrap();
        assert_eq!(report.removed, ["quiet"]);
        assert_eq!(std::fs::read(prefix.join("tool.cmd")).unwrap(), bytes);
        let target = tmp.subdir("elsewhere");
        std::fs::write(target.join("package.json"), b"{}").unwrap();
        let link = nm.join("linked");
        assert!(
            std::process::Command::new(crate::regops::sys_tool("cmd.exe"))
                .args(["/c", "mklink", "/J"])
                .arg(&link)
                .arg(&target)
                .status()
                .unwrap()
                .success()
        );
        assert!(collect_targets(&prefix, &nm, &wanted("linked")).is_err());
        assert_eq!(std::fs::read(target.join("package.json")).unwrap(), b"{}");
    }

    #[test]
    fn held_targets_refuse_ancestor_file_and_manifest_replacement() {
        let tmp = crate::test_support::TempDir::new("npm-pins");
        let (prefix, nm) = seed(tmp.path(), "good");
        let held = collect_targets(&prefix, &nm, &wanted("good")).unwrap();
        for path in [
            &prefix,
            &nm,
            &nm.join("good"),
            &nm.join("good/package.json"),
            &prefix.join("tool.cmd"),
        ] {
            assert!(
                std::fs::rename(path, path.with_extension("moved")).is_err(),
                "{}",
                path.display()
            );
        }
        assert!(std::fs::write(prefix.join("tool.cmd"), b"replacement").is_err());
        assert!(std::fs::write(nm.join("good/package.json"), b"{}").is_err());
        drop(held);
        intact(&prefix, &nm, "good");
    }
}
