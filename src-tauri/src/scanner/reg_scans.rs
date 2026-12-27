//! Registry association scans (PATH, shell, drivers, software keys, services, tasks).

use super::*;

pub(super) fn scan_path_env(
    name_slugs: &[String],
    install_low: &str,
    items: &mut Vec<CleanupItem>,
) {
    let mut seen = std::collections::HashSet::new();
    for scope in ["User", "Machine"] {
        if crate::scan_task::cancelled() {
            break;
        }
        // Read the real per-scope PATH (not the merged process env).
        // on read failure skip this scope — never fall back to process PATH
        // (that would mis-tag Machine/User scope).
        let Ok(raw) = crate::regops::read_path_scope_public(scope) else {
            continue;
        };
        for entry in raw.split(';') {
            if crate::scan_task::cancelled() {
                break;
            }
            let e = entry.trim();
            if e.is_empty() {
                continue;
            }
            let key = normalize_for_match(e);
            if key.len() < 3 || !seen.insert(format!("{scope}:{key}")) {
                continue;
            }
            let low = e.replace('/', "\\").to_lowercase();
            // Boundary-anchored install hit: `C:\Steam` must not claim the
            // `C:\SteamTools\bin` PATH entry.
            let hit_install = is_under_install(low.trim_end_matches('\\'), install_low);
            let hit_name = name_slugs
                .iter()
                .any(|n| n.len() >= 4 && super::name_boundary_hit(e, n));
            if !hit_install && !hit_name {
                continue;
            }
            let score = if hit_install { 60 } else { 40 };
            items.push(CleanupItem {
                path: e.to_string(),
                kind: ItemKind::Path,
                score,
                confidence: if hit_install {
                    Confidence::Confirmed
                } else {
                    Confidence::Suspected
                },
                risk: RiskLevel::Medium,
                reason: format!("PATH entry ({scope})"),
                evidence: vec![Evidence {
                    code: "path_env".into(),
                    label: "Environment PATH leftover".into(),
                    weight: score,
                    detail: e.chars().take(120).collect(),
                }],
                shared: false,
                service_bound: false,
                user_data: false,
                user_library: false,
                size_kb: None,
                size_capped: false,
                bucket: None,
            });
        }
    }
}

/// Direct subkeys of `SOFTWARE\Classes` that belong to Windows itself.
///
/// Deleting any of these breaks COM, shell integration or file associations
/// machine-wide. The registry gate has no rule for `SOFTWARE\Classes`, so the
/// scan has to refuse them before they are ever offered.
const SYSTEM_CLASSES_ROOTS: &[&str] = &[
    "CLSID",
    "Interface",
    "TypeLib",
    "AppID",
    "Component Categories",
    "Record",
    "Directory",
    "Folder",
    "Drive",
    "AllFilesystemObjects",
    "*",
    "Applications",
    "Local Settings",
    "MIME",
    "MEDIA",
    "Network",
    "SystemFileAssociations",
    "InternetShortcut",
    "Unknown",
    "Console",
];

/// Shell extension / CLSID / ProgID leftovers (per uninstall SOP).
pub(super) fn scan_shell_extensions(
    name_slugs: &[String],
    install_low: &str,
    items: &mut Vec<CleanupItem>,
) {
    let name_norms: Vec<String> = name_slugs.iter().map(|s| normalize_for_match(s)).collect();
    for alias in ["HKLM64", "HKLM32", "HKCU"] {
        if crate::scan_task::cancelled() {
            break;
        }
        let classes = format!(r"{alias}\SOFTWARE\Classes");
        for leaf in crate::regscan::list_subkeys(&classes) {
            if crate::scan_task::cancelled() {
                break;
            }
            let n = normalize_for_match(&leaf);
            if n.len() < 4 {
                continue;
            }
            // System Classes roots are never leftovers. An unbounded substring
            // match let a product slug that happened to be a substring of
            // `CLSID`, `Interface`, `TypeLib`, `Directory`, … offer the key for
            // deletion, and the registry gate has no rule for `SOFTWARE\Classes`.
            // Windows registry names are case-insensitive, so is the comparison.
            if SYSTEM_CLASSES_ROOTS
                .iter()
                .any(|root| root.eq_ignore_ascii_case(&leaf))
            {
                continue;
            }
            // Word-boundary match, like the CLSID branch below: `network` must
            // not claim `NetworkSettings`, and a four-letter product token must
            // not claim an extension key.
            if !name_norms
                .iter()
                .any(|s| s.len() >= 4 && super::name_boundary_hit(&leaf, s))
            {
                continue;
            }
            let key = format!(r"{classes}\{leaf}");
            if is_safe_to_delete_registry(&key).is_err() {
                continue;
            }
            items.push(CleanupItem {
                path: key,
                kind: ItemKind::Registry,
                score: 35,
                confidence: Confidence::Suspected,
                risk: RiskLevel::Medium,
                reason: format!("Shell/Classes leftover: {leaf}"),
                evidence: vec![Evidence {
                    code: "shell_class".into(),
                    label: "Classes key name matches product".into(),
                    weight: 35,
                    detail: leaf,
                }],
                shared: false,
                service_bound: false,
                user_data: false,
                user_library: false,
                size_kb: None,
                size_capped: false,
                bucket: None,
            });
        }
        // HKLM32 selects the 32-bit view itself. Do not walk its explicit
        // Wow6432Node again. Per-user 32-bit registrations have no HKCU32
        // alias in our reader, so keep their explicit root once.
        let has_strong = (!install_low.is_empty()
            && install_low
                .trim_end_matches('\\')
                .split('\\')
                .filter(|s| !s.is_empty())
                .count()
                >= 2)
            || name_norms.iter().any(|s| s.len() >= 5);
        if !has_strong {
            continue;
        }
        for root in clsid_roots(alias) {
            if crate::scan_task::cancelled() {
                break;
            }
            let leaves = crate::regscan::list_subkeys(&root);
            let keys: Vec<String> = leaves
                .iter()
                .map(|leaf| format!(r"{root}\{leaf}"))
                .collect();
            for (leaf, default) in leaves
                .iter()
                .zip(crate::regscan::read_string_defaults_cached(&keys))
            {
                if crate::scan_task::cancelled() {
                    break;
                }
                let def = default.unwrap_or_default();
                let name_hit = name_slugs
                    .iter()
                    .any(|s| s.len() >= 5 && super::name_boundary_hit(&format!("{leaf} {def}"), s));
                // boundary-anchored on the raw default string — the
                // normalized contains form matched any class whose default merely
                // contained the install slug (`C:\App` → `capp` in "captured").
                let install_hit = super::cmdline_refs_install(&def, install_low);
                if !name_hit && !install_hit {
                    continue;
                }
                let key = format!(r"{root}\{leaf}");
                if is_safe_to_delete_registry(&key).is_err() {
                    continue;
                }
                items.push(CleanupItem {
                    path: key,
                    kind: ItemKind::Registry,
                    score: 40,
                    confidence: Confidence::Suspected,
                    risk: RiskLevel::High,
                    reason: format!("CLSID leftover: {leaf}"),
                    evidence: vec![Evidence {
                        code: "shell_clsid".into(),
                        label: "CLSID description matches product".into(),
                        weight: 40,
                        detail: def.chars().take(80).collect(),
                    }],
                    shared: false,
                    service_bound: false,
                    user_data: false,
                    user_library: false,
                    size_kb: None,
                    size_capped: false,
                    bucket: None,
                });
            }
        }
    }
}

