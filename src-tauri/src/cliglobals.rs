//! Global CLI package inventory (npm / pnpm / yarn) — read-only (M4).
//!
//! Lists what is provably there: npm and yarn-classic global `node_modules`
//! trees (package name from the directory, version from its package.json),
//! and pnpm global command shims (the store layout is link-based and private
//! to pnpm, so shims are the honest inventory). Deletion gates come later,
//! one manager at a time; this module never removes anything.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const ITEM_CAP: usize = 500;
const SIZE_ENTRY_BUDGET: usize = 30_000;
const MANIFEST_BYTE_BUDGET: usize = 8 * 1024 * 1024;
const ROOT_ENTRY_LIMIT: usize = 2500;
const SCOPE_ENTRY_LIMIT: usize = 1000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliGlobalItem {
    /// "npm" | "pnpm" | "yarn"
    pub manager: String,
    /// Package name (`@scope/name` for scopes) or shim stem for pnpm.
    pub name: String,
    #[serde(default)]
    pub version: Option<String>,
    pub path: String,
    #[serde(default)]
    pub size_kb: i64,
    #[serde(default)]
    pub size_capped: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub yarn_direct: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliGlobalScanResult {
    pub items: Vec<CliGlobalItem>,
    #[serde(default)]
    pub omitted: u32,
    /// Managers whose root was not found or not readable — reported, never silent.
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub completeness: crate::scan_contract::ScanCompleteness,
}

/// Injectable roots so the layout walk is testable against fixtures.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CliRoots {
    pub npm_prefix: Option<PathBuf>,
    /// Why the npm root could not be resolved. Set when a configuration this
    /// machine names could not be read, or holds a prefix npm would not read
    /// as a path. Not configuring a root is not a failure and leaves it unset.
    pub npm_unresolved: Option<String>,
    pub pnpm_home: Option<PathBuf>,
    pub yarn_global: Option<PathBuf>,
}

/// Why the npm root could not be resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NpmRootFailure {
    /// A configuration file this machine points at could not be read.
    Unreadable(&'static str),
    /// The configuration holds a prefix npm would not read as a path.
    Unresolved,
}

impl NpmRootFailure {
    /// The line the residue diagnostics show for a missing npm root.
    fn note(self) -> String {
        match self {
            Self::Unreadable(file) => format!("npm: {file} unreadable"),
            Self::Unresolved => "npm: prefix setting unreadable".into(),
        }
    }
}

pub fn roots_from_env() -> CliRoots {
    let var = |k: &str| std::env::var_os(k).map(PathBuf::from);
    // npm resolves prefix from the environment, then user config, then global
    // config, then the platform default.
    let explicit_config = var("NPM_CONFIG_USERCONFIG").is_some_and(|p| !p.as_os_str().is_empty());
    let user = read_npm_config(npmrc_path().as_deref(), explicit_config, "user config");
    // pnpm and yarn only borrow from the user configuration. When it could not
    // be read they keep their platform defaults and are still scanned.
    let user_path = |key: &str| match user.as_ref() {
        Ok(raw) => match npmrc_value(raw.as_deref().unwrap_or_default(), key) {
            Ok(NpmrcValue::Path(path)) => Some(path),
            _ => None,
        },
        Err(_) => None,
    };
    let pnpm_home = var("PNPM_HOME")
        .filter(|p| !p.as_os_str().is_empty())
        .or_else(|| user_path("global-bin-dir"))
        .or_else(|| var("LOCALAPPDATA").map(|local| local.join("pnpm")));
    let yarn_global = var("YARN_GLOBAL_FOLDER")
        .filter(|p| !p.as_os_str().is_empty())
        .or_else(yarnrc_global_folder)
        .or_else(|| var("LOCALAPPDATA").map(|local| local.join(r"Yarn\Data\global")));
    let npm = resolve_npm_prefix(
        var("npm_config_prefix"),
        user.as_ref()
            .map(|raw| raw.as_deref())
            .map_err(|failure| *failure),
        var("NPM_CONFIG_GLOBALCONFIG"),
        var("APPDATA"),
    );
    // No root is handed on from a configuration that could not be read: the
    // package list reports npm as not scanned, and removal refuses the same way.
    let (npm_prefix, npm_unresolved) = match npm {
        Ok(prefix) => (prefix, None),
        Err(failure) => (None, Some(failure.note())),
    };
    CliRoots {
        npm_prefix,
        npm_unresolved,
        pnpm_home,
        yarn_global,
    }
}

fn read_npm_config(
    path: Option<&Path>,
    explicit: bool,
    file: &'static str,
) -> Result<Option<String>, NpmRootFailure> {
    let Some(path) = path else {
        return Ok(None);
    };
    match crate::fsutil::read_local_scan_text(path) {
        Ok(contents) => Ok(Some(contents)),
        // A file this machine never had is simply not configured.
        Err(error) if !explicit && error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(NpmRootFailure::Unreadable(file)),
    }
}

fn resolve_npm_prefix(
    env_prefix: Option<PathBuf>,
    user_config: Result<Option<&str>, NpmRootFailure>,
    env_global_config: Option<PathBuf>,
    appdata: Option<PathBuf>,
) -> Result<Option<PathBuf>, NpmRootFailure> {
    if let Some(path) = env_prefix.filter(|p| !p.as_os_str().is_empty()) {
        return Ok(Some(path));
    }
    let user = user_config?.unwrap_or_default();
    let read =
        |raw: &str, key: &str| npmrc_value(raw, key).map_err(|()| NpmRootFailure::Unresolved);
    match read(user, "prefix")? {
        NpmrcValue::Path(path) => return Ok(Some(path)),
        NpmrcValue::NotAPath => return Err(NpmRootFailure::Unresolved),
        NpmrcValue::Unset => {}
    }
    // `globalconfig` only names the file read next. Without a path in it npm
    // reads no global configuration, which is not a failure.
    let configured_global = match env_global_config.filter(|p| !p.as_os_str().is_empty()) {
        Some(path) => Some(path),
        None => match read(user, "globalconfig")? {
            NpmrcValue::Path(path) => Some(path),
            _ => None,
        },
    };
    let explicit = configured_global.is_some();
    let default_prefix = appdata.map(|appdata| appdata.join("npm"));
    let global_path =
        configured_global.or_else(|| default_prefix.as_ref().map(|p| p.join("etc").join("npmrc")));
    let config = read_npm_config(global_path.as_deref(), explicit, "global config")?;
    Ok(
        match read(config.as_deref().unwrap_or_default(), "prefix")? {
            NpmrcValue::Path(path) => Some(path),
            NpmrcValue::NotAPath => return Err(NpmRootFailure::Unresolved),
            NpmrcValue::Unset => default_prefix,
        },
    )
}

pub(crate) fn npmrc_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("NPM_CONFIG_USERCONFIG").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(path));
    }
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(|home| PathBuf::from(home).join(".npmrc"))
}

/// Yarn classic stores its global folder in `~/.yarnrc` as `global-folder "…"`.
fn yarnrc_global_folder() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)?;
    yarnrc_global_folder_at(&home.join(".yarnrc"))
}

fn yarnrc_global_folder_at(path: &Path) -> Option<PathBuf> {
    let raw = crate::fsutil::read_local_scan_text(path).ok()?;
    let mut found: Option<PathBuf> = None;
    for line in raw.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        if key != "global-folder" {
            continue;
        }
        let value = value.trim().trim_matches(|c| c == '"' || c == '\'');
        if value.is_empty() {
            continue;
        }
        found = expand_env_vars(value, 128 * 1024).map(PathBuf::from);
    }
    found
}

#[cfg(test)]
fn npmrc_value_at(path: &Path, key: &str) -> Option<PathBuf> {
    match npmrc_value(&crate::fsutil::read_local_scan_text(path).ok()?, key) {
        Ok(NpmrcValue::Path(path)) => Some(path),
        _ => None,
    }
}

/// One key of an npmrc as npm's INI reader leaves it.
#[derive(Debug, PartialEq, Eq)]
enum NpmrcValue {
    /// No assignment at the top level.
    Unset,
    Path(PathBuf),
    /// Assigned, but to nothing npm reads as a path: an empty value, a bare
    /// word, a list, a boolean, or a section of the same name. npm does not
    /// resolve a prefix from such a file.
    NotAPath,
}

