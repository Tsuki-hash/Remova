use crate::fsutil::PinnedLocalDeleteTree;
use crate::npmglobals::{bin_entries, package_path};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const GLOBAL: &str = "Data/global";
const LAYOUT: &str = "Yarn layout is outside the supported standalone-package profile";

pub(super) struct Removal {
    pub files: Vec<PathBuf>,
    pub metadata: [(PathBuf, String); 3],
}

fn read(tree: &PinnedLocalDeleteTree, relative: &Path) -> Result<String, String> {
    tree.read_text(&tree.path().join(relative))
        .map_err(|e| format!("{}: {e}", relative.display()))
}

fn json(tree: &PinnedLocalDeleteTree, path: &Path) -> Result<Value, String> {
    serde_json::from_str(&read(tree, path)?).map_err(|e| e.to_string())
}

fn empty_field(value: &Value, key: &str) -> bool {
    value.get(key).is_none_or(|v| {
        v.as_object().is_some_and(|v| v.is_empty()) || v.as_array().is_some_and(|v| v.is_empty())
    })
}

fn no_deps(manifest: &Value) -> bool {
    [
        "dependencies",
        "optionalDependencies",
        "peerDependencies",
        "bundleDependencies",
        "bundledDependencies",
        "devDependencies",
    ]
    .iter()
    .all(|key| empty_field(manifest, key))
}

fn stringify(value: &Value) -> Result<String, String> {
    serde_json::to_string_pretty(value)
        .map(|s| s + "\n")
        .map_err(|e| e.to_string())
}

fn remove_lock_entry(
    lock: &str,
    patterns: &BTreeSet<String>,
    remove: &str,
) -> Result<String, String> {
    let lock = lock.replace("\r\n", "\n");
    if !lock
        .lines()
        .take(5)
        .any(|line| line == "# yarn lockfile v1")
    {
        return Err(LAYOUT.into());
    }
    let mut seen = BTreeSet::new();
    let mut keep = true;
    let mut result = String::new();
    for line in lock.split_inclusive('\n') {
        let text = line.trim_end();
        if !text.is_empty() && !text.starts_with('#') {
            if text.starts_with("  ") {
                if !["  version ", "  resolved ", "  integrity "]
                    .iter()
                    .any(|p| text.starts_with(p))
                {
                    return Err(LAYOUT.into());
                }
            } else {
                let header = text.strip_suffix(':').ok_or(LAYOUT)?;
                let key: String = if header.starts_with('"') {
                    serde_json::from_str(header).map_err(|_| LAYOUT)?
                } else {
                    header.into()
                };
                if !patterns.contains(&key) || !seen.insert(key.clone()) {
                    return Err(LAYOUT.into());
                }
                keep = key != remove;
            }
        }
        if keep {
            result.push_str(line);
        }
    }
    if seen != *patterns {
        return Err(LAYOUT.into());
    }
    Ok(result)
}

fn shell_shim(program: &str, target: &str) -> String {
    let head = "#!/bin/sh\nbasedir=$(dirname \"$(echo \"$0\" | sed -e 's,\\\\,/,g')\")\n\ncase \x60uname\x60 in\n    *CYGWIN*) basedir=\x60cygpath -w \"$basedir\"\x60;;\nesac\n\n";
    format!("{head}if [ -x \"$basedir/{program}\" ]; then\n  \"$basedir/{program}\"  \"$basedir/{target}\" \"$@\"\n  ret=$?\nelse \n  {program}  \"$basedir/{target}\" \"$@\"\n  ret=$?\nfi\nexit $ret\n")
}

fn cmd_node_shim(target: &str) -> String {
    let target = target.replace('/', "\\");
    format!("@IF EXIST \"%~dp0\\node.exe\" (\n  \"%~dp0\\node.exe\"  \"%~dp0\\{target}\" %*\n) ELSE (\n  @SETLOCAL\n  @SET PATHEXT=%PATHEXT:;.JS;=;%\n  node  \"%~dp0\\{target}\" %*\n)")
}

fn add_shims(
    tree: &PinnedLocalDeleteTree,
    name: &str,
    pkg: &Path,
    raw: &str,
    files: &mut Vec<PathBuf>,
) -> Result<(), String> {
    for (stem, target) in bin_entries(raw, name)? {
        if !read(tree, &pkg.join(&target))?.starts_with("#!/usr/bin/env node") {
            return Err(LAYOUT.into());
        }
        let node = format!("../{name}/{target}");
        let outer = format!("../Data/global/node_modules/.bin/{stem}");
        let cmd_target = outer.replace('/', "\\");
        let shims = [
            (
                format!("{GLOBAL}/node_modules/.bin/{stem}"),
                shell_shim("node", &node),
            ),
            (
                format!("{GLOBAL}/node_modules/.bin/{stem}.cmd"),
                cmd_node_shim(&node),
            ),
            (format!("bin/{stem}"), shell_shim("/bin/sh", &outer)),
            (
                format!("bin/{stem}.cmd"),
                format!("@\"%~dp0\\{cmd_target}.cmd\"   %*\n"),
            ),
        ];
        for (path, expected) in shims {
            let relative = PathBuf::from(path);
            let absolute = tree.path().join(&relative);
            if !tree.contains_file(&absolute)
                || read(tree, &relative)?.replace("\r\n", "\n") != expected
            {
                return Err(format!(
                    "Yarn could not verify ownership of {}",
                    relative.display()
                ));
            }
            files.push(relative);
        }
    }
    Ok(())
}