fn clsid_roots(alias: &str) -> Vec<String> {
    let mut roots = vec![format!(r"{alias}\SOFTWARE\Classes\CLSID")];
    if alias == "HKCU" {
        roots.push(format!(r"{alias}\SOFTWARE\Classes\Wow6432Node\CLSID"));
    }
    roots
}

/// One enumeration of the Services key shared by service/driver scanning and
/// service-bound marking. Each analyze used to enumerate the same tree three
/// times (and once more for every batch item).
#[derive(PartialEq, Clone)]
pub(crate) struct ServiceSnapshot {
    pub name: String,
    pub key_path: String,
    pub image: String,
    pub svc_type: Option<u32>,
}

pub(crate) fn service_snapshot() -> std::sync::Arc<Vec<ServiceSnapshot>> {
    use std::time::{Duration, Instant};

    // Long enough to cover one batch analyze; destructive operations invalidate
    // it explicitly, so a stale list never survives a real service change.
    const TTL: Duration = Duration::from_secs(30);
    let cache = service_cache();
    if let Ok(guard) = cache.lock() {
        if let Some((at, snapshot)) = guard.as_ref() {
            if at.elapsed() < TTL {
                return std::sync::Arc::clone(snapshot);
            }
        }
    }
    let root = r"HKLM64\SYSTEM\CurrentControlSet\Services";
    let mut out = Vec::new();
    for name in crate::regscan::list_subkeys(root) {
        if crate::scan_task::cancelled() {
            break;
        }
        let key_path = format!("{root}\\{name}");
        out.push(ServiceSnapshot {
            name,
            svc_type: crate::regscan::read_dword(&key_path, "Type"),
            image: service_image_string(&key_path),
            key_path,
        });
    }
    let snapshot = std::sync::Arc::new(out);
    // A cancelled enumeration is partial by definition. Never publish it: the
    // service_bound keep gate would trust an incomplete list for the next
    // analyze even though the running services are still there.
    if !crate::scan_task::cancelled() {
        if let Ok(mut guard) = cache.lock() {
            *guard = Some((Instant::now(), std::sync::Arc::clone(&snapshot)));
        }
    }
    snapshot
}

type ServiceCache =
    std::sync::Mutex<Option<(std::time::Instant, std::sync::Arc<Vec<ServiceSnapshot>>)>>;

fn service_cache() -> &'static ServiceCache {
    static CACHE: std::sync::OnceLock<ServiceCache> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(None))
}

/// Drop the cached service snapshot after a destructive operation so the next
/// scan observes removed or created services instead of a stale list.
pub(crate) fn invalidate_service_snapshot() {
    if let Ok(mut guard) = service_cache().lock() {
        *guard = None;
    }
    if let Ok(mut guard) = service_key_cache().lock() {
        *guard = None;
    }
}

use crate::protection::ProtectedRoots;
use std::sync::Arc;

type ServiceKeyCache = std::sync::Mutex<Option<(Vec<ServiceSnapshot>, Arc<ProtectedRoots>)>>;

fn service_key_cache() -> &'static ServiceKeyCache {
    static CACHE: std::sync::OnceLock<ServiceKeyCache> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(None))
}