/// Read one key from an npmrc text the way npm does, with `%VAR%` / `${VAR}`
/// expansion. npm applies ini last-wins semantics, so a repeated key resolves
/// to its last value. `Err` means a value could not be expanded within bounds.
fn npmrc_value(raw: &str, key: &str) -> Result<NpmrcValue, ()> {
    let mut found = NpmrcValue::Unset;
    // npm scopes a key to the section it sits in, so only the lines before the
    // first section header are top-level, and its environment layer lower-cases
    // names before matching, so `PREFIX` is not the `prefix` npm reads.
    let mut top_level = true;
    for line in raw.split(['\r', '\n']) {
        let bare = line.trim_start_matches('\u{feff}');
        let text = bare.trim();
        if text.is_empty() || text.starts_with(['#', ';']) {
            continue;
        }
        // A header is `[name]` alone on its line, from the first column. Any
        // other line that starts with `[` is an ordinary key.
        if let Some(name) = line.strip_prefix('[').and_then(section_name) {
            let section = ini_name(name);
            top_level = false;
            // A section named like the key takes its place while the key holds
            // no value, and a dotted section nests under that name.
            let nests = first_dot(&section).is_some_and(|dot| &section[..dot] == key);
            if nests || (section == key && !matches!(found, NpmrcValue::Path(_))) {
                found = NpmrcValue::NotAPath;
            }
            continue;
        }
        if !top_level {
            continue;
        }
        let Some((name, value)) = ini_assignment(bare) else {
            continue;
        };
        let listed = name.len() > 2 && name.ends_with("[]");
        let name = if listed {
            &name[..name.len() - 2]
        } else {
            name.as_str()
        };
        if name != key {
            continue;
        }
        found = match (listed, value) {
            // `prefix[]=` is a list, and a line with no `=` sets the key to true.
            (true, _) | (_, None) => NpmrcValue::NotAPath,
            (false, Some(value)) => npmrc_assigned(&value),
        };
    }
    Ok(found)
}

/// What one assignment leaves the key as.
fn npmrc_assigned(value: &str) -> NpmrcValue {
    let value = npmrc_path_text(value);
    // An empty prefix resolves to npm's working directory, and npm turns these
    // three into literals before it ever looks for a path.
    if value.is_empty() || matches!(value.as_str(), "true" | "false" | "null") {
        return NpmrcValue::NotAPath;
    }
    expand_env_vars(&value, 128 * 1024)
        .and_then(
            |v| match v.strip_prefix("~/").or_else(|| v.strip_prefix(r"~\")) {
                Some(rest) => std::env::var_os("HOME")
                    .filter(|home| !home.is_empty())
                    .or_else(|| std::env::var_os("USERPROFILE"))
                    .map(|home| PathBuf::from(home).join(rest)),
                None => Some(PathBuf::from(v)),
            },
        )
        .map_or(NpmrcValue::NotAPath, NpmrcValue::Path)
}

/// A line npm reads as `key=value`, or as a key set to `true` without `=`.
fn ini_assignment(line: &str) -> Option<(String, Option<String>)> {
    let (key, value) = match line.split_once('=') {
        Some((key, value)) => (key, Some(value)),
        None => (line, None),
    };
    if key.is_empty() {
        // `=value` matches nothing in npm's grammar.
        return None;
    }
    Some((ini_name(key), value.map(str::to_owned)))
}

/// The name in a line that opens a section, if the line is one: the first `]`
/// ends the name and only whitespace may follow it.
fn section_name(after_bracket: &str) -> Option<&str> {
    let (name, after) = after_bracket.split_once(']')?;
    after.trim().is_empty().then_some(name)
}

/// Where npm splits a section name: the first dot no backslash precedes.
fn first_dot(section: &str) -> Option<usize> {
    section
        .char_indices()
        .find(|(index, ch)| *ch == '.' && (*index == 0 || !section[..*index].ends_with('\\')))
        .map(|(index, _)| index)
}

/// npm's reading of an INI key or section name: trimmed, unquoted and cut at
/// an unescaped `;` or `#`. A double-quoted name is JSON, so `"prefix"` is
/// the `prefix` key.
fn ini_name(raw: &str) -> String {
    let text = raw.trim();
    if let Some(inner) = text
        .strip_prefix('\'')
        .and_then(|rest| rest.strip_suffix('\''))
    {
        return serde_json::from_str(inner).unwrap_or_else(|_| inner.to_owned());
    }
    match text
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
    {
        Some(_) => serde_json::from_str(text).unwrap_or_else(|_| text.to_owned()),
        None => ini_unescaped(text),
    }
}

/// An unquoted INI token: everything up to the first `;` or `#`, with `\;`,
/// `\#` and `\\` unescaped and every other backslash kept.
fn ini_unescaped(text: &str) -> String {
    let mut value = String::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '#' | ';' => break,
            '\\' if matches!(chars.peek(), Some('\\' | '#' | ';')) => {
                value.push(chars.next().unwrap())
            }
            _ => value.push(ch),
        }
    }
    value.trim_end().into()
}

// npm's INI reader treats unescaped # and ; as comments in unquoted values.
fn npmrc_path_text(raw: &str) -> String {
    let text = raw.trim();
    for quote in ['"', '\''] {
        if let Some(quoted) = text.strip_prefix(quote).and_then(|v| v.strip_suffix(quote)) {
            if quote == '"' {
                if let Ok(path) = serde_json::from_str::<String>(text) {
                    if !path.chars().any(char::is_control) {
                        return path;
                    }
                }
            }
            return quoted.to_owned();
        }
    }
    ini_unescaped(text)
}

/// npmrc values may use either Windows (`%APPDATA%`) or npm (`${HOME}`)
/// variable syntax. Unknown variables stay literal.
pub(crate) fn expand_env_vars(raw: &str, limit: usize) -> Option<String> {
    expand_vars_with(raw, limit, |key| std::env::var_os(key))
}

pub(crate) fn expand_vars_with(
    raw: &str,
    limit: usize,
    lookup: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Option<String> {
    if raw.len() > limit {
        return None;
    }
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        let rest = &raw[i..];
        let variable = rest
            .strip_prefix("${")
            .and_then(|name| name.find('}').map(|end| (&name[..end], end + 3)))
            .or_else(|| {
                rest.strip_prefix('%')
                    .and_then(|name| name.find('%').map(|end| (&name[..end], end + 2)))
            });
        if let Some((value, consumed)) =
            variable.and_then(|(key, len)| lookup(key).map(|value| (value, len)))
        {
            let value = value.to_string_lossy();
            if value.len() > limit - out.len() {
                return None;
            }
            out.push_str(&value);
            i += consumed;
            continue;
        }

        let ch = rest.chars().next().expect("char boundary");
        if ch.len_utf8() > limit - out.len() {
            return None;
        }
        out.push(ch);
        i += ch.len_utf8();
    }
    Some(out)
}

/// Read `"version"` out of a package.json without failing the listing.
fn package_version(pkg_dir: &Path, budget: &mut PackageScanBudget) -> Option<String> {
    let limit = budget.manifest_bytes.min(1024 * 1024);
    if limit == 0 {
        budget.manifests_capped = true;
        return None;
    }
    let raw = match crate::fsutil::read_local_scan_text_with_limit(
        &pkg_dir.join("package.json"),
        limit,
    ) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => {
            budget.manifest_bytes -= limit;
            budget.manifests_capped = true;
            return None;
        }
    };
    budget.manifest_bytes -= raw.len();
    let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
    v.get("version")?
        .as_str()
        .filter(|version| version.len() <= 256)
        .map(str::to_string)
}

struct PackageScanBudget {
    manifest_bytes: usize,
    manifests_capped: bool,
}

impl Default for PackageScanBudget {
    fn default() -> Self {
        Self {
            manifest_bytes: MANIFEST_BYTE_BUDGET,
            manifests_capped: false,
        }
    }
}

#[cfg(all(test, windows))]
#[test]
fn package_versions_share_the_manifest_byte_budget() {
    let temp = crate::test_support::TempDir::new("cli_manifest_budget");
    let manifest = r#"{"version":"1.0.0"}"#;
    std::fs::write(temp.join("package.json"), manifest).unwrap();
    let mut budget = PackageScanBudget {
        manifest_bytes: manifest.len(),
        ..Default::default()
    };
    assert_eq!(
        package_version(temp.path(), &mut budget).as_deref(),
        Some("1.0.0")
    );
    assert_eq!(package_version(temp.path(), &mut budget), None);
    assert!(budget.manifests_capped);
}