pub(super) fn plan(
    tree: &PinnedLocalDeleteTree,
    selection: &super::YarnSelection,
) -> Result<Removal, String> {
    let selected = selection.name.as_str();
    let modules = Path::new(GLOBAL).join("node_modules");
    let manifest_path = Path::new(GLOBAL).join("package.json");
    let lock_path = Path::new(GLOBAL).join("yarn.lock");
    let integrity_path = modules.join(".yarn-integrity");
    let mut manifest = json(tree, &manifest_path)?;
    if manifest.as_object().is_none_or(|m| m.len() != 1) {
        return Err(LAYOUT.into());
    }
    let deps = manifest
        .get_mut("dependencies")
        .and_then(Value::as_object_mut)
        .ok_or(LAYOUT)?;
    if !deps.contains_key(selected) {
        return Err("Yarn package is no longer a direct dependency".into());
    }
    let mut packages = BTreeMap::new();
    let mut bin_names = BTreeSet::new();
    let mut selected_raw = String::new();
    for (name, spec) in deps.iter() {
        if spec.as_str().is_none_or(str::is_empty) {
            return Err(LAYOUT.into());
        }
        let path = package_path(&modules, name)?;
        let raw = read(tree, &path.join("package.json"))?;
        let package: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        if package.get("name").and_then(Value::as_str) != Some(name) || !no_deps(&package) {
            return Err(LAYOUT.into());
        }
        for (stem, _) in bin_entries(&raw, name)? {
            if !bin_names.insert(stem.to_ascii_lowercase()) {
                return Err(format!("Yarn packages share the command name {stem}"));
            }
        }
        if name == selected {
            let directory = tree.path().join(&path);
            if directory != Path::new(&selection.path)
                || tree.directory_object_id(&directory).ok().as_ref() != Some(&selection.object_id)
                || selection
                    .version
                    .as_ref()
                    .is_some_and(|v| package["version"].as_str() != Some(v.as_str()))
            {
                return Err("yarn:package_changed".into());
            }
            selected_raw = raw;
        }
        packages.insert(name.clone(), path);
    }
    for path in tree
        .relative_identities()
        .map_err(|e| e.to_string())?
        .keys()
    {
        if let Ok(relative) = path.strip_prefix(&modules) {
            if !relative.as_os_str().is_empty()
                && !relative.starts_with(".bin")
                && relative != Path::new(".yarn-integrity")
                && !packages
                    .values()
                    .any(|package| package.starts_with(path) || path.starts_with(package))
            {
                return Err(LAYOUT.into());
            }
            if relative
                .components()
                .any(|component| component.as_os_str() == "node_modules")
            {
                return Err(LAYOUT.into());
            }
        }
    }

    let mut integrity = json(tree, &integrity_path)?;
    if !["linkedModules", "files", "artifacts", "flags"]
        .iter()
        .all(|key| empty_field(&integrity, key))
    {
        return Err(LAYOUT.into());
    }
    let top = integrity
        .get_mut("topLevelPatterns")
        .and_then(Value::as_array_mut)
        .ok_or(LAYOUT)?;
    let patterns: BTreeSet<_> = top
        .iter()
        .map(|v| v.as_str().ok_or(LAYOUT).map(str::to_owned))
        .collect::<Result<_, _>>()?;
    if patterns.len() != packages.len() || patterns.len() != top.len() {
        return Err(LAYOUT.into());
    }
    let matching = |name: &str| {
        let prefix = format!("{name}@");
        let mut matches = patterns.iter().filter(|value| value.starts_with(&prefix));
        let first = matches.next().ok_or(LAYOUT)?;
        if matches.next().is_some() {
            return Err(LAYOUT);
        }
        Ok(first.clone())
    };
    for name in packages.keys() {
        matching(name)?;
    }
    let key = matching(selected)?;
    top.retain(|item| item.as_str() != Some(key.as_str()));
    let entries = integrity
        .get_mut("lockfileEntries")
        .and_then(Value::as_object_mut)
        .ok_or(LAYOUT)?;
    if !entries.keys().cloned().eq(patterns.iter().cloned()) {
        return Err(LAYOUT.into());
    }
    entries.remove(&key);
    let lock = remove_lock_entry(&read(tree, &lock_path)?, &patterns, &key)?;

    let pkg = packages.get(selected).ok_or(LAYOUT)?;
    let parent = pkg.parent().ok_or(LAYOUT)?;
    let package_root = if parent != modules
        && !packages
            .values()
            .any(|other| other != pkg && other.starts_with(parent))
    {
        parent.to_path_buf()
    } else {
        pkg.clone()
    };
    let mut files = vec![package_root];
    add_shims(tree, selected, pkg, &selected_raw, &mut files)?;
    deps.remove(selected);
    Ok(Removal {
        files,
        metadata: [
            (manifest_path, stringify(&manifest)?),
            (lock_path, lock),
            (integrity_path, stringify(&integrity)?),
        ],
    })
}