/// Only reuse identities derived from this exact list. Never authorize a
/// write from the display cache.
fn service_keys_for(snapshot: &[ServiceSnapshot]) -> Arc<ProtectedRoots> {
    if let Ok(guard) = service_key_cache().lock() {
        if let Some((rows, keys)) = guard.as_ref() {
            if rows == snapshot && keys.verify_links().is_ok() {
                return Arc::clone(keys);
            }
        }
    }
    let mut paths: Vec<_> = snapshot
        .iter()
        .take_while(|_| !crate::scan_task::cancelled())
        .filter_map(|s| service_image_exe(&s.image))
        .collect();
    paths.sort_unstable();
    let keys = Arc::new(ProtectedRoots::collect_until(
        paths.iter().filter_map(|p| p.to_str()),
        crate::scan_task::cancelled,
    ));
    if !crate::scan_task::cancelled() {
        if let Ok(mut guard) = service_key_cache().lock() {
            *guard = Some((snapshot.to_vec(), Arc::clone(&keys)));
        }
    }
    keys
}

/// A missing ImagePath is normal for some service entries. A failed read
/// cannot establish that there are no services using the selected tree.
pub(crate) fn live_service_roots() -> Result<ProtectedRoots, &'static str> {
    use crate::protection::tree::UNKNOWN;
    const ROOT: &str = r"HKLM64\SYSTEM\CurrentControlSet\Services";
    const LIMIT: usize = 10_000;
    let stopped = || crate::executor::scoped_cleanup_cancelled() == Some(true);
    let names = crate::regscan::review_subkeys(ROOT, LIMIT, stopped).map_err(|_| UNKNOWN)?;
    if names.len() > LIMIT || names.is_empty() {
        return Err(UNKNOWN);
    }
    let mut paths = Vec::new();
    for name in names {
        if stopped() {
            return Err(UNKNOWN);
        }
        let Some((data, typ)) =
            crate::regops::read_reg_value_bytes(&format!(r"{ROOT}\{name}"), "ImagePath")
                .map_err(|_| UNKNOWN)?
        else {
            continue;
        };
        if !matches!(typ, 1 | 2) || data.len() % 2 != 0 {
            return Err(UNKNOWN);
        }
        let image = crate::fsutil::wstring_from_reg_data(&data);
        if image.trim().is_empty() {
            continue;
        }
        let path = service_image_exe(&image).ok_or(UNKNOWN)?;
        if !path.is_absolute() {
            return Err(UNKNOWN);
        }
        paths.push(path);
    }
    paths.sort_unstable();
    let roots = ProtectedRoots::collect_until(paths.iter().filter_map(|p| p.to_str()), stopped);
    if stopped() {
        return Err(UNKNOWN);
    }
    Ok(roots)
}

/// Kernel/file-system drivers under Services (Type=1) (per uninstall SOP).
pub(super) fn scan_drivers(
    snapshot: &[ServiceSnapshot],
    name_slugs: &[String],
    install_low: &str,
    items: &mut Vec<CleanupItem>,
) {
    for svc in snapshot {
        if crate::scan_task::cancelled() {
            break;
        }
        let Some(svc_type) = svc.svc_type else {
            continue;
        };
        // 1 = kernel driver, 2 = file system driver
        if svc_type != 1 && svc_type != 2 {
            continue;
        }
        let svc_path = &svc.key_path;
        if is_safe_to_delete_registry(svc_path).is_err() {
            continue;
        }
        let image = &svc.image;
        let hit_install = super::cmdline_refs_install(image, install_low);
        let strong = hit_install
            || name_slugs
                .iter()
                .any(|n| n.len() >= 5 && super::name_boundary_hit(&svc.name, n));
        if !strong {
            continue;
        }
        items.push(CleanupItem {
            path: svc_path.clone(),
            kind: ItemKind::Registry,
            score: 45,
            confidence: Confidence::Suspected,
            risk: RiskLevel::High,
            reason: format!("Driver leftover: {}", svc.name),
            evidence: vec![Evidence {
                code: "driver".into(),
                label: "System driver matches product".into(),
                weight: 45,
                detail: image.chars().take(120).collect(),
            }],
            shared: false,
            service_bound: false,
            user_data: false,
            user_library: false,
            size_kb: None,
            size_capped: false,
            bucket: None,
        });
    }
}

pub(super) fn scan_software_keys(name_slugs: &[String], name: &str, items: &mut Vec<CleanupItem>) {
    scan_software_keys_with(name_slugs, name, items, crate::regscan::target_exists);
}

