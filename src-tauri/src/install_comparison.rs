//! Explain registrations without publishing a new list or granting cleanup authority.
use crate::{
    apps::{self, InstalledApp},
    fsutil,
    ignore::{self, IgnoreList},
    inventory,
    protection::same_registration,
    scan_contract::{ScanCompleteness, ScanStatus},
    scan_task,
};
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

const CHANGED: &str = "window:changed";
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Install {
    pub name: String,
    pub version: String,
    pub publisher: String,
    pub source: String,
    pub location: String,
    pub registration: String,
    pub relation: &'static str,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Comparison {
    pub state: &'static str,
    pub app_key: Option<String>,
    pub coverage: ScanCompleteness,
    pub installs: Vec<Install>,
    pub hidden_conflict: bool,
    pub unresolved: bool,
}

pub(crate) fn host_only(path: &str) -> bool {
    let norm = inventory::normalized(path);
    let leaf = norm.rsplit('\\').next().unwrap_or_default();
    matches!(
        leaf,
        "chrome.exe"
            | "chromium.exe"
            | "msedge.exe"
            | "msedgewebview2.exe"
            | "webviewhost.exe"
            | "firefox.exe"
            | "librewolf.exe"
            | "brave.exe"
            | "opera.exe"
            | "vivaldi.exe"
            | "iexplore.exe"
            | "arc.exe"
            | "browser.exe"
            | "waterfox.exe"
            | "360se.exe"
            | "360chrome.exe"
            | "qqbrowser.exe"
            | "sogouexplorer.exe"
            | "applicationframehost.exe"
            | "shellexperiencehost.exe"
            | "shellhost.exe"
            | "explorer.exe"
            | "dllhost.exe"
            | "svchost.exe"
            | "rundll32.exe"
            | "mshta.exe"
            | "wscript.exe"
            | "cscript.exe"
            | "powershell.exe"
            | "pwsh.exe"
            | "cmd.exe"
            | "windowsterminal.exe"
            | "conhost.exe"
            | "java.exe"
            | "javaw.exe"
            | "electron.exe"
            | "node.exe"
            | "ruby.exe"
            | "dotnet.exe"
            | "perl.exe"
            | "wsl.exe"
            | "bash.exe"
            | "msiexec.exe"
    ) || ["python", "autohotkey"].iter().any(|s| leaf.starts_with(s))
        || ["launcher", "webview", "browser"]
            .iter()
            .any(|s| leaf.contains(s))
        || norm.contains("\\windows\\system32\\")
        || norm.contains("\\windows\\syswow64\\")
}

fn safe_root(root: &str) -> bool {
    let norm = inventory::normalized(root);
    let leaf = norm.rsplit('\\').next().unwrap_or_default();
    fsutil::is_local_drive_path(root)
        && crate::association::is_safe_install_root(root)
        && !crate::shared::is_common_files_root(root)
        && !matches!(
            leaf,
            "programs"
                | "local"
                | "roaming"
                | "appdata"
                | "temp"
                | "windowsapps"
                | "applications"
                | "software"
                | "apps"
                | "bin"
                | "tools"
        )
        && !(norm.contains("\\users\\") && norm.split('\\').count() <= 3)
}

type FileId = (u64, [u8; 16]);
fn image_parents(path: &str) -> Result<HashSet<FileId>, String> {
    let pins = fsutil::pin_local_scan_path(Path::new(path)).map_err(|_| CHANGED)?;
    pins.iter()
        .take(pins.len().saturating_sub(1))
        .map(|pin| fsutil::object_identity(pin).map_err(|_| CHANGED.into()))
        .collect()
}
fn root_identity(path: &str) -> Option<FileId> {
    let pins = fsutil::pin_local_scan_path(Path::new(path)).ok()?;
    let last = pins.last()?;
    fsutil::pin_metadata(last)
        .ok()?
        .is_dir()
        .then(|| fsutil::object_identity(last).ok())
        .flatten()
}

fn visible(a: &InstalledApp, rules: &IgnoreList) -> bool {
    !a.name.trim().is_empty()
        && !ignore::is_app_ignored(rules, &a.name, &a.publisher, &a.install_location)
}
fn refers_to_image(a: &InstalledApp, image: &str) -> bool {
    let icon = a
        .display_icon
        .rsplit_once(',')
        .filter(|(_, n)| n.trim().parse::<i32>().is_ok())
        .map_or(a.display_icon.as_str(), |(s, _)| s);
    inventory::normalized(icon.trim().trim_matches('"')) == image
        || [&a.uninstall_string, &a.quiet_uninstall_string]
            .iter()
            .any(|s| {
                let trimmed = s.trim();
                let exe = trimmed
                    .strip_prefix('"')
                    .and_then(|v| v.split_once('"'))
                    .map(|v| v.0)
                    .unwrap_or_else(|| trimmed.split_whitespace().next().unwrap_or_default());
                inventory::normalized(exe) == image
            })
}

