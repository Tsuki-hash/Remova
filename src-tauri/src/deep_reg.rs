//! Explicit, bounded, read-only deep registry check (M5-4, SOP §9).
//!
//! The normal analyze pass only looks at exact `SOFTWARE\<slug>` keys. This
//! check lets the user ask "did the vendor bury the product one level deeper?"
//! without ever offering a delete: bounded by a key budget and a wall-clock
//! deadline, matched only on name-boundary keywords from the app name.

use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RegistryCheckHit {
    pub key: String,
    pub name: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RegistryCheckResult {
    #[serde(default)]
    pub sources: Vec<Coverage>,
    pub hits: Vec<RegistryCheckHit>,
    pub scanned: u32,
    pub truncated: bool,
    pub timed_out: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Coverage {
    pub root: String,
    pub scanned: u32,
    pub state: String,
}

const ROOTS: [&str; 3] = [r"HKLM64\SOFTWARE", r"HKLM32\SOFTWARE", r"HKCU\SOFTWARE"];
const SKIP_VENDORS: &[&str] = &[
    "CLASSES",
    "POLICIES",
    "WOW6432NODE",
    "REGISTEREDAPPLICATIONS",
    "CLIENTS",
    "WINDOWS NT",
    "SYSTEM",
];
const MAX_KEYS: u32 = 4_000;
const MAX_CHILDREN_PER_VENDOR: usize = 64;
const BUDGET: Duration = Duration::from_millis(2_000);

pub fn deep_registry_check(app_name: &str) -> Result<RegistryCheckResult, String> {
    check_sources(app_name, &[])
}

pub(crate) fn check_sources(
    app_name: &str,
    sources: &[String],
) -> Result<RegistryCheckResult, String> {
    if sources.iter().any(|root| !ROOTS.contains(&root.as_str())) {
        return Err("review:invalid".into());
    }
    if app_name.trim().is_empty() || app_name.chars().count() > 200 {
        return Err("deep_registry_invalid_name".into());
    }
    crate::fsutil::validate_native_name(app_name)?;
    let keywords = keywords(app_name);
    if keywords.is_empty() {
        return Err("deep_registry_too_generic".into());
    }
    let start = std::time::Instant::now();
    Ok(checked_walk(
        |key, limit| crate::regscan::review_subkeys(key, limit, || start.elapsed() >= BUDGET),
        || start.elapsed(),
        &keywords,
        sources,
    ))
}

#[derive(Debug, Default)]
struct Keywords {
    product: String,
    /// Whole-product variants; used for a vendor-level key.
    strong: Vec<String>,
    /// Individual meaningful words; used only for a child key such as
    /// `Microsoft\Office`, never to report a vendor root.
    weak: Vec<String>,
}

impl Keywords {
    fn is_empty(&self) -> bool {
        self.strong.is_empty() && self.weak.is_empty()
    }
}

fn keywords(app_name: &str) -> Keywords {
    const STOPWORDS: &[&str] = &[
        "update",
        "updater",
        "client",
        "server",
        "tools",
        "tool",
        "suite",
        "studio",
        "driver",
        "drivers",
        "runtime",
        "library",
        "service",
        "desktop",
        "cloud",
        "player",
        "editor",
        "manager",
        "console",
        "launcher",
        "windows",
        "software",
        "application",
        "app",
        "setup",
        "installer",
        "uninstall",
    ];
    let mut out = Keywords {
        product: app_name.trim().to_lowercase(),
        ..Keywords::default()
    };
    for slug in crate::scanner::slugify(app_name) {
        let slug = slug.trim().to_lowercase();
        if slug.chars().count() < 4 || out.strong.contains(&slug) {
            continue;
        }
        out.strong.push(slug);
    }
    out.strong.truncate(8);
    for token in app_name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
    {
        let token = token.to_lowercase();
        if token.chars().count() < 4
            || STOPWORDS.contains(&token.as_str())
            || out.strong.contains(&token)
            || out.weak.contains(&token)
        {
            continue;
        }
        out.weak.push(token);
    }
    out
}

#[cfg(test)]
fn walk_with(
    mut list: impl FnMut(&str) -> Vec<String>,
    elapsed: impl FnMut() -> Duration,
    keywords: &Keywords,
) -> RegistryCheckResult {
    checked_walk(|path, _| Ok(list(path)), elapsed, keywords, &[])
}

fn stop(elapsed: Duration, count: u32) -> Option<&'static str> {
    if crate::scan_task::cancelled() {
        Some("cancelled")
    } else if elapsed >= BUDGET {
        Some("timeout")
    } else if count >= MAX_KEYS {
        Some("truncated")
    } else {
        None
    }
}

fn read_error(error: &str) -> &'static str {
    match error {
        "review:timeout" => "timeout",
        "scan:cancelled" => "cancelled",
        _ => "failed",
    }
}