fn scan_software_keys_with(
    name_slugs: &[String],
    name: &str,
    items: &mut Vec<CleanupItem>,
    exists: impl Fn(&str) -> Result<bool, String>,
) {
    let pubs: [(&str, &str); 3] = [
        ("HKLM64", r"SOFTWARE"),
        ("HKLM32", r"SOFTWARE"),
        ("HKCU", r"SOFTWARE"),
    ];
    for (alias, sub) in pubs {
        if crate::scan_task::cancelled() {
            break;
        }
        let root = format!("{alias}\\{sub}");
        // The first three slugs cover most uninstall records, but a key named
        // after a multi-word display name (`Software\Acme Tool Pro`) is not any
        // single slug. Try the display name verbatim as well, without letting
        // the two forms duplicate one key.
        let mut candidates: Vec<(String, String)> = name_slugs
            .iter()
            .take(3)
            .map(|slug| (format!("{root}\\{slug}"), format!("Software key: {slug}")))
            .collect();
        let exact = name.trim();
        if !exact.is_empty() && !exact.contains('\\') {
            candidates.push((
                format!("{root}\\{exact}"),
                "Software key: exact display name".into(),
            ));
        }
        let mut emitted = std::collections::HashSet::new();
        for (key, reason) in candidates {
            if crate::scan_task::cancelled() {
                break;
            }
            if !emitted.insert(key.to_lowercase()) {
                continue;
            }
            if is_safe_to_delete_registry(&key).is_err() {
                continue;
            }
            if !matches!(exists(&key), Ok(true)) {
                continue;
            }
            let score = 40;
            let (confidence, risk) = finalize_score(score);
            items.push(CleanupItem {
                path: key,
                kind: ItemKind::Registry,
                score,
                confidence,
                risk,
                reason,
                evidence: vec![Evidence {
                    code: "software_key_exact".into(),
                    label: "HKLM/HKCU Software\\Product".into(),
                    weight: score,
                    detail: name.to_string(),
                }],
                shared: false,
                service_bound: false,
                user_data: false,
                user_library: false,
                size_kb: None,
                size_capped: false,
                bucket: None,
            });
        }
    }
}

pub(super) fn scan_services(
    snapshot: &[ServiceSnapshot],
    name_slugs: &[String],
    exe_stems: &[String],
    install_low: &str,
    items: &mut Vec<CleanupItem>,
) {
    for svc in snapshot {
        if crate::scan_task::cancelled() {
            break;
        }
        let svc_path = &svc.key_path;
        if is_safe_to_delete_registry(svc_path).is_err() {
            continue;
        }
        let image = &svc.image;
        // Boundary-anchored install hit on the ImagePath only — a display
        // string or service name that merely contains the install prefix
        // must not look like an install reference.
        let hit_install = super::cmdline_refs_install(image, install_low);
        let strong = hit_install
            || name_slugs
                .iter()
                .any(|n| n.len() >= 6 && super::name_boundary_hit(&svc.name, n));
        let _ = exe_stems;
        if !strong {
            continue;
        }
        // force HIGH suspected regardless of score thresholds
        let score = 40;
        items.push(CleanupItem {
            path: svc_path.clone(),
            kind: ItemKind::Registry,
            score,
            confidence: Confidence::Suspected,
            risk: RiskLevel::High,
            reason: format!("Windows service leftover: {}", svc.name),
            evidence: vec![Evidence {
                code: "windows_service".into(),
                label: "Service matches product (high risk, unselected)".into(),
                weight: score,
                detail: image.chars().take(120).collect(),
            }],
            shared: false,
            service_bound: false,
            user_data: false,
            user_library: false,
            size_kb: None,
            size_capped: false,
            bucket: None,
        });
    }
}

/// Executable path from a service `ImagePath` (quotes and arguments stripped).
/// Environment variables are expanded first: third-party services may use
/// `%ProgramFiles%`, and an unresolved `%VAR%` cannot be matched safely.
pub(crate) fn service_image_exe(image: &str) -> Option<std::path::PathBuf> {
    let expanded = crate::regops::expand_env_string(image.trim());
    let exe = image_exe_token(&expanded)?;
    if exe.contains('%') {
        return None;
    }
    let local = exe.strip_prefix(r"\??\").unwrap_or(exe);
    let lower = local.to_ascii_lowercase();
    if lower.starts_with(r"\systemroot\") || lower.starts_with(r"system32\") {
        let root = std::env::var_os("SystemRoot")?;
        let suffix = if lower.starts_with(r"\systemroot\") {
            &local[12..]
        } else {
            local
        };
        return Some(std::path::PathBuf::from(root).join(suffix));
    }
    Some(local.into())
}

pub(crate) fn image_exe_token(command: &str) -> Option<&str> {
    let command = command.trim();
    let exe = if let Some(rest) = command.strip_prefix('"') {
        rest.split_once('"')?.0
    } else {
        // Unquoted ImagePath values with spaces are legal. Cut at the first
        // `.exe` that ends the token, so `C:\Program Files\Vendor\svc.exe -k`
        // keeps the whole executable path.
        match exe_token_end(command) {
            Some(end) => &command[..end],
            None => command.split_whitespace().next()?,
        }
    };
    if exe.len() <= 3 {
        return None;
    }
    Some(exe)
}

fn exe_token_end(s: &str) -> Option<usize> {
    let lower = s.to_ascii_lowercase();
    let mut from = 0usize;
    while let Some(rel) = lower[from..].find(".exe") {
        let end = from + rel + 4;
        if end == s.len() || s.as_bytes().get(end).is_some_and(u8::is_ascii_whitespace) {
            return Some(end);
        }
        from = end;
    }
    None
}

/// Mark app-like candidates whose directory hosts a registered service image.
///
/// SOP §2.3: a directory referenced by a service is a service data directory,
/// not a leftover — deleting it breaks a still-installed service. The match is
/// component-wise on the resolved key, so `C:\App` does not claim `C:\AppData`.
pub(crate) fn service_uses_directory(path: &std::path::Path, snapshot: &[ServiceSnapshot]) -> bool {
    if crate::scan_task::cancelled() {
        return true;
    }
    let roots = service_keys_for(snapshot);
    crate::scan_task::cancelled() || roots.overlaps(&path.to_string_lossy())
}

pub(crate) fn mark_service_bound(items: &mut [CleanupItem]) {
    let snapshot = service_snapshot();
    mark_service_bound_snapshot(items, snapshot.as_slice());
}

pub(crate) fn mark_service_bound_snapshot(items: &mut [CleanupItem], snapshot: &[ServiceSnapshot]) {
    let service_keys = service_keys_for(snapshot);
    mark_service_bound_with(items, &service_keys);
}

fn mark_service_bound_with(items: &mut [CleanupItem], service_keys: &ProtectedRoots) {
    for item in items.iter_mut() {
        if crate::scan_task::cancelled() {
            return;
        }
        if !matches!(item.kind, ItemKind::Dir | ItemKind::File) {
            continue;
        }
        if service_keys.overlaps(&item.path) {
            item.service_bound = true;
            item.evidence.push(Evidence {
                code: "service_bound".into(),
                label: "Registered service uses this path".into(),
                weight: 0,
                detail: item.path.chars().take(120).collect(),
            });
        }
    }
}

/// M4 (SOP §8-2): MuiCache keeps `FriendlyAppName` values keyed by the full
/// executable path. Only entries whose executable is gone are reported, and
/// only when the path/name matches the app being analyzed.
pub(super) fn scan_muicache(
    name_slugs: &[String],
    install_low: &str,
    items: &mut Vec<CleanupItem>,
) -> bool {
    const KEY: &str =
        r"HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache";
    const MAX_VALUES: usize = 2_000;
    let slugs: Vec<String> = name_slugs
        .iter()
        .filter(|s| super::normalize_for_match(s).len() >= 4)
        .cloned()
        .collect();
    if slugs.is_empty() {
        return false;
    }
    let values = muicache_values();
    scan_muicache_values(
        values.iter().cloned(),
        KEY,
        &slugs,
        install_low,
        |p| p.try_exists().is_ok_and(|exists| !exists),
        items,
        MAX_VALUES,
    )
}

type MuicacheCache =
    std::sync::Mutex<Option<(std::time::Instant, std::sync::Arc<Vec<(String, String)>>)>>;

fn muicache_cache() -> &'static MuicacheCache {
    static CACHE: std::sync::OnceLock<MuicacheCache> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(None))
}