fn push_pkg(
    out: &mut Vec<CliGlobalItem>,
    omitted: &mut u32,
    budget: &mut PackageScanBudget,
    manager: &str,
    name: String,
    dir: &Path,
) -> Result<(), String> {
    if out.len() >= ITEM_CAP {
        *omitted += 1;
        return Ok(());
    }
    let pins =
        crate::fsutil::pin_local_scan_path(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    #[cfg(windows)]
    let object_id = pins.last().and_then(|pin| pin.object_id().ok());
    #[cfg(not(windows))]
    let object_id = {
        let _ = pins;
        None
    };
    out.push(CliGlobalItem {
        manager: manager.into(),
        name,
        version: package_version(dir, budget),
        path: dir.to_string_lossy().into_owned(),
        size_kb: 0,
        size_capped: true,
        yarn_direct: false,
        object_id,
    });
    Ok(())
}

/// Enumerate one npm/yarn-style global `node_modules` tree. `Ok(found)` keeps
/// "readable but empty" distinct from a read failure.
fn scan_node_modules_tree(
    root: &Path,
    manager: &str,
    out: &mut Vec<CliGlobalItem>,
    omitted: &mut u32,
    budget: &mut PackageScanBudget,
) -> Result<bool, ()> {
    let node_modules = root.join("node_modules");
    // Root is held by scan_manager. A missing child is empty, not a failed
    // manager; a reparse/unreadable child is explicitly incomplete.
    match crate::fsutil::local_scan_exists(&node_modules) {
        Ok(false) => return Ok(false),
        Err(_) => return Err(()),
        Ok(true) => {}
    }
    let _pins = crate::fsutil::pin_local_scan_path(&node_modules).map_err(|_| ())?;
    let (read, mut incomplete) =
        crate::fsutil::read_local_scan_dir_capped(&node_modules, ROOT_ENTRY_LIMIT)
            .map_err(|_| ())?;
    let mut found = false;
    let mut scope_entries = ROOT_ENTRY_LIMIT;
    for entry in read {
        if crate::scan_task::cancelled() {
            return Err(());
        }
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => {
                incomplete = true;
                continue;
            }
        };
        let path = entry.path();
        let Ok(_entry_pins) = crate::fsutil::pin_local_scan_path(&path) else {
            incomplete = true;
            continue;
        };
        if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            // .bin and dotfiles are tooling internals, not packages.
            continue;
        }
        found = true;
        if name.starts_with('@') {
            let Ok((scope_read, scope_capped)) = crate::fsutil::read_local_scan_dir_capped(
                &path,
                scope_entries.min(SCOPE_ENTRY_LIMIT),
            ) else {
                incomplete = true;
                continue;
            };
            incomplete |= scope_capped;
            scope_entries -= scope_read.size_hint().0;
            for scoped in scope_read {
                if crate::scan_task::cancelled() {
                    return Err(());
                }
                let scoped = match scoped {
                    Ok(scoped) => scoped,
                    Err(_) => {
                        incomplete = true;
                        continue;
                    }
                };
                let sp = scoped.path();
                let Ok(_scoped_pins) = crate::fsutil::pin_local_scan_path(&sp) else {
                    incomplete = true;
                    continue;
                };
                if !scoped.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    continue;
                }
                let scoped_name = scoped.file_name().to_string_lossy().into_owned();
                if scoped_name.starts_with('.') {
                    continue;
                }
                if push_pkg(
                    out,
                    omitted,
                    budget,
                    manager,
                    format!("{name}/{scoped_name}"),
                    &sp,
                )
                .is_err()
                {
                    incomplete = true;
                }
            }
        } else if push_pkg(out, omitted, budget, manager, name, &path).is_err() {
            incomplete = true;
        }
    }
    if incomplete {
        Err(())
    } else {
        Ok(found)
    }
}

/// pnpm's global store is link-based; the shims in PNPM_HOME are the provable
/// inventory. Sizes/versions stay unknown rather than guessed.
fn scan_pnpm_shims(
    home: &Path,
    out: &mut Vec<CliGlobalItem>,
    omitted: &mut u32,
) -> Result<bool, ()> {
    let _pins = crate::fsutil::pin_local_scan_path(home).map_err(|_| ())?;
    let (read, mut incomplete) =
        crate::fsutil::read_local_scan_dir_capped(home, ROOT_ENTRY_LIMIT).map_err(|_| ())?;
    let mut shims = std::collections::BTreeMap::new();
    for entry in read {
        if crate::scan_task::cancelled() {
            return Err(());
        }
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => {
                incomplete = true;
                continue;
            }
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        let lower = name.to_ascii_lowercase();
        let Some(stem) = lower
            .strip_suffix(".cmd")
            .or_else(|| lower.strip_suffix(".ps1"))
        else {
            continue;
        };
        match entry.file_type() {
            Ok(kind) if kind.is_file() => {}
            Ok(_) => continue,
            Err(_) => {
                incomplete = true;
                continue;
            }
        }
        let shim = (name[..name.len() - 4].to_string(), entry.path());
        if lower.ends_with(".cmd") {
            shims.insert(stem.to_owned(), shim);
        } else {
            shims.entry(stem.to_owned()).or_insert(shim);
        }
    }
    let found = !shims.is_empty();
    for (name, path) in shims.into_values() {
        if out.len() >= ITEM_CAP {
            *omitted += 1;
        } else {
            out.push(CliGlobalItem {
                manager: "pnpm".into(),
                name,
                path: path.to_string_lossy().into_owned(),
                version: None,
                size_kb: 0,
                size_capped: false,
                yarn_direct: false,
                object_id: None,
            });
        }
    }
    if incomplete {
        Err(())
    } else {
        Ok(found)
    }
}

/// One manager's scanner: walks its root, appending items (and omitted rows)
/// to the shared accumulators. `Ok(found)` keeps "readable but empty" distinct
/// from a read failure.
type ManagerScan<'a> =
    &'a mut dyn FnMut(&Path, &mut Vec<CliGlobalItem>, &mut u32) -> Result<bool, ()>;

/// Core scan over injected roots.
pub fn scan_with(roots: &CliRoots) -> CliGlobalScanResult {
    scan_and_measure(roots, |_| {})
}

fn read_inventory(roots: &CliRoots) -> CliGlobalScanResult {
    let mut items = Vec::new();
    let mut omitted = 0u32;
    let mut notes = Vec::new();
    let mut roots_scanned = 0u32;
    let mut failed_roots = Vec::new();
    let mut cancelled = false;
    let mut budget = PackageScanBudget::default();
    // A manager is reported once when its root is missing, unreadable, or the
    // scan fails — all three are "not scanned" with the same user-facing note.
    let mut scan_manager = |name: &str, root: Option<&Path>, scan: ManagerScan| {
        let Some(root) = root else {
            notes.push(name.into());
            failed_roots.push(name.into());
            return;
        };
        if crate::scan_task::cancelled() {
            cancelled = true;
            return;
        }
        let Ok(_pins) = crate::fsutil::pin_local_scan_path(root) else {
            notes.push(name.into());
            failed_roots.push(name.into());
            return;
        };
        if !crate::fsutil::local_scan_is_dir(root) {
            notes.push(name.into());
            failed_roots.push(name.into());
            return;
        }
        match scan(root, &mut items, &mut omitted) {
            Ok(_) => roots_scanned += 1,
            Err(_) => {
                notes.push(name.into());
                failed_roots.push(name.into());
            }
        }
    };
    scan_manager(
        "npm",
        roots.npm_prefix.as_deref(),
        &mut |root, items, omitted| {
            scan_node_modules_tree(root, "npm", items, omitted, &mut budget)
        },
    );
    scan_manager(
        "pnpm",
        roots.pnpm_home.as_deref(),
        &mut |root, items, omitted| scan_pnpm_shims(root, items, omitted),
    );
    scan_manager(
        "yarn",
        roots.yarn_global.as_deref(),
        &mut |root, items, omitted| {
            let start = items.len();
            let result = scan_node_modules_tree(root, "yarn", items, omitted, &mut budget);
            let direct = yarn_classic_dependencies(root);
            for item in &mut items[start..] {
                item.yarn_direct = direct.contains(&item.name);
            }
            result
        },
    );
    if crate::scan_task::cancelled() {
        cancelled = true;
    }
    items.sort_by_key(|i| (i.manager.clone(), i.name.to_lowercase()));
    if budget.manifests_capped {
        failed_roots.push("CLI globals: package metadata scan incomplete".into());
    }
    let completeness = if cancelled {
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
    CliGlobalScanResult {
        items,
        omitted,
        notes,
        completeness,
    }
}

fn yarn_classic_dependencies(root: &Path) -> std::collections::HashSet<String> {
    let Ok(lock) = crate::fsutil::read_local_scan_text(&root.join("yarn.lock")) else {
        return Default::default();
    };
    if !lock
        .lines()
        .take(5)
        .any(|line| line == "# yarn lockfile v1")
    {
        return Default::default();
    }
    let Ok(raw) = crate::fsutil::read_local_scan_text(&root.join("package.json")) else {
        return Default::default();
    };
    let Ok(manifest) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return Default::default();
    };
    manifest
        .get("dependencies")
        .and_then(serde_json::Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(_, version)| version.as_str().is_some_and(|spec| !spec.is_empty()))
        .map(|(name, _)| name.clone())
        .collect()
}