fn checked_walk(
    mut list: impl FnMut(&str, usize) -> Result<Vec<String>, String>,
    mut elapsed: impl FnMut() -> Duration,
    keywords: &Keywords,
    sources: &[String],
) -> RegistryCheckResult {
    let mut result = RegistryCheckResult {
        hits: vec![],
        scanned: 0,
        truncated: false,
        timed_out: false,
        sources: vec![],
    };
    let mut seen = std::collections::HashSet::new();
    for root in ROOTS
        .into_iter()
        .filter(|root| sources.is_empty() || sources.iter().any(|s| s == root))
    {
        let start = result.scanned;
        let mut state = "complete";
        let vendors = if let Some(reason) = stop(elapsed(), result.scanned) {
            state = reason;
            vec![]
        } else {
            list(root, (MAX_KEYS - result.scanned) as usize).unwrap_or_else(|e| {
                state = read_error(&e);
                vec![]
            })
        };
        'vendors: for vendor in vendors {
            if let Some(reason) = stop(elapsed(), result.scanned) {
                state = reason;
                break;
            }
            result.scanned += 1;
            let path = format!("{root}\\{vendor}");
            if SKIP_VENDORS.iter().any(|s| s.eq_ignore_ascii_case(&vendor)) {
                continue;
            }
            let before = result.hits.len();
            let limit = MAX_CHILDREN_PER_VENDOR.min((MAX_KEYS - result.scanned) as usize);
            let children = match list(&path, limit) {
                Ok(items) => items,
                Err(e) => {
                    state = read_error(&e);
                    if matches!(state, "timeout" | "cancelled") {
                        break;
                    }
                    vec![]
                }
            };
            if children.len() > limit {
                result.truncated = true;
                if state == "complete" {
                    state = "truncated";
                }
            }
            for child in children.into_iter().take(limit) {
                if let Some(reason) = stop(elapsed(), result.scanned) {
                    state = reason;
                    break 'vendors;
                }
                result.scanned += 1;
                // A longer product name sharing the full prefix must not be
                // rescued by a weaker token match.
                if child.to_lowercase().contains(&keywords.product)
                    && !crate::scanner::name_boundary_hit(&child, &keywords.product)
                {
                    continue;
                }
                let strong = leaf_matches(&child, &keywords.strong);
                if strong || leaf_matches(&child, &keywords.weak) {
                    push_hit(
                        &mut result,
                        &mut seen,
                        &format!("{path}\\{child}"),
                        &child,
                        if strong { "nested" } else { "nested_weak" },
                    );
                }
            }
            if leaf_matches(&vendor, &keywords.strong) && result.hits.len() == before {
                push_hit(&mut result, &mut seen, &path, &vendor, "top_level");
            }
        }
        result.timed_out |= state == "timeout";
        result.truncated |= state == "truncated";
        result.sources.push(Coverage {
            root: root.into(),
            scanned: result.scanned - start,
            state: state.into(),
        });
    }
    result
}

fn leaf_matches(leaf: &str, keywords: &[String]) -> bool {
    keywords
        .iter()
        .any(|keyword| crate::scanner::name_boundary_hit(leaf, keyword))
}