/// The shell cache changes only when programs run or are removed. Cache the
/// value list for a short window so a batch does not re-enumerate ~800 values
/// per app; destructive paths clear it.
fn muicache_values() -> std::sync::Arc<Vec<(String, String)>> {
    use std::time::{Duration, Instant};
    const KEY: &str =
        r"HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache";
    const TTL: Duration = Duration::from_secs(30);
    let cache = muicache_cache();
    if let Ok(guard) = cache.lock() {
        if let Some((at, values)) = guard.as_ref() {
            if at.elapsed() < TTL {
                return std::sync::Arc::clone(values);
            }
        }
    }
    let values = std::sync::Arc::new(crate::regscan::list_values_capped(KEY, 2_001));
    if !crate::scan_task::cancelled() {
        if let Ok(mut guard) = cache.lock() {
            *guard = Some((Instant::now(), std::sync::Arc::clone(&values)));
        }
    }
    values
}

pub(crate) fn invalidate_muicache_cache() {
    if let Ok(mut guard) = muicache_cache().lock() {
        *guard = None;
    }
}

fn scan_muicache_values(
    values: impl Iterator<Item = (String, String)>,
    key: &str,
    slugs: &[String],
    install_low: &str,
    missing: impl Fn(&std::path::Path) -> bool,
    items: &mut Vec<CleanupItem>,
    max_values: usize,
) -> bool {
    for (seen, (value_name, _data)) in values.enumerate() {
        if crate::scan_task::cancelled() {
            break;
        }
        if seen >= max_values {
            return true;
        }
        if !muicache_matches(&value_name, slugs, install_low, &missing) {
            continue;
        }
        let exe = friendly_app_name_exe(&value_name).unwrap_or(&value_name);
        items.push(CleanupItem {
            path: format!("{key}|{value_name}"),
            kind: ItemKind::Registry,
            score: 30,
            confidence: Confidence::Suspected,
            risk: RiskLevel::Medium,
            reason: "MuiCache trace (executable missing)".into(),
            evidence: vec![Evidence {
                code: "muicache_trace".into(),
                label: "Shell friendly-name cache for a missing executable".into(),
                weight: 0,
                detail: exe.chars().take(160).collect(),
            }],
            shared: false,
            service_bound: false,
            user_data: false,
            user_library: false,
            size_kb: None,
            size_capped: false,
            bucket: Some("registry".into()),
        });
    }
    false
}

/// MuiCache value names are case-insensitive in the registry; the suffix must
/// be compared the same way or a differently-cased value is silently missed.
fn friendly_app_name_exe(value_name: &str) -> Option<&str> {
    const SUFFIX: &str = ".FriendlyAppName";
    let split = value_name.len().checked_sub(SUFFIX.len())?;
    // `split` may land inside a multi-byte UTF-8 char in a hostile value name;
    // `get` fails closed instead of panicking.
    value_name
        .get(split..)
        .filter(|suffix| suffix.eq_ignore_ascii_case(SUFFIX))
        .map(|_| &value_name[..split])
}

