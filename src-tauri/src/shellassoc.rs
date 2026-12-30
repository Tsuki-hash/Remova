//! Read-only association diagnostics. Keep observations from every view
//! until conflicts have been resolved, then apply independent display limits.
#[cfg(test)]
mod diagnostics_tests;
mod observe;
#[cfg(test)]
mod tests;

use crate::regscan::{DiagnosticValue as Value, Stop};
use crate::scan_contract::{ScanCompleteness, ScanStatus};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
    time::{Duration, Instant},
};

const RESULT_CAP: usize = 120;
const ENUM_LIMIT: u32 = 10_000;
const TARGET_LIMIT: u32 = 10_000;
const COMPAT: &str = r"HKCU\Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Compatibility Assistant\Store";
const VIEWS: [&str; 4] = ["HKCU", "HKCU32", "HKLM64", "HKLM32"];

#[derive(Clone, Default)]
struct Owners {
    images: HashSet<String>,
    roots: HashSet<String>,
    possible: HashSet<(bool, Vec<String>)>,
    failures: Vec<Source>,
    incomplete: bool,
}
impl Owners {
    fn uncertain(&self, target: &str) -> bool {
        fn matches(candidate: &str, parts: &[String]) -> bool {
            let Some((prefix, rest)) = parts.split_first() else {
                return false;
            };
            let Some((suffix, middle)) = rest.split_last() else {
                return false;
            };
            let Some(mut tail) = candidate
                .strip_prefix(prefix)
                .and_then(|s| s.strip_suffix(suffix))
            else {
                return false;
            };
            for part in middle {
                let Some((_, rest)) = tail.split_once(part.as_str()) else {
                    return false;
                };
                tail = rest;
            }
            true
        }
        if self.possible.is_empty() {
            return false;
        }
        let key = crate::inventory::normalized(target);
        self.possible.iter().any(|(directory, parts)| {
            if *directory {
                Path::new(&key)
                    .ancestors()
                    .skip(1)
                    .filter_map(Path::to_str)
                    .any(|p| matches(p, parts))
            } else {
                matches(&key, parts)
            }
        })
    }
    fn references(&self, target: &str) -> bool {
        let key = crate::inventory::normalized(target);
        self.images.contains(&key)
            || Path::new(&key)
                .ancestors()
                .skip(1)
                .filter_map(Path::to_str)
                .any(|p| self.roots.contains(p))
    }
}
trait Probe {
    fn names(&self, root: &str, values: bool, deadline: Instant)
        -> crate::regscan::Reading<String>;
    fn value(&self, key: &str, name: &str) -> Result<Option<Value>, &'static str>;
    fn read_value(&self, key: &str, name: &str) -> Result<Option<Value>, &'static str> {
        if crate::scan_task::cancelled() {
            return Err("cancelled");
        }
        self.value(key, name)
    }
    fn target(&self, path: &str) -> Option<bool>;
    fn owners(&self) -> Owners;
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellAssocOrphan {
    pub class: String,
    pub key: String,
    pub exe_path: String,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ShellAssocScanResult {
    pub orphans: Vec<ShellAssocOrphan>,
    #[serde(default)]
    pub omitted: u32,
    #[serde(default)]
    pub completeness: ScanCompleteness,
    #[serde(skip_deserializing)]
    counts: Counts,
    #[serde(skip_deserializing)]
    sources: Vec<Source>,
    #[serde(skip_deserializing)]
    details: Vec<Detail>,
}
#[derive(Debug, Default, Clone, Serialize)]
struct Counts {
    missing: u32,
    conflict: u32,
    unknown: u32,
    used: u32,
    present: u32,
}
#[derive(Debug, Default, Clone, Serialize)]
struct Source {
    kind: &'static str,
    view: &'static str,
    enumerated: usize,
    enum_limit: u32,
    targets: u32,
    target_limit: u32,
    shown: u32,
    displayed_by_status: BTreeMap<&'static str, u32>,
    shared_missing: u32,
    merged: u32,
    omitted: u32,
    display_limit: usize,
    stop: Option<Stop>,
    errors: u32,
    first_error: Option<Stop>,
}
#[derive(Debug, Clone, Serialize)]
struct Detail {
    class: &'static str,
    entry: String,
    status: &'static str,
    origins: Vec<Origin>,
}
#[derive(Debug, Clone, Serialize)]
struct Origin {
    view: &'static str,
    key: String,
    target: String,
    alternate: Option<String>,
    reason: Option<&'static str>,
    exists: Option<bool>,
    referenced: bool,
}

struct Candidate {
    class: &'static str,
    key: String,
    target: String,
    alternate: Option<String>,
    reason: Option<&'static str>,
    identity: Option<String>,
    read_error: Option<&'static str>,
}
impl Candidate {
    fn unknown(class: &'static str, key: &str, why: &'static str) -> Self {
        Self {
            class,
            key: key.into(),
            target: String::new(),
            alternate: None,
            reason: Some(why),
            identity: None,
            read_error: None,
        }
    }
    fn resolve(
        class: &'static str,
        key: &str,
        text: &str,
        command: bool,
        identity: Option<String>,
    ) -> Self {
        match observe::direct(text, command) {
            Ok(target) => Self {
                class,
                key: key.into(),
                target,
                alternate: None,
                reason: None,
                identity,
                read_error: None,
            },
            Err(why) => Self::unknown(class, key, why),
        }
    }
}
struct Observed {
    source: usize,
    entry: String,
    candidate: Candidate,
    exists: Option<bool>,
    referenced: bool,
}
#[derive(Default)]
struct Inventory {
    sources: Vec<Source>,
    groups: BTreeMap<(&'static str, String), Vec<Observed>>,
    inspected: HashMap<String, Option<bool>>,
    incomplete_owners: bool,
}
impl Inventory {
    fn collect(
        &mut self,
        probe: &impl Probe,
        owners: &Owners,
        kind: &'static str,
        view: &'static str,
    ) {
        let root = match kind {
            "applications" => format!(r"{view}\Software\Classes\Applications"),
            "com" => format!(r"{view}\Software\Classes\CLSID"),
            "compat_store" => COMPAT.into(),
            _ => format!(r"{view}\Software\Classes"),
        };
        let deadline = Instant::now() + Duration::from_secs(4);
        let names = probe.names(&root, kind == "compat_store", deadline);
        let source = self.sources.len();
        let mut info = Source {
            kind,
            view,
            enumerated: names.items.len(),
            enum_limit: ENUM_LIMIT,
            targets: 0,
            target_limit: TARGET_LIMIT,
            shown: 0,
            displayed_by_status: BTreeMap::new(),
            shared_missing: 0,
            merged: 0,
            omitted: 0,
            display_limit: RESULT_CAP,
            stop: names.stop,
            errors: 0,
            first_error: None,
        };
        let mut bytes = 0usize;
        for (index, entry) in names.items.into_iter().enumerate() {
            let at = index as u32;
            if crate::scan_task::cancelled()
                || Instant::now() >= deadline
                || bytes >= 4 * 1024 * 1024
            {
                let reason = if crate::scan_task::cancelled() {
                    "cancelled"
                } else if Instant::now() >= deadline {
                    "timeout"
                } else {
                    "limit"
                };
                info.stop = Some(Stop { at, reason });
                break;
            }
            let Some(mut candidate) = observe::read(probe, kind, &root, &entry) else {
                continue;
            };
            if crate::scan_task::cancelled() {
                info.stop = Some(Stop {
                    at,
                    reason: "cancelled",
                });
                break;
            }
            if let Some(reason) = candidate.read_error {
                info.errors += 1;
                info.first_error.get_or_insert(Stop { at, reason });
            }
            bytes = bytes.saturating_add(
                entry.len()
                    + candidate.key.len()
                    + candidate.target.len()
                    + candidate.alternate.as_ref().map_or(0, String::len)
                    + candidate.identity.as_ref().map_or(0, String::len),
            );
            let mut exists = None;
            let mut referenced = false;
            if candidate.reason.is_none() {
                if info.targets >= TARGET_LIMIT {
                    info.stop = Some(Stop {
                        at,
                        reason: "limit",
                    });
                    break;
                }
                info.targets += 1;
                let key = crate::inventory::normalized(&candidate.target);
                exists = *self
                    .inspected
                    .entry(key)
                    .or_insert_with(|| probe.target(&candidate.target));
                referenced = owners.references(&candidate.target);
                if exists.is_none() {
                    candidate.reason = Some("unreadable")
                } else if !referenced
                    && exists == Some(false)
                    && owners.uncertain(&candidate.target)
                {
                    candidate.reason = Some("variable")
                }
            }
            self.groups
                .entry((kind, entry.to_lowercase()))
                .or_default()
                .push(Observed {
                    source,
                    entry,
                    candidate,
                    exists,
                    referenced,
                });
        }
        self.sources.push(info);
    }
}
fn origin(row: &Observed, source: &Source, gap: bool) -> Origin {
    let c = &row.candidate;
    Origin {
        view: source.view,
        key: c.key.clone(),
        target: c.target.clone(),
        alternate: c.alternate.clone(),
        reason: c.reason.or(gap.then_some("incomplete")),
        exists: row.exists,
        referenced: row.referenced,
    }
}

impl Inventory {
    fn report(&self, finished: bool) -> ShellAssocScanResult {
        let mut report = ShellAssocScanResult {
            sources: self.sources.clone(),
            ..Default::default()
        };
        let mut incomplete = HashSet::new();
        let mut failed = vec![];
        for src in &self.sources {
            if src.stop.is_some() {
                incomplete.insert(src.kind);
            }
            if src.stop.is_some() || src.errors > 0 {
                failed.push(format!("{}:{}", src.view, src.kind))
            }
        }
        if self.incomplete_owners && !self.sources.iter().any(|s| s.kind == "installations") {
            failed.push("installations".into())
        }
        let mut displayed = HashMap::new();
        let mut legacy = 0;
        for ((kind, _), rows) in &self.groups {
            if crate::scan_task::cancelled() {
                break;
            }
            let gap = !finished || incomplete.contains(kind) || self.incomplete_owners;
            // A service override can explain why a target was not probed.
            // It does not erase disagreement between the two COM values.
            let targets = rows
                .iter()
                .flat_map(|r| {
                    std::iter::once(&r.candidate.target).chain(r.candidate.alternate.iter())
                })
                .filter(|p| !p.is_empty())
                .map(|p| crate::inventory::normalized(p))
                .collect::<HashSet<_>>();
            let conflict = targets.len() > 1;
            let unknown = gap
                || rows
                    .iter()
                    .any(|r| r.candidate.reason.is_some() || r.exists.is_none());
            // A disagreement belongs to the entry. Equal strings alone never
            // prove that two registry views address the same underlying key.
            let mut partitions = BTreeMap::new();
            for (index, row) in rows.iter().enumerate() {
                let group = if conflict || unknown {
                    String::new()
                } else {
                    row.candidate
                        .identity
                        .clone()
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| format!("#{index}"))
                };
                partitions.entry(group).or_insert_with(Vec::new).push(row);
            }
            for observations in partitions.into_values() {
                let Some(first) = observations.first() else {
                    continue;
                };
                let status = if conflict {
                    report.counts.conflict += 1;
                    "conflict"
                } else if unknown {
                    report.counts.unknown += 1;
                    "unknown"
                } else if observations.iter().any(|r| r.referenced) {
                    report.counts.used += 1;
                    "used"
                } else if observations.iter().any(|r| r.exists == Some(true)) {
                    report.counts.present += 1;
                    "present"
                } else {
                    report.counts.missing += 1;
                    "missing"
                };
                let primary = first.source;
                let c = &first.candidate;
                let original = self.sources[primary].view == "HKCU"
                    && matches!(c.class, "applications" | "url_protocol" | "compat_store");
                let count = if original && status == "missing" {
                    &mut legacy
                } else {
                    displayed.entry((primary, status)).or_insert(0)
                };
                let show = *count < RESULT_CAP;
                if show {
                    *count += 1;
                }
                for (index, r) in observations.iter().enumerate() {
                    let source = &mut report.sources[r.source];
                    if !show {
                        source.omitted += 1;
                    } else if index == 0 {
                        source.shown += 1;
                        *source.displayed_by_status.entry(status).or_default() += 1;
                        if original && status == "missing" {
                            source.shared_missing += 1;
                        }
                    } else {
                        source.merged += 1;
                    }
                }
                if status == "missing" {
                    if show {
                        report.orphans.push(ShellAssocOrphan {
                            class: c.class.into(),
                            key: c.key.clone(),
                            exe_path: c.target.clone(),
                        });
                    } else {
                        report.omitted += 1
                    }
                }
                if show {
                    let origins = observations
                        .iter()
                        .map(|r| origin(r, &self.sources[r.source], gap))
                        .collect();
                    report.details.push(Detail {
                        class: c.class,
                        entry: first.entry.clone(),
                        status,
                        origins,
                    });
                }
            }
        }
        let roots = self.sources.len() as u32;
        report.completeness = if crate::scan_task::cancelled() {
            ScanCompleteness::cancelled(roots)
        } else if !finished || !failed.is_empty() || report.sources.iter().any(|s| s.omitted > 0) {
            ScanCompleteness::partial(roots, failed)
        } else {
            ScanCompleteness {
                status: ScanStatus::Complete,
                roots_scanned: roots,
                failed_roots: vec![],
            }
        };
        report
    }
}
fn scan_with(
    probe: &impl Probe,
    mut publish: impl FnMut(ShellAssocScanResult),
) -> ShellAssocScanResult {
    let mut inventory = Inventory::default();
    if crate::scan_task::cancelled() {
        return inventory.report(false);
    }
    let owners = probe.owners();
    inventory.incomplete_owners = owners.incomplete;
    inventory.sources.extend(owners.failures.iter().cloned());
    for (i, view) in VIEWS.into_iter().enumerate() {
        for kind in ["applications", "classes", "compat_store"] {
            if kind == "compat_store" && i != 0 {
                continue;
            }
            if crate::scan_task::cancelled() {
                return inventory.report(false);
            }
            inventory.collect(probe, &owners, kind, view);
        }
        if i == 0 || i == VIEWS.len() - 1 {
            publish(inventory.report(false));
        }
    }
    for view in VIEWS {
        if crate::scan_task::cancelled() {
            return inventory.report(false);
        }
        inventory.collect(probe, &owners, "com", view);
    }
    inventory.report(true)
}

pub(crate) fn scan_shell_assoc_orphans(
    publish: impl FnMut(ShellAssocScanResult),
) -> ShellAssocScanResult {
    scan_with(&observe::Local, publish)
}