struct Group<'a> {
    first: &'a InstalledApp,
    twin: Option<&'a InstalledApp>,
    hit: bool,
    certain: bool,
}
impl<'a> Group<'a> {
    fn records(&self) -> impl Iterator<Item = &'a InstalledApp> {
        std::iter::once(self.first).chain(self.twin)
    }
}
fn resolve(
    raw: &[InstalledApp],
    rules: &IgnoreList,
    coverage: ScanCompleteness,
    selected: Option<&InstalledApp>,
    image: Option<&str>,
    current: impl Fn(&InstalledApp) -> bool,
) -> Result<Comparison, String> {
    let complete = coverage.status == ScanStatus::Complete
        && coverage.failed_roots.is_empty()
        && coverage.roots_scanned == 4;
    let mut result = Comparison {
        state: "unknown",
        app_key: None,
        coverage,
        installs: vec![],
        hidden_conflict: false,
        unresolved: !complete,
    };
    let host = image.is_some_and(host_only);
    let parents = image.map(image_parents).transpose()?.unwrap_or_default();
    let norm = image.map(inventory::normalized).unwrap_or_default();
    let mut identities = HashMap::new();
    let mut groups: Vec<Group<'_>> = Vec::new();
    let mut views: HashMap<String, Vec<usize>> = HashMap::new();
    let selected_root = selected
        .map(|a| a.install_location.as_str())
        .unwrap_or_default();
    let selected_id = if safe_root(selected_root) {
        root_identity(selected_root)
    } else {
        None
    };
    let mut selected_seen = false;
    for a in raw {
        if scan_task::cancelled() {
            return Err("scan:cancelled".into());
        }
        let selected_row = selected.is_some_and(|s| same_registration(a, s));
        selected_seen |= selected_row;
        let root = &a.install_location;
        let normalized = inventory::normalized(root);
        let lexical = if selected.is_some() {
            inventory::overlaps(root, selected_root)
        } else {
            !normalized.is_empty() && Path::new(&norm).starts_with(&normalized)
        };
        let id = if !normalized.is_empty() && fsutil::is_local_drive_path(root) {
            *identities
                .entry(root)
                .or_insert_with(|| root_identity(root))
        } else {
            None
        };
        let same = id.is_some_and(|id| parents.contains(&id) || Some(id) == selected_id);
        let hit = lexical || same || selected_row || (image.is_some() && refers_to_image(a, &norm));
        let certain = if image.is_some() {
            same && safe_root(root)
        } else {
            selected_row
        };
        // Pair one row per view. Matching display names and legacy aliases carry no authority.
        let key = a
            .registry_key
            .rsplit('\\')
            .next()
            .unwrap_or_default()
            .to_lowercase();
        if matches!(a.source.as_str(), "HKLM32" | "HKLM64") && !key.is_empty() {
            let prior = views.entry(key).or_default();
            if let Some(g) = prior
                .iter()
                .map(|&i| &groups[i])
                .position(|g| g.twin.is_none() && inventory::duplicate_views(g.first, a))
            {
                let group = &mut groups[prior[g]];
                group.twin = Some(a);
                group.hit |= hit;
                group.certain |= certain;
                continue;
            }
            prior.push(groups.len());
        }
        groups.push(Group {
            first: a,
            twin: None,
            hit,
            certain,
        });
    }
    if selected.is_some() && !selected_seen {
        return Err(CHANGED.into());
    }
    let hits = groups.iter().filter(|g| g.hit).collect::<Vec<_>>();
    let mut names = HashSet::new();
    for group in &hits {
        if !group.records().all(|a| visible(a, rules)) {
            result.hidden_conflict = true;
            continue;
        }
        names.insert(group.first.name.to_lowercase());
    }
    let candidate = if hits.len() == 1 && hits[0].certain && !result.hidden_conflict {
        hits[0].records().find(|r| current(r))
    } else {
        None
    };
    result.unresolved |= hits.len() == 1 && candidate.is_none();
    result.state = if host {
        "host_only"
    } else if result.hidden_conflict || hits.len() > 1 {
        "ambiguous"
    } else if result.unresolved {
        "unknown"
    } else if let Some(a) = candidate {
        result.app_key = Some(apps::app_key(a));
        "matched"
    } else {
        "unregistered"
    };
    for g in &groups {
        if (!g.hit && !names.contains(&g.first.name.to_lowercase()))
            || !g.records().all(|a| visible(a, rules))
        {
            continue;
        }
        let a = g.records().find(|r| current(r)).unwrap_or(g.first);
        let relation = if !g.hit {
            "other"
        } else if selected.is_some()
            && g.records()
                .any(|r| selected.is_some_and(|s| same_registration(r, s)))
        {
            "selected"
        } else if result.state == "matched" {
            "matches"
        } else {
            "conflict"
        };
        result.installs.push(Install {
            name: a.name.clone(),
            version: a.version.clone(),
            publisher: a.publisher.clone(),
            source: a.source.clone(),
            location: a.install_location.clone(),
            registration: a
                .registry_key
                .rsplit('\\')
                .next()
                .unwrap_or_default()
                .to_owned(),
            relation,
        });
    }
    result.installs.sort_by_key(|a| match a.relation {
        "matches" | "selected" => 0,
        "conflict" => 1,
        _ => 2,
    });
    Ok(result)
}

pub(crate) fn compare(
    selected: Option<&InstalledApp>,
    image: Option<&str>,
) -> Result<Comparison, String> {
    let (rules, stamp) = inventory::visibility()?;
    let (raw, coverage) = apps::scan_install_registrations();
    let view = resolve(&raw, &rules, coverage, selected, image, |a| {
        apps::current_app(&apps::app_key(a)).is_some_and(|current| same_registration(a, &current))
    })?;
    if inventory::visibility()?.1 != stamp {
        return Err(CHANGED.into());
    }
    Ok(view)
}

#[tauri::command]
pub(crate) async fn compare_installations(
    app_key: String,
    scan_id: u32,
) -> Result<Comparison, String> {
    tauri::async_runtime::spawn_blocking(move || {
        scan_task::run_scoped(scan_id, "install-detail", || {
            let selected = apps::current_app(&app_key).ok_or(CHANGED)?;
            compare(Some(&selected), None)
        })
    })
    .await
    .map_err(|_| CHANGED)??
}

#[cfg(test)]
mod tests;