/// True when a MuiCache value names a missing executable that belongs to this
/// app (path under the install root, or an exe stem matching a product slug).
fn muicache_matches(
    value_name: &str,
    slugs: &[String],
    install_low: &str,
    missing: impl Fn(&std::path::Path) -> bool,
) -> bool {
    let Some(exe) = friendly_app_name_exe(value_name) else {
        return false;
    };
    let install_low = install_low.trim_end_matches('\\');
    let exe_low = exe.to_lowercase();
    let path_hit = !install_low.is_empty()
        && (exe_low == install_low || exe_low.starts_with(&format!("{install_low}\\")));
    let name_hit = std::path::Path::new(exe)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .is_some_and(|stem| {
            slugs
                .iter()
                .any(|slug| super::name_variant_hit(&stem, slug))
        });
    // A hostile HKCU value name can carry a UNC path. Probing it from the
    // elevated analyzer would authenticate to SMB (NetNTLM leak), so only local
    // drive paths may reach the existence check.
    (path_hit || name_hit)
        && crate::fsutil::is_local_drive_path(exe)
        && missing(std::path::Path::new(exe))
}

pub(super) fn scan_scheduled_tasks(name_slugs: &[String], items: &mut Vec<CleanupItem>) {
    let root = format!(r"{}\Tree", crate::regops::TASK_CACHE_ROOT);
    for top in crate::regscan::list_subkeys(&root) {
        if crate::scan_task::cancelled() {
            break;
        }
        if top.eq_ignore_ascii_case("microsoft") {
            continue;
        }
        let key_path = format!("{root}\\{top}");
        if is_safe_to_delete_registry(&key_path).is_err() {
            continue;
        }
        // TaskCache\Tree key paths never contain file-system install
        // paths, and the action string lives in a binary blob under
        // TaskCache\Actions — install evidence here is the task NAME only.
        let strong = name_slugs
            .iter()
            .any(|n| n.len() >= 6 && super::name_boundary_hit(&top, n));
        if !strong || crate::regops::registered_cleanup_task(&key_path).is_none() {
            continue;
        }
        let score = 45;
        items.push(CleanupItem {
            path: key_path,
            kind: ItemKind::Registry,
            score,
            confidence: Confidence::Suspected,
            risk: RiskLevel::High,
            reason: format!("Scheduled task leftover: {top}"),
            evidence: vec![Evidence {
                code: "scheduled_task".into(),
                label: "Task name matches product (high risk, unselected)".into(),
                weight: score,
                detail: top,
            }],
            shared: false,
            service_bound: false,
            user_data: false,
            user_library: false,
            size_kb: None,
            size_capped: false,
            bucket: None,
        });
    }
}