#[cfg(all(test, windows))]
#[test]
fn yarn_classic_removal_guidance_requires_a_direct_dependency() {
    let fixture = crate::test_support::TempDir::new("yarn-classic-guidance");
    let root = fixture.path();
    std::fs::write(
        root.join("package.json"),
        r#"{"dependencies":{"@team/app":"^1.2.3"},"devDependencies":{"library":"1.0.0"}}"#,
    )
    .unwrap();
    let lock = root.join("yarn.lock");
    assert!(yarn_classic_dependencies(root).is_empty());
    std::fs::write(&lock, "# This file is generated\n__metadata:\n  version: 8").unwrap();
    assert!(yarn_classic_dependencies(root).is_empty());
    std::fs::write(&lock, "# THIS IS AN AUTOGENERATED FILE\n# yarn lockfile v1").unwrap();
    assert_eq!(
        yarn_classic_dependencies(root),
        std::collections::HashSet::from(["@team/app".to_string()])
    );
}

// No directory handle from enumeration survives the preview. Reopen each
// component and compare the observed object before walking that same handle.
fn measure_packages(items: &mut [CliGlobalItem], remaining: &mut usize) {
    for item in items {
        if *remaining == 0 || crate::scan_task::cancelled() {
            break;
        }
        if item.manager == "pnpm" {
            continue;
        }
        let Ok(pins) = crate::fsutil::pin_local_scan_path(Path::new(&item.path)) else {
            continue;
        };
        let Some(root) = pins.last() else {
            continue;
        };
        #[cfg(windows)]
        if item.object_id.is_none() || root.object_id().ok() != item.object_id {
            continue;
        }
        (item.size_kb, item.size_capped) = crate::fsutil::pinned_package_size(root, remaining);
    }
}

pub(crate) fn scan_and_measure(
    roots: &CliRoots,
    publish: impl FnOnce(&CliGlobalScanResult),
) -> CliGlobalScanResult {
    let mut result = read_inventory(roots);
    if !crate::scan_task::cancelled() && result.items.iter().any(|item| item.manager != "pnpm") {
        publish(&result);
        let mut remaining = SIZE_ENTRY_BUDGET;
        measure_packages(&mut result.items, &mut remaining);
    }
    result
}