fn push_hit(
    result: &mut RegistryCheckResult,
    seen: &mut std::collections::HashSet<String>,
    path: &str,
    name: &str,
    detail: &str,
) {
    let dedupe = path.to_lowercase();
    if !seen.insert(dedupe) {
        return;
    }
    result.hits.push(RegistryCheckHit {
        key: path.to_string(),
        name: name.to_string(),
        detail: detail.to_string(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(vendor: &str, children: &[&str]) -> Vec<String> {
        let mut out = vec![vendor.to_string()];
        out.extend(children.iter().map(|s| s.to_string()));
        out
    }

    #[test]
    fn reports_only_name_boundary_hits_and_never_the_shared_root() {
        let fake = |key: &str| match key {
            k if k == ROOTS[0] => tree("Acme", &["AcmeTool", "OtherTool"]),
            k if k == format!("{}\\Acme", ROOTS[0]) => {
                vec!["AcmeTool".into(), "OtherTool".into()]
            }
            _ => vec![],
        };
        let result = walk_with(fake, || Duration::ZERO, &keywords("Acme Tool"));
        let keys: Vec<&str> = result.hits.iter().map(|h| h.key.as_str()).collect();
        assert!(keys.contains(&r"HKLM64\SOFTWARE\Acme\AcmeTool"));
        assert!(!keys.iter().any(|k| k.contains("OtherTool")));
        assert!(!keys
            .iter()
            .any(|k| k.eq_ignore_ascii_case(r"HKLM64\SOFTWARE\Acme")));
        assert!(!result.truncated && !result.timed_out);
    }

    #[test]
    fn vendor_key_itself_is_reported_when_no_child_matches() {
        let fake = |key: &str| {
            if key == ROOTS[0] {
                vec!["AcmeTool".into()]
            } else {
                vec![]
            }
        };
        let result = walk_with(fake, || Duration::ZERO, &keywords("AcmeTool"));
        assert_eq!(result.hits.len(), 1);
        assert_eq!(result.hits[0].key, r"HKLM64\SOFTWARE\AcmeTool");
    }

    #[test]
    fn deadline_and_key_budget_stop_the_walk() {
        let many = |key: &str| {
            if key == ROOTS[0] {
                (0..MAX_KEYS + 10).map(|n| format!("Vendor{n}")).collect()
            } else {
                vec![]
            }
        };
        let capped = walk_with(many, || Duration::ZERO, &keywords("AcmeTool"));
        assert!(capped.truncated);
        assert_eq!(capped.scanned, MAX_KEYS);

        let slow = walk_with(
            |key| {
                if key == ROOTS[0] {
                    vec!["Vendor1".into(), "Vendor2".into()]
                } else {
                    vec![]
                }
            },
            {
                let mut ticks = 0u32;
                move || {
                    ticks += 1;
                    Duration::from_millis(u64::from(ticks) * 1_100)
                }
            },
            &keywords("AcmeTool"),
        );
        assert!(slow.timed_out);
        assert!(slow.scanned < 2);
    }

    #[test]
    fn microsoft_vendor_children_are_searchable_without_flagging_the_vendor() {
        let fake = |key: &str| {
            if key == ROOTS[0] {
                vec!["Microsoft".into()]
            } else if key == r"HKLM64\SOFTWARE\Microsoft" {
                vec!["Office".into(), "Windows".into()]
            } else {
                vec![]
            }
        };
        let result = walk_with(fake, || Duration::ZERO, &keywords("Microsoft Office"));
        let keys: Vec<&str> = result.hits.iter().map(|h| h.key.as_str()).collect();
        assert!(keys.contains(&r"HKLM64\SOFTWARE\Microsoft\Office"));
        assert!(!keys
            .iter()
            .any(|k| k.eq_ignore_ascii_case(r"HKLM64\SOFTWARE\Microsoft")));
        assert_eq!(
            result
                .hits
                .iter()
                .find(|h| h.key.ends_with(r"\Microsoft\Office"))
                .map(|h| h.detail.as_str()),
            Some("nested_weak")
        );
    }

    #[test]
    fn error_empty_truncated_and_name_boundaries_are_independent() {
        let result = checked_walk(
            |path, _| match path {
                r"HKLM64\SOFTWARE" => Err("access denied".into()),
                r"HKLM32\SOFTWARE" => Ok(vec![]),
                r"HKCU\SOFTWARE" => Ok(vec!["Vendor".into()]),
                _ => Ok(vec![
                    "星空助手. Pro".into(),
                    "星空助手. Professional".into(),
                ]),
            },
            || Duration::ZERO,
            &keywords("星空助手. Pro"),
            &[],
        );
        assert_eq!(
            result
                .sources
                .iter()
                .map(|s| s.state.as_str())
                .collect::<Vec<_>>(),
            ["failed", "complete", "complete"]
        );
        assert_eq!(result.hits.len(), 1);
        assert_eq!(result.hits[0].name, "星空助手. Pro");
        let partial = checked_walk(
            |key, _| {
                if key == ROOTS[0] {
                    Ok(vec!["Top".into()])
                } else {
                    Ok(vec!["Sample".into(); 65])
                }
            },
            || Duration::ZERO,
            &keywords("AcmeTool"),
            &[ROOTS[0].into()],
        );
        assert_eq!(partial.sources[0].state, "truncated");
        assert_eq!(partial.scanned, 65);
        assert!(check_sources("AcmeTool", &["other".into()]).is_err());
    }

    #[test]
    fn generic_names_are_refused_before_any_registry_read() {
        assert!(deep_registry_check("QQ").is_err());
        assert!(keywords("QQ").is_empty());
        assert!(!keywords("Acme Tool").is_empty());
    }
}