/// Service/driver `ImagePath` is a VALUE under the service key — read it with
/// `read_string`, never as a subkey default (the subkey form always
/// opened nothing and silently killed the install-location channel).
fn service_image_string(svc_path: &str) -> String {
    // REG_EXPAND_SZ ImagePath must be expanded before install matching or
    // `%ProgramFiles%\Vendor\…` never hits the install root.
    crate::regops::expand_env_string(
        &crate::regscan::read_string(svc_path, "ImagePath").unwrap_or_default(),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn cancelled_service_marking_never_touches_the_remaining_candidates() {
        let mut items = vec![crate::scan_allow::test_item(r"C:\Fixture"); 120];
        let services = super::ProtectedRoots::collect([r"C:\Fixture\svc.exe"].into_iter());
        let id = crate::scan_task::begin().unwrap();
        let _ = crate::scan_task::run(id, || {
            assert!(crate::scan_task::cancel(id).unwrap());
            super::mark_service_bound_with(&mut items, &services);
        });
        assert!(items
            .iter()
            .all(|i| !i.service_bound && i.evidence.is_empty()));
        super::mark_service_bound_with(&mut items, &services);
        assert!(items.iter().all(|i| i.service_bound));
    }

    #[test]
    fn service_snapshot_is_not_published_after_cancellation() {
        super::invalidate_service_snapshot();
        let id = crate::scan_task::begin().unwrap();
        let snapshot = crate::scan_task::run(id, || {
            crate::scan_task::cancel(id).unwrap();
            super::service_snapshot()
        })
        .unwrap_or_else(|_| std::sync::Arc::new(Vec::new()));
        // The cancelled walk returned partial data but must not have seeded the
        // cache: the next analyze must still see the real service list.
        assert!(snapshot.is_empty());
        assert!(
            !super::service_snapshot().is_empty(),
            "a cancelled empty snapshot must not mask the real service list"
        );
        super::invalidate_service_snapshot();
    }

    #[test]
    fn cancelled_software_scan_skips_subsequent_registry_reads() {
        let id = crate::scan_task::begin().unwrap();
        let result = crate::scan_task::run(id, || {
            crate::scan_task::cancel(id).unwrap();
            let mut items = Vec::new();
            super::scan_software_keys_with(&["sample".into()], "Sample", &mut items, |_| {
                panic!("read after cancellation")
            });
            assert!(items.is_empty());
        });
        assert_eq!(result, Err("scan:cancelled".into()));
    }

    #[test]
    fn software_scan_uses_checked_existence_without_content_requirements() {
        let slugs = vec!["OwnedProductFixture".to_string()];
        for state in [Ok(true), Ok(false), Err("access denied".to_string())] {
            let mut items = Vec::new();
            super::scan_software_keys_with(&slugs, "OwnedProductFixture", &mut items, |_| {
                state.clone()
            });
            assert_eq!(items.len(), if state == Ok(true) { 3 } else { 0 });
        }
    }
    /// The scan used to match `SOFTWARE\Classes` subkeys with an unbounded
    /// substring, and the registry gate has no rule for that root — so a product
    /// slug that was a substring of a system key offered it for deletion.
    /// Deleting `HKLM\SOFTWARE\Classes\CLSID` or `\Interface` breaks COM and file
    /// associations machine-wide.
    #[test]
    fn system_classes_roots_are_never_leftovers() {
        // Every entry must actually be on the deny-list, matched the way the
        // scan matches it — case-insensitively, since registry names are.
        for root in [
            "CLSID",
            "Interface",
            "TypeLib",
            "Directory",
            "Folder",
            "Drive",
            "AllFilesystemObjects",
            "Applications",
            "MIME",
            "MEDIA",
            "Media",
            "media",
            "Network",
            "Record",
            "Unknown",
            "Local Settings",
            "SystemFileAssociations",
            "Component Categories",
            "InternetShortcut",
            "AppID",
            "Console",
            "*",
        ] {
            assert!(
                super::SYSTEM_CLASSES_ROOTS
                    .iter()
                    .any(|r| r.eq_ignore_ascii_case(root)),
                "{root} must be denied as a system Classes root"
            );
        }
        // A genuine vendor ProgID is not on the list, so it can still be found.
        for vendor in ["DemoApp.File", "DemoApp", "AcmeEditor.1"] {
            assert!(
                !super::SYSTEM_CLASSES_ROOTS
                    .iter()
                    .any(|r| r.eq_ignore_ascii_case(vendor)),
                "{vendor} must remain discoverable"
            );
        }
    }

    #[test]
    fn clsid_roots_do_not_duplicate_machine_views() {
        assert_eq!(
            super::clsid_roots("HKLM64"),
            [r"HKLM64\SOFTWARE\Classes\CLSID"]
        );
        assert_eq!(
            super::clsid_roots("HKLM32"),
            [r"HKLM32\SOFTWARE\Classes\CLSID"]
        );
        assert_eq!(super::clsid_roots("HKCU").len(), 2);
    }
    /// opt-in against the real registry (`cargo test -- --ignored`).
    /// A healthy machine has many services with non-empty ImagePath strings; the
    /// old read-as-subkey form returned empty for every single one.
    #[cfg(windows)]
    #[test]
    #[ignore = "environment-dependent: needs real service ImagePath values"]
    fn service_image_string_reads_real_image_paths() {
        let root = r"HKLM64\SYSTEM\CurrentControlSet\Services";
        let services = crate::regscan::list_subkeys(root);
        assert!(
            !services.is_empty(),
            "no services listed — registry read broken"
        );
        let mut non_empty = 0;
        for svc in &services {
            let image = super::service_image_string(&format!(r"{root}\{svc}"));
            if image.is_empty() {
                continue;
            }
            non_empty += 1;
            // Real ImagePath values look like paths or driver names, not junk.
            assert!(
                image.contains('\\') || image.contains(".sys") || image.contains(".exe"),
                "unexpected ImagePath shape for {svc}: {image:?}"
            );
        }
        assert!(
            non_empty >= 1,
            "expected at least one real ImagePath read, got {non_empty}"
        );
    }

    /// M4 (SOP §8-2): MuiCache entries are only offered when the executable is
    /// gone and the path/stem belongs to the app being analyzed.
    #[test]
    fn muicache_matches_only_missing_owned_executables() {
        let slugs = vec!["acmetool".to_string()];
        let missing = |_p: &std::path::Path| true;
        let present = |_p: &std::path::Path| false;
        assert!(super::muicache_matches(
            r"C:\Tools\AcmeTool.exe.FriendlyAppName",
            &slugs,
            "",
            missing
        ));
        assert!(super::muicache_matches(
            r"C:\Program Files\Acme\bin\launcher.exe.FriendlyAppName",
            &slugs,
            r"c:\program files\acme\",
            missing
        ));
        assert!(!super::muicache_matches(
            r"C:\Tools\AcmeTool.exe.FriendlyAppName",
            &slugs,
            "",
            present
        ));
        // A hostile HKCU value name must not make the elevated analyzer probe SMB.
        assert!(!super::muicache_matches(
            r"\\attacker\share\AcmeTool.exe.FriendlyAppName",
            &slugs,
            "",
            missing
        ));
        assert!(super::muicache_matches(
            r"C:\Tools\Acme-Tool.exe.FriendlyAppName",
            &["acme".to_string()],
            "",
            missing
        ));
        assert!(super::muicache_matches(
            r"C:\Tools\AcmeTool.exe.FRIENDLYAPPNAME",
            &slugs,
            "",
            missing
        ));
        // A multi-byte value name whose 16-byte tail starts inside a UTF-8
        // char must fail closed instead of panicking; it does not match the
        // FriendlyAppName suffix.
        let hostile = "aaaaaaaaaa中bbbbbbbbbbbbbbbb";
        assert!(super::friendly_app_name_exe(hostile).is_none());
        assert!(!super::muicache_matches(hostile, &slugs, "", missing));
        assert!(super::muicache_matches(
            r"C:\Tools\Acme.Tool.exe.FriendlyAppName",
            &["acme".to_string()],
            "",
            missing
        ));
        // Install-root matching is segment-boundary anchored.
        assert!(!super::muicache_matches(
            r"C:\Program Files\AcmeTool\launcher.exe.FriendlyAppName",
            &slugs,
            r"c:\program files\acme",
            missing
        ));
        assert!(!super::muicache_matches(
            r"C:\Tools\Other.exe.FriendlyAppName",
            &slugs,
            "",
            missing
        ));
        let values = vec![
            ("a.ApplicationCompany".to_string(), String::new()),
            ("b.ApplicationCompany".to_string(), String::new()),
        ];
        let mut items = Vec::new();
        assert!(super::scan_muicache_values(
            values.into_iter(),
            "K",
            &["acme".to_string()],
            "",
            |_| true,
            &mut items,
            1
        ));
        assert!(items.is_empty());
        assert!(!super::muicache_matches(
            r"C:\Tools\AcmeTool.exe.ApplicationCompany",
            &slugs,
            "",
            missing
        ));
    }

    /// M2 (SOP §2.3): a candidate directory hosting a registered service image
    /// is keep-class; matching is component-wise, so `C:\App` does not claim
    /// the sibling `C:\AppData`.
    #[test]
    fn service_bound_matching_is_component_wise() {
        use crate::scanner::{CleanupItem, Confidence, ItemKind, RiskLevel};
        let mk = |path: &str, kind: ItemKind| CleanupItem {
            path: path.into(),
            kind,
            score: 90,
            confidence: Confidence::Confirmed,
            risk: RiskLevel::Low,
            reason: "t".into(),
            evidence: vec![],
            shared: false,
            service_bound: false,
            user_data: false,
            user_library: false,
            size_kb: None,
            size_capped: false,
            bucket: None,
        };
        let mut items = vec![
            mk(r"C:\App", ItemKind::Dir),
            mk(r"C:\AppData", ItemKind::Dir),
            mk(r"C:\App\svc.exe", ItemKind::File),
        ];
        super::mark_service_bound_with(
            &mut items,
            &super::ProtectedRoots::collect([r"c:\app\svc.exe"].into_iter()),
        );
        assert!(
            items[0].service_bound,
            "the hosting directory must be bound"
        );
        assert!(
            !items[1].service_bound,
            "a prefix sibling must not be bound"
        );
        assert!(
            items[2].service_bound,
            "the service image itself must be bound"
        );
    }

    #[test]
    fn service_display_refreshes_file_identities_with_unchanged_settings() {
        let dir = crate::test_support::TempDir::new("service-refresh");
        let folder = dir.subdir("Service");
        let other = dir.subdir("Other");
        let image = folder.join("Helper.exe");
        let list = [super::ServiceSnapshot {
            name: "Example".into(),
            key_path: String::new(),
            image: format!("\"{}\" --run", image.display()),
            svc_type: Some(16),
        }];
        assert!(super::service_uses_directory(&folder, &list));
        assert!(!super::service_uses_directory(&other, &list));
        std::fs::write(&image, b"test").unwrap();
        assert!(super::service_uses_directory(&folder, &list));
        assert!(!super::service_uses_directory(&other, &list));
        super::invalidate_service_snapshot();
    }

    #[test]
    fn registered_service_alias_blocks_the_parent_only() {
        let dir = crate::test_support::TempDir::new("service-alias");
        let root = dir.subdir("Example Service App");
        let other = dir.subdir("Example Service App Plus");
        let image = root.join("Service Helper.exe");
        std::fs::write(&image, b"test").unwrap();
        let short =
            crate::fsutil::short_path_form(&image).unwrap_or_else(|| image.display().to_string());
        let alternate = dir
            .subdir("Origin")
            .join("..")
            .join("Example Service App")
            .join("Service Helper.exe");
        for spelling in [short, alternate.display().to_string()] {
            super::invalidate_service_snapshot();
            let list = [super::ServiceSnapshot {
                name: "Fixture".into(),
                key_path: String::new(),
                image: format!("\"{spelling}\" --run"),
                svc_type: Some(16),
            }];
            assert!(super::service_uses_directory(&root, &list), "{spelling}");
            assert!(!super::service_uses_directory(&other, &list));
        }
        super::invalidate_service_snapshot();
    }

    #[test]
    fn service_image_exe_strips_quotes_and_arguments() {
        assert_eq!(
            super::service_image_exe(r#""C:\Program Files\Vendor\svc.exe" -k arg"#),
            Some(std::path::PathBuf::from(r"C:\Program Files\Vendor\svc.exe"))
        );
        assert_eq!(
            super::service_image_exe(r"C:\Windows\system32\svchost.exe -k netsvcs"),
            Some(std::path::PathBuf::from(r"C:\Windows\system32\svchost.exe"))
        );
        assert_eq!(
            super::service_image_exe(r"C:\Program Files\Vendor\svc.exe -k arg"),
            Some(std::path::PathBuf::from(r"C:\Program Files\Vendor\svc.exe")),
            "unquoted ImagePath values with spaces must not truncate at Program"
        );
        let _lock = crate::test_support::EnvLock::new();
        let _var = crate::test_support::EnvVar::set("REMOVA_SVC_ROOT", r"C:\Program Files\Vendor");
        assert_eq!(
            super::service_image_exe(r"%REMOVA_SVC_ROOT%\svc.exe -k"),
            Some(std::path::PathBuf::from(r"C:\Program Files\Vendor\svc.exe"))
        );
        let _removed = crate::test_support::EnvVar::remove("REMOVA_SVC_ROOT");
        assert!(
            super::service_image_exe(r"%REMOVA_SVC_ROOT%\svc.exe").is_none(),
            "unresolved variables must fail closed"
        );
    }
}