pub fn scan_cli_globals() -> CliGlobalScanResult {
    scan_with(&roots_from_env())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkg(root: &Path, name: &str, version: &str) {
        let dir = root.join("node_modules").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("package.json"),
            format!(r#"{{"name":"{name}","version":"{version}"}}"#),
        )
        .unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn explicit_user_config_selects_the_active_global_prefix() {
        use crate::test_support::{EnvLock, EnvVar, TempDir};
        let _guard = EnvLock::new();
        let tmp = TempDir::new("npm-user-config");
        let _home = EnvVar::set("USERPROFILE", tmp.path());
        let old = tmp.subdir("old");
        let new = tmp.subdir("active");
        for (prefix, version) in [(&old, "1"), (&new, "2")] {
            let dir = prefix.join("node_modules/shared");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join("package.json"),
                format!(r#"{{"version":"{version}"}}"#),
            )
            .unwrap();
        }
        std::fs::write(tmp.join(".npmrc"), format!("prefix={}", old.display())).unwrap();
        let config = tmp.join("alternate.ini");
        std::fs::write(&config, format!("prefix={}", new.display())).unwrap();
        let _config = EnvVar::set("NPM_CONFIG_USERCONFIG", &config);
        let _no_override = EnvVar::set("npm_config_prefix", "");
        let rows = scan_with(&roots_from_env()).items;
        assert!(rows.iter().any(|i| i.manager == "npm"
            && i.name == "shared"
            && i.version.as_deref() == Some("2")));
        // The same package sits under both prefixes. For every way an npmrc can
        // spell the choice, the list and the diagnostics follow the root npm
        // takes, which is not always the last line that looks like one.
        let version = |prefix: &Path| if prefix == new { "2" } else { "1" };
        for (text, expected) in [
            (
                format!("prefix={}\n\"prefix\"={}\n", old.display(), new.display()),
                &new,
            ),
            (
                format!("prefix={}\n'prefix'={}\n", old.display(), new.display()),
                &new,
            ),
            (
                format!(
                    "prefix={}\n  [vendor]\nprefix={}\n",
                    old.display(),
                    new.display()
                ),
                &new,
            ),
            (
                format!(
                    "prefix={}\n[vendor]\n[abc\nprefix={}\n",
                    new.display(),
                    old.display()
                ),
                // The open section keeps the later line, so the first one stands.
                &new,
            ),
            (
                format!("prefix={}\r\nprefix={}\r", old.display(), new.display()),
                &new,
            ),
        ] {
            std::fs::write(&config, &text).unwrap();
            let scan = scan_cli_globals();
            let listed: Vec<_> = scan.items.iter().filter(|i| i.manager == "npm").collect();
            assert_eq!(listed.len(), 1, "{text:?}");
            assert_eq!(
                listed[0].version.as_deref(),
                Some(version(expected)),
                "{text:?}"
            );
            assert!(!scan.notes.iter().any(|n| n == "npm"), "{text:?}");
            let residue = crate::cliresidue::scan_cli_residue();
            let root = residue
                .entries
                .iter()
                .find(|e| e.manager == "npm" && e.kind == "prefix_root")
                .expect("the npm root the diagnostics examined");
            assert_eq!(Path::new(&root.detail), expected, "{text:?}");
        }
        std::fs::remove_file(&config).unwrap();
        let roots = roots_from_env();
        assert!(roots.npm_prefix.is_none());
        assert!(scan_with(&roots).notes.iter().any(|n| n == "npm"));
        let _override = EnvVar::set("npm_config_prefix", &old);
        assert_eq!(roots_from_env().npm_prefix.as_ref(), Some(&old));
    }

    #[cfg(windows)]
    #[test]
    fn pnpm_prefers_cmd_and_includes_standalone_powershell_files() {
        let tmp = crate::test_support::TempDir::new("pnpm-kinds");
        tmp.subdir("folder.cmd");
        for file in ["only.ps1", "Tool.CMD", "tool.ps1"] {
            std::fs::write(tmp.join(file), []).unwrap();
        }
        let mut items = Vec::new();
        scan_pnpm_shims(tmp.path(), &mut items, &mut 0).unwrap();
        assert_eq!(items.len(), 2);
        assert!(items.iter().any(|i| i.name == "only"));
        assert!(items.iter().any(|i| i.path.ends_with("Tool.CMD")));
    }

    #[cfg(windows)]
    #[test]
    fn unreadable_children_keep_readable_packages_and_report_partial() {
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = crate::test_support::TempDir::new("cli-unreadable-child");
        let npm = tmp.subdir("npm");
        let pnpm = tmp.subdir("pnpm");
        let yarn = tmp.subdir("yarn");
        for root in [&npm, &yarn] {
            pkg(root, "good", "1.0");
            pkg(root, "blocked", "1.0");
            pkg(root, "@scope/good", "1.0");
            pkg(root, "@scope/blocked", "1.0");
        }
        std::fs::write(pnpm.join("good.cmd"), b"fixture").unwrap();
        std::fs::write(pnpm.join("blocked.cmd"), b"fixture").unwrap();
        let mut locks = vec![];
        for path in [
            npm.join("node_modules/blocked"),
            npm.join("node_modules/@scope/blocked"),
            yarn.join("node_modules/blocked"),
            yarn.join("node_modules/@scope/blocked"),
            pnpm.join("blocked.cmd"),
        ] {
            locks.push(
                std::fs::OpenOptions::new()
                    .access_mode(2)
                    .share_mode(7)
                    .custom_flags(0x0220_0000)
                    .open(path)
                    .unwrap(),
            );
        }
        let roots = CliRoots {
            npm_prefix: Some(npm),
            npm_unresolved: None,
            pnpm_home: Some(pnpm),
            yarn_global: Some(yarn),
        };
        let report = scan_with(&roots);
        for manager in ["npm", "pnpm", "yarn"] {
            assert!(report
                .items
                .iter()
                .any(|i| i.manager == manager && i.name == "good"));
            assert!(!report
                .items
                .iter()
                .any(|i| i.manager == manager && i.name.contains("blocked")));
            assert!(report.notes.iter().any(|n| n == manager));
            assert!(report
                .completeness
                .failed_roots
                .iter()
                .any(|n| n == manager));
        }
        for manager in ["npm", "yarn"] {
            assert!(report
                .items
                .iter()
                .any(|i| i.manager == manager && i.name == "@scope/good"));
        }
        assert_ne!(
            report.completeness.status,
            crate::scan_contract::ScanStatus::Complete
        );
        drop(locks);
        let complete = scan_with(&roots);
        assert_eq!(
            complete.completeness.status,
            crate::scan_contract::ScanStatus::Complete
        );
        assert!(complete
            .items
            .iter()
            .any(|i| i.manager == "npm" && i.name == "blocked"));
    }

    #[cfg(windows)]
    #[test]
    fn inventory_precedes_sizing_and_cannot_measure_replacements() {
        let temp = crate::test_support::TempDir::new("cli-inventory");
        pkg(temp.path(), "retained", "1");
        pkg(temp.path(), "changed", "2");
        let dir = temp.join("node_modules/changed");
        let roots = CliRoots {
            npm_prefix: Some(temp.to_path_buf()),
            ..Default::default()
        };
        let mut sent = false;
        let result = scan_and_measure(&roots, |metadata| {
            assert_eq!(metadata.items.len(), 2);
            assert!(metadata
                .items
                .iter()
                .all(|item| item.size_capped && item.size_kb == 0));
            assert!(metadata.items.iter().all(|item| item.object_id.is_some()));
            assert_eq!(metadata.items[0].version.as_deref(), Some("2"));
            sent = true;
            std::fs::rename(&dir, temp.join("original")).unwrap();
            pkg(temp.path(), "changed", "2");
            std::fs::write(dir.join("marker"), vec![7; 4096]).unwrap();
        });
        assert!(sent);
        assert!(result.items[0].size_capped);
        assert_eq!(result.items[0].size_kb, 0);
        assert!(result.items[1].size_kb > 0 && !result.items[1].size_capped);
        assert_eq!(std::fs::read(dir.join("marker")).unwrap(), vec![7; 4096]);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "read-only measurement of local package metadata and directory sizes"]
    fn time_cli_inventory_stages() {
        let roots = roots_from_env();
        for (manager, root) in [
            ("npm", roots.npm_prefix.as_deref()),
            ("yarn", roots.yarn_global.as_deref()),
        ] {
            let Some(root) = root else { continue };
            let Ok(_pins) = crate::fsutil::pin_local_scan_path(root) else {
                println!("{manager} root unavailable");
                continue;
            };
            for size_entries in [0, SIZE_ENTRY_BUDGET, 0] {
                let mut items = Vec::new();
                let mut omitted = 0;
                let mut budget = PackageScanBudget::default();
                let mut remaining = size_entries;
                let start = std::time::Instant::now();
                let read =
                    scan_node_modules_tree(root, manager, &mut items, &mut omitted, &mut budget);
                let metadata = start.elapsed();
                measure_packages(&mut items, &mut remaining);
                println!(
                    "{manager} size_budget={size_entries} visited={} rows={} omitted={omitted} readable={} metadata={metadata:?} elapsed={:?}",
                    size_entries - remaining, items.len(), read.is_ok(), start.elapsed()
                );
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn exhausted_size_budget_keeps_the_remaining_packages_in_the_inventory() {
        let tmp = crate::test_support::TempDir::new("cli_size_budget");
        pkg(tmp.path(), "first", "1.0");
        pkg(tmp.path(), "second", "2.0");
        let mut budget = PackageScanBudget::default();
        let mut remaining = 1;
        let mut items = Vec::new();
        let mut omitted = 0;
        assert!(
            scan_node_modules_tree(tmp.path(), "npm", &mut items, &mut omitted, &mut budget)
                .unwrap()
        );
        assert_eq!(items.len(), 2);
        assert_eq!(omitted, 0);
        measure_packages(&mut items, &mut remaining);
        assert_eq!(remaining, 0);
        assert_eq!(
            items
                .iter()
                .filter(|item| item.size_capped && item.size_kb == 0)
                .count(),
            1
        );
        assert!(items.iter().all(|item| item.version.is_some()));
    }

    #[cfg(windows)]
    #[test]
    fn local_scan_refuses_linked_descendants_and_user_config() {
        let _env = crate::test_support::EnvLock::new();
        let tmp = crate::test_support::TempDir::new("cli-local-only");
        let other = tmp.subdir("other");
        pkg(&other, "foreign", "1.0");
        std::fs::write(other.join(".npmrc"), "prefix=D:\\must-not-read\n").unwrap();
        std::fs::write(other.join(".yarnrc"), "global-folder D:\\must-not-read\n").unwrap();
        let junction = |link: &Path, target: &Path| {
            assert!(
                std::process::Command::new(crate::regops::sys_tool("cmd.exe"))
                    .args(["/c", "mklink", "/J"])
                    .arg(PathBuf::from(link.to_string_lossy().replace('/', "\\")))
                    .arg(PathBuf::from(target.to_string_lossy().replace('/', "\\")))
                    .status()
                    .unwrap()
                    .success()
            );
        };
        let home = tmp.path().join("home-link");
        junction(&home, &other);
        let _home = crate::test_support::EnvVar::set("USERPROFILE", &home);
        assert_eq!(npmrc_value_at(&home.join(".npmrc"), "prefix"), None);
        assert_eq!(yarnrc_global_folder(), None);
        let root = tmp.subdir("npm");
        junction(&root.join("node_modules"), &other.join("node_modules"));
        let out = scan_with(&CliRoots {
            npm_prefix: Some(root.clone()),
            ..Default::default()
        });
        assert!(out.items.is_empty());
        assert!(out.notes.iter().any(|n| n == "npm"));
        std::fs::remove_dir(root.join("node_modules")).unwrap();
        std::fs::create_dir(root.join("node_modules")).unwrap();
        junction(
            &root.join("node_modules/@scope"),
            &other.join("node_modules"),
        );
        let out = scan_with(&CliRoots {
            npm_prefix: Some(root.clone()),
            ..Default::default()
        });
        assert!(out.items.is_empty());
        assert!(out.notes.iter().any(|n| n == "npm"));
        // A linked manifest is unknown; size traversal also refuses descendants.
        std::fs::remove_dir(root.join("node_modules/@scope")).unwrap();
        pkg(&root, "good", "1.0");
        let manifest = root.join("node_modules/good/package.json");
        std::fs::remove_file(&manifest).unwrap();
        junction(&manifest, &other);
        assert_eq!(
            package_version(
                &root.join("node_modules/good"),
                &mut PackageScanBudget::default()
            ),
            None
        );
        let (_, capped) = crate::fsutil::local_scan_size(&root.join("node_modules/good"));
        assert!(capped);
    }

    #[test]
    fn npm_tree_lists_packages_scopes_and_skips_dotdirs() {
        let tmp = crate::test_support::TempDir::new("cli-npm");
        let root = tmp.path().join("npm-prefix");
        pkg(&root, "typescript", "5.6.0");
        pkg(&root, "@scope/tool", "1.2.3");
        std::fs::create_dir_all(root.join(r"node_modules\.bin")).unwrap();
        std::fs::write(root.join(r"node_modules\.package-lock.json"), b"{}").unwrap();

        let out = scan_with(&CliRoots {
            npm_prefix: Some(root),
            npm_unresolved: None,
            pnpm_home: None,
            yarn_global: None,
        });
        let names: Vec<&str> = out.items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["@scope/tool", "typescript"]);
        assert_eq!(out.items[0].version.as_deref(), Some("1.2.3"));
        assert!(out.items.iter().all(|i| i.manager == "npm"));
        assert!(out.items.iter().all(|i| i.size_kb >= 0));
        // pnpm/yarn roots were absent → both noted.
        assert_eq!(out.notes, ["pnpm", "yarn"]);
    }

    #[test]
    fn pnpm_lists_cmd_shims_without_guessing_versions() {
        let tmp = crate::test_support::TempDir::new("cli-pnpm");
        let home = tmp.path().join("pnpm");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("rimraf.cmd"), b"@echo off").unwrap();
        std::fs::write(home.join("rimraf.ps1"), b"exit 0").unwrap();
        // Windows shims are often upper-case; they must be listed, with the
        // extension removed on the same case-insensitive basis.
        std::fs::write(home.join("TSC.CMD"), b"@echo off").unwrap();
        std::fs::write(home.join("readme.txt"), b"x").unwrap();

        let out = scan_with(&CliRoots {
            npm_prefix: None,
            npm_unresolved: None,
            pnpm_home: Some(home),
            yarn_global: None,
        });
        assert_eq!(out.items.len(), 2, "one row per command, not per shim file");
        assert_eq!(out.items[0].name, "rimraf");
        assert_eq!(out.items[1].name, "TSC", "upper-case shim keeps its stem");
        assert_eq!(out.items[0].version, None);
        assert_eq!(out.notes, ["npm", "yarn"]);
    }

    #[test]
    fn unreadable_roots_report_the_manager_not_silence() {
        let out = scan_with(&CliRoots::default());
        assert!(out.items.is_empty());
        assert_eq!(out.notes, ["npm", "pnpm", "yarn"]);
    }

    #[test]
    fn readable_roots_without_packages_are_not_reported_as_missing() {
        let tmp = crate::test_support::TempDir::new("cli-empty");
        let npm = tmp.path().join("npm-prefix");
        let pnpm = tmp.path().join("pnpm");
        let yarn = tmp.path().join("yarn-global");
        for root in [&npm, &pnpm, &yarn] {
            std::fs::create_dir_all(root).unwrap();
        }
        let out = scan_with(&CliRoots {
            npm_prefix: Some(npm),
            npm_unresolved: None,
            pnpm_home: Some(pnpm),
            yarn_global: Some(yarn),
        });
        assert!(out.items.is_empty());
        assert!(
            out.notes.is_empty(),
            "empty but readable roots are not errors: {:?}",
            out.notes
        );
    }

    #[test]
    fn npmrc_prefix_reads_a_custom_global_root() {
        let tmp = crate::test_support::TempDir::new("cli-npmrc");
        let npmrc = tmp.path().join(".npmrc");
        std::fs::write(
            &npmrc,
            "cache=D:\\npm-cache\nprefix = \"D:\\nodejs-global\"\n",
        )
        .unwrap();
        assert_eq!(
            npmrc_value_at(&npmrc, "prefix"),
            Some(PathBuf::from(r"D:\nodejs-global"))
        );
    }

    #[test]
    fn npmrc_prefix_supports_the_common_comment_shapes() {
        let tmp = crate::test_support::TempDir::new("cli-npmrc-comments");
        let npmrc = tmp.path().join(".npmrc");
        std::fs::write(&npmrc, "# comment\n; another\nprefix='D:\\nodejs-global'\n").unwrap();
        assert_eq!(
            npmrc_value_at(&npmrc, "prefix"),
            Some(PathBuf::from(r"D:\nodejs-global"))
        );
    }

    /// npm applies ini last-wins semantics: `npm config get prefix` on a file
    /// with repeated keys answers the last value, so the resolver must too.
    #[test]
    fn npmrc_repeated_keys_resolve_to_the_last_value() {
        let tmp = crate::test_support::TempDir::new("cli-npmrc-dup");
        let npmrc = tmp.path().join(".npmrc");
        std::fs::write(
            &npmrc,
            "prefix=D:\\first\\one\nprefix=\nprefix=D:\\second\\two\n",
        )
        .unwrap();
        assert_eq!(
            npmrc_value_at(&npmrc, "prefix"),
            Some(PathBuf::from(r"D:\second\two"))
        );
    }

    #[test]
    fn npmrc_paths_follow_home_and_ini_comment_rules() {
        let _env = crate::backup::lock_backup_env();
        let tmp = crate::test_support::TempDir::new("npmrc-home-and-comments");
        let _home = crate::test_support::EnvVar::set("HOME", tmp.path());
        let path = NpmrcValue::Path;
        for value in ["~/tools", r"~\tools ; note", "~/tools # note"] {
            assert_eq!(
                npmrc_value(&format!("prefix={value}"), "prefix"),
                Ok(path(tmp.join("tools")))
            );
        }
        for (value, expected) in [
            (r#""D:\foo#bar""#, r"D:\foo#bar"),
            (r"D:\foo\#bar;note", r"D:\foo#bar"),
            (r"D:\foo\;bar # note", r"D:\foo;bar"),
        ] {
            assert_eq!(
                npmrc_value(&format!("prefix={value}"), "prefix"),
                Ok(path(expected.into()))
            );
        }
    }

    /// The last assignment decides, even when it is empty: npm resolves an
    /// empty prefix to its working directory, which no scan can name.
    #[test]
    fn npmrc_empty_last_value_is_not_a_path() {
        for raw in ["prefix=\n", "prefix=\"\"\n", "prefix=D:\\one\nprefix=\n"] {
            assert_eq!(npmrc_prefix(raw), Ok(NpmrcValue::NotAPath), "{raw:?}");
        }
    }

    #[test]
    fn npmrc_valueless_lines_are_skipped_not_terminal() {
        let tmp = crate::test_support::TempDir::new("cli-npmrc-empty");
        let npmrc = tmp.path().join(".npmrc");
        std::fs::write(&npmrc, "prefix=\nother=x\nprefix=\"D:\\real\"\n").unwrap();
        assert_eq!(
            npmrc_value_at(&npmrc, "prefix"),
            Some(PathBuf::from(r"D:\real"))
        );
        assert_eq!(npmrc_value_at(&npmrc, "missing"), None);
    }

    /// npm scopes a key to the section it sits in and lower-cases names before
    /// matching, so neither a section entry nor an unknown spelling sets the
    /// top-level prefix. Reading them replaced the real global root with a
    /// directory npm never uses, and the list was still reported complete.
    #[test]
    fn npmrc_section_and_unknown_case_keys_do_not_set_the_prefix() {
        let tmp = crate::test_support::TempDir::new("cli-npmrc-scope");
        let npmrc = tmp.path().join(".npmrc");

        std::fs::write(&npmrc, "[vendor]\nprefix=D:\\wrong\n").unwrap();
        assert_eq!(npmrc_value_at(&npmrc, "prefix"), None);

        std::fs::write(&npmrc, "PREFIX=D:\\wrong\n").unwrap();
        assert_eq!(npmrc_value_at(&npmrc, "prefix"), None);

        // Every key after a section header belongs to that section, so a
        // top-level-looking line further down is still scoped to it.
        std::fs::write(&npmrc, "[vendor]\nprefix=D:\\wrong\nprefix=D:\\real\n").unwrap();
        assert_eq!(npmrc_value_at(&npmrc, "prefix"), None);

        // A top-level value before the section still wins over the section one.
        std::fs::write(&npmrc, "prefix=D:\\real\n[vendor]\nprefix=D:\\wrong\n").unwrap();
        assert_eq!(
            npmrc_value_at(&npmrc, "prefix"),
            Some(PathBuf::from(r"D:\real"))
        );

        // An unterminated header is not a section header.
        std::fs::write(&npmrc, "[vendor\nprefix=D:\\real\n").unwrap();
        assert_eq!(
            npmrc_value_at(&npmrc, "prefix"),
            Some(PathBuf::from(r"D:\real"))
        );

        // The exact spelling is still read, with the usual value handling.
        std::fs::write(&npmrc, "  prefix  =  \"D:\\real\"  \n").unwrap();
        assert_eq!(
            npmrc_value_at(&npmrc, "prefix"),
            Some(PathBuf::from(r"D:\real"))
        );
    }

    #[test]
    fn yarnrc_repeated_keys_resolve_to_the_last_value() {
        let tmp = crate::test_support::TempDir::new("cli-yarnrc-dup");
        let rc = tmp.path().join(".yarnrc");
        std::fs::write(
            &rc,
            "global-folder \"D:\\first\"\nglobal-folder \"D:\\second\"\n",
        )
        .unwrap();
        assert_eq!(
            yarnrc_global_folder_at(&rc),
            Some(PathBuf::from(r"D:\second"))
        );
    }

    #[test]
    fn npmrc_global_bin_dir_feeds_the_pnpm_root() {
        let tmp = crate::test_support::TempDir::new("cli-npmrc-pnpm");
        let npmrc = tmp.path().join(".npmrc");
        std::fs::write(&npmrc, "global-bin-dir=D:\\pnpm-bin\n").unwrap();
        assert_eq!(
            npmrc_value_at(&npmrc, "global-bin-dir"),
            Some(PathBuf::from(r"D:\pnpm-bin"))
        );
    }

    #[test]
    fn yarnrc_global_folder_is_honored() {
        let tmp = crate::test_support::TempDir::new("cli-yarnrc");
        let rc = tmp.path().join(".yarnrc");
        std::fs::write(
            &rc,
            "# yarn config\nnetwork-timeout 100000\nglobal-folder \"D:\\yarn-global\"\n",
        )
        .unwrap();
        assert_eq!(
            yarnrc_global_folder_at(&rc),
            Some(PathBuf::from(r"D:\yarn-global"))
        );
    }

    #[test]
    fn npm_prefix_resolves_per_machine_not_from_a_constant() {
        let env = PathBuf::from(r"C:\env-prefix");
        let tmp = crate::test_support::TempDir::new("npm-prefix-order");
        let appdata = tmp.subdir("Roaming");
        let default = appdata.join("npm");
        std::fs::create_dir_all(default.join("etc")).unwrap();
        let explicit_path = tmp.join("other-global.ini");
        let global = tmp.subdir("global");
        let alternate = tmp.subdir("alternate");
        let user = tmp.subdir("user");
        std::fs::write(
            default.join("etc/npmrc"),
            format!("prefix={}", global.display()),
        )
        .unwrap();
        std::fs::write(&explicit_path, format!("prefix={}", alternate.display())).unwrap();
        let user_prefix = format!("prefix={}", user.display());
        let user_global = format!("globalconfig={}", explicit_path.display());
        let ok = |path: PathBuf| Ok(Some(path));
        // The environment wins whatever became of the user configuration.
        assert_eq!(
            resolve_npm_prefix(
                Some(env.clone()),
                Err(NpmRootFailure::Unreadable("user config")),
                Some(explicit_path.clone()),
                Some(appdata.clone()),
            ),
            ok(env)
        );
        assert_eq!(
            resolve_npm_prefix(
                None,
                Ok(Some(&user_prefix)),
                Some(explicit_path.clone()),
                Some(appdata.clone())
            ),
            ok(user)
        );
        assert_eq!(
            resolve_npm_prefix(
                None,
                Ok(None),
                Some(explicit_path.clone()),
                Some(appdata.clone())
            ),
            ok(alternate.clone())
        );
        assert_eq!(
            resolve_npm_prefix(None, Ok(Some(&user_global)), None, Some(appdata.clone())),
            ok(alternate)
        );
        assert_eq!(
            resolve_npm_prefix(Some(PathBuf::new()), Ok(None), None, Some(appdata.clone())),
            ok(global)
        );
        std::fs::remove_file(default.join("etc/npmrc")).unwrap();
        // The platform default is not a named file: missing is simply unset.
        assert_eq!(
            resolve_npm_prefix(None, Ok(None), None, Some(appdata.clone())),
            ok(default)
        );
        assert_eq!(
            resolve_npm_prefix(
                None,
                Ok(None),
                Some(tmp.join("missing")),
                Some(appdata.clone())
            ),
            Err(NpmRootFailure::Unreadable("global config"))
        );
        assert_eq!(resolve_npm_prefix(None, Ok(None), None, None), Ok(None));
    }

    /// A configuration this machine names must be readable before any root is
    /// taken from it. Whatever went wrong, no directory is guessed in its place.
    #[test]
    fn an_unreadable_named_configuration_leaves_no_root_to_guess() {
        let tmp = crate::test_support::TempDir::new("npm-prefix-unreadable");
        let appdata = tmp.subdir("Roaming");
        let global = tmp.subdir("global");
        let configured = tmp.join("global.ini");
        let resolve = |user: &str| {
            resolve_npm_prefix(
                None,
                Ok(Some(user)),
                Some(configured.clone()),
                Some(appdata.clone()),
            )
        };
        // Missing file.
        assert_eq!(
            resolve(""),
            Err(NpmRootFailure::Unreadable("global config"))
        );
        // A directory where the file should be.
        std::fs::create_dir(&configured).unwrap();
        assert_eq!(
            resolve(""),
            Err(NpmRootFailure::Unreadable("global config"))
        );
        // A file over the scan limit.
        std::fs::remove_dir(&configured).unwrap();
        std::fs::write(&configured, vec![b'#'; 1_048_577]).unwrap();
        assert_eq!(
            resolve(""),
            Err(NpmRootFailure::Unreadable("global config"))
        );
        assert_eq!(
            resolve_npm_prefix(
                None,
                Err(NpmRootFailure::Unreadable("user config")),
                Some(configured.clone()),
                Some(appdata.clone()),
            ),
            Err(NpmRootFailure::Unreadable("user config"))
        );
        // Readable again: the root it names is the root that is used.
        std::fs::write(&configured, format!("prefix={}", global.display())).unwrap();
        assert_eq!(resolve(""), Ok(Some(global)));
    }

    /// npm cannot determine a prefix from a key that holds no path, so neither
    /// can the inventory: the root stays unresolved instead of falling through
    /// to the platform default or to an earlier value.
    #[test]
    fn a_prefix_npm_cannot_read_leaves_the_root_unresolved() {
        let tmp = crate::test_support::TempDir::new("npm-prefix-unresolvable");
        let appdata = tmp.subdir("Roaming");
        let named = tmp.subdir("named");
        let user_prefix = format!("prefix={}", named.display());
        for user in [
            "prefix\n".to_string(),
            "prefix[]=C:\\one\n".to_string(),
            "prefix=true\n".to_string(),
            "[prefix]\nx=1\n".to_string(),
            "[prefix.tools]\nx=1\n".to_string(),
            format!("{user_prefix}\nprefix=\n"),
            format!("{user_prefix}\nprefix\n"),
            format!("{user_prefix}\n[prefix.tools]\nx=1\n"),
        ] {
            let roots = resolve_npm_prefix(None, Ok(Some(&user)), None, Some(appdata.clone()));
            assert_eq!(roots, Err(NpmRootFailure::Unresolved), "{user:?}");
        }
        // A section of the same name borrows a value that is already there.
        assert_eq!(
            resolve_npm_prefix(
                None,
                Ok(Some(&format!("{user_prefix}\n[prefix]\nx=1\n"))),
                None,
                Some(appdata.clone())
            ),
            Ok(Some(named.clone()))
        );
        // `globalconfig` only names the next file: an empty or unusable value
        // means no global configuration, so the platform default stands.
        for user in [
            "globalconfig=\n".to_string(),
            "globalconfig\n".to_string(),
            "[globalconfig.tools]\nx=1\n".to_string(),
        ] {
            assert_eq!(
                resolve_npm_prefix(None, Ok(Some(&user)), None, Some(appdata.clone())),
                Ok(Some(appdata.join("npm"))),
                "{user:?}"
            );
        }
    }

    fn npmrc_prefix(raw: &str) -> Result<NpmrcValue, ()> {
        npmrc_value(raw, "prefix")
    }

    /// npm decodes a key the way it decodes a value, so `"prefix"` and
    /// `'prefix'` are the `prefix` key and its last assignment wins.
    #[test]
    fn npmrc_keys_are_decoded_like_values() {
        let first = || NpmrcValue::Path(PathBuf::from(r"C:\one"));
        let last = || NpmrcValue::Path(PathBuf::from(r"C:\two"));
        for raw in [
            "prefix=C:\\one\n\"prefix\"=C:\\two\n",
            "prefix=C:\\one\n'prefix'=C:\\two\n",
            "prefix=C:\\one\n\"prefix\" = \"C:\\two\"\n",
            "prefix=C:\\one\n'prefix' = 'C:\\two'\n",
        ] {
            assert_eq!(npmrc_prefix(raw), Ok(last()), "{raw:?}");
        }
        for raw in [
            "prefix=C:\\one\n\"pref\"ix\"=C:\\two\n",
            "prefix=C:\\one\n\"prefix= C:\\two\n",
            "prefix=C:\\one\n[pfx]refix=C:\\two\n",
            "prefix=C:\\one\n=C:\\two\n",
        ] {
            // Keys npm does not read as `prefix` leave the first value in place.
            assert_eq!(npmrc_prefix(raw), Ok(first()), "{raw:?}");
        }
    }

    /// Only `[name]` alone on its line and from the first column opens a
    /// section. An indented or unterminated `[` line is a key of its own, and
    /// an open section stays open for every line that follows it.
    #[test]
    fn npmrc_section_headers_start_in_the_first_column() {
        let first = || NpmrcValue::Path(PathBuf::from(r"C:\one"));
        let last = || NpmrcValue::Path(PathBuf::from(r"C:\two"));
        for raw in [
            "prefix=C:\\one\n  [vendor]\nprefix=C:\\two\n",
            "prefix=C:\\one\n\t[vendor]\nprefix=C:\\two\n",
            "prefix=C:\\one\n[vendor] junk\nprefix=C:\\two\n",
            "prefix=C:\\one\n[vendor]]\nprefix=C:\\two\n",
            "prefix=C:\\one\n[vendor\nprefix=C:\\two\n",
        ] {
            assert_eq!(npmrc_prefix(raw), Ok(last()), "{raw:?}");
        }
        for raw in [
            "prefix=C:\\one\n[vendor]\nprefix=C:\\two\n",
            "prefix=C:\\one\n[vendor]\n[abc\nprefix=C:\\two\n",
            "prefix=C:\\one\n[vendor]\n  [abc]\nprefix=C:\\two\n",
            "prefix=C:\\one\n[vendor]   \nprefix=C:\\two\n",
        ] {
            assert_eq!(npmrc_prefix(raw), Ok(first()), "{raw:?}");
        }
        assert_eq!(
            npmrc_prefix("[vendor]\nprefix=C:\\two\n"),
            Ok(NpmrcValue::Unset)
        );
    }

    /// npm splits an npmrc on any run of CR and LF, so the three line endings
    /// give one answer.
    #[test]
    fn npmrc_lines_split_on_carriage_returns_alone() {
        let last = || NpmrcValue::Path(PathBuf::from(r"C:\two"));
        for raw in [
            "prefix=C:\\one\nprefix=C:\\two\n",
            "prefix=C:\\one\r\nprefix=C:\\two\r\n",
            "prefix=C:\\one\rprefix=C:\\two\r",
            "prefix=C:\\one\r\n\r\nprefix=C:\\two\n\r",
            "prefix=C:\\one\nprefix=\rprefix=C:\\two\r",
        ] {
            assert_eq!(npmrc_prefix(raw), Ok(last()), "{raw:?}");
        }
    }

    /// Opt-in: the npm installed here is the only authority on what an npmrc
    /// means. Every shape the parser tells apart is read by both, and they
    /// must name the same prefix. Run with `--ignored --nocapture`.
    #[cfg(windows)]
    #[test]
    #[ignore = "needs the real npm: run with --ignored --nocapture"]
    fn npmrc_parser_agrees_with_the_installed_npm() {
        use crate::test_support::{EnvLock, EnvVar, TempDir};
        let _guard = EnvLock::new();
        let tmp = TempDir::new("npmrc-versus-npm");
        let _roaming = EnvVar::set("APPDATA", tmp.subdir("roaming"));
        let first = tmp.subdir("first");
        let second = tmp.subdir("second");
        let (a, b) = (first.display().to_string(), second.display().to_string());
        let config = tmp.join("user.ini");
        let _named = EnvVar::set("NPM_CONFIG_USERCONFIG", &config);
        let _no_override = EnvVar::set("npm_config_prefix", "");
        let npm = |text: &str| {
            std::fs::write(&config, text).unwrap();
            let output = std::process::Command::new(crate::regops::sys_tool("cmd.exe"))
                .args(["/d", "/c", "npm prefix --global --offline"])
                .current_dir(tmp.path())
                .output()
                .expect("cmd.exe");
            let answered = String::from_utf8_lossy(&output.stdout).trim().to_string();
            (output.status.success(), answered)
        };
        let (_, baseline) = npm("");
        let path = |text: &String| Ok(NpmrcValue::Path(PathBuf::from(text)));
        let no_path = || Ok(NpmrcValue::NotAPath);
        for (label, text, expected) in [
            ("last value", format!("prefix={a}\nprefix={b}\n"), path(&b)),
            (
                "double-quoted key",
                format!("prefix={a}\n\"prefix\"={b}\n"),
                path(&b),
            ),
            (
                "single-quoted key",
                format!("prefix={a}\n'prefix'={b}\n"),
                path(&b),
            ),
            (
                "indented header",
                format!("prefix={a}\n  [vendor]\nprefix={b}\n"),
                path(&b),
            ),
            (
                "header with trailing text",
                format!("prefix={a}\n[vendor] junk\nprefix={b}\n"),
                path(&b),
            ),
            (
                "unclosed header",
                format!("prefix={a}\n[vendor\nprefix={b}\n"),
                path(&b),
            ),
            (
                "carriage returns",
                format!("prefix={a}\rprefx={a}\r"),
                path(&a),
            ),
            ("CRLF", format!("prefix={a}\r\nprefix={b}\r\n"), path(&b)),
            (
                "carriage returns alone",
                format!("prefix={a}\rprefix={b}\r"),
                path(&b),
            ),
            (
                "section",
                format!("prefix={a}\n[vendor]\nprefix={b}\n"),
                path(&a),
            ),
            (
                "unclosed header in a section",
                format!("prefix={a}\n[vendor]\n[abc\nprefix={b}\n"),
                path(&a),
            ),
            (
                "section of the same name",
                format!("prefix={a}\n[prefix]\nx=1\n"),
                path(&a),
            ),
            ("bare key", format!("prefix={a}\nprefix\n"), no_path()),
            ("list", format!("prefix={a}\nprefix[]={b}\n"), no_path()),
            ("boolean", format!("prefix={a}\nprefix=true\n"), no_path()),
            (
                "empty section of the same name",
                "[prefix]\nx=1\n".into(),
                no_path(),
            ),
            (
                "dotted section",
                format!("prefix={a}\n[prefix.tools]\nx=1\n"),
                no_path(),
            ),
            (
                "empty last value",
                format!("prefix={a}\nprefix=\n"),
                no_path(),
            ),
            ("unset", "other=1\n".into(), Ok(NpmrcValue::Unset)),
        ] {
            assert_eq!(npmrc_value(&text, "prefix"), expected, "{label}");
            let (ok, answered) = npm(&text);
            let said = || format!("{label}: npm answered {answered:?}, success = {ok}");
            match expected {
                Ok(NpmrcValue::Path(ref prefix)) => {
                    assert!(ok && Path::new(&answered) == prefix.as_path(), "{}", said())
                }
                Ok(NpmrcValue::NotAPath) => {
                    assert!(!ok || Path::new(&answered) == tmp.path(), "{}", said())
                }
                _ => assert!(
                    ok && Path::new(&answered) == Path::new(&baseline),
                    "{} (an empty file names {baseline:?})",
                    said()
                ),
            }
        }
    }

    #[test]
    fn npmrc_prefix_keeps_unknown_env_tokens_literal() {
        assert_eq!(
            expand_env_vars(r"%REMOva_TEST_NOT_SET%\npm", 256).as_deref(),
            Some(r"%REMOva_TEST_NOT_SET%\npm")
        );
        assert_eq!(
            expand_env_vars(r"${REMOva_TEST_NOT_SET}/npm", 256).as_deref(),
            Some(r"${REMOva_TEST_NOT_SET}/npm")
        );
    }

    #[cfg(windows)]
    #[test]
    fn expansion_and_package_versions_respect_display_budgets() {
        let key = "%TEMP%";
        let value = expand_env_vars(key, 1024).expect("Windows temporary directory");
        let raw = key.repeat(100);
        assert_eq!(
            expand_env_vars(&raw, value.len() * 100).unwrap().len(),
            value.len() * 100
        );
        assert!(expand_env_vars(&raw, value.len() * 100 - 1).is_none());

        let temp = crate::test_support::TempDir::new("cli_package_version");
        let version = |len| serde_json::json!({ "version": "v".repeat(len) }).to_string();
        std::fs::write(temp.path().join("package.json"), version(256)).unwrap();
        assert_eq!(
            package_version(temp.path(), &mut PackageScanBudget::default())
                .unwrap()
                .len(),
            256
        );
        std::fs::write(temp.path().join("package.json"), version(257)).unwrap();
        assert_eq!(
            package_version(temp.path(), &mut PackageScanBudget::default()),
            None
        );
    }
}
