//! Cleanup / manage policy façade.
//! Single semantic gate for dry-run preview and real delete; manage/store/shared re-exported here.

use crate::apps::InstalledApp;
use crate::scanner::{CleanupItem, ItemKind};

/// Who launched cleanup — drives orphan vs installed-app association rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanupSource {
    Uninstall,
    Orphan,
    Monitor,
    Copilot,
    /// Installer packages / updater caches (进阶).
    Installer,
    /// Dev / game / browser tool caches (进阶).
    ToolCache,
}

impl CleanupSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            CleanupSource::Uninstall => "uninstall",
            CleanupSource::Orphan => "orphan",
            CleanupSource::Monitor => "monitor",
            CleanupSource::Copilot => "copilot",
            CleanupSource::Installer => "installer",
            CleanupSource::ToolCache => "toolcache",
        }
    }

    /// Sources that delete only paths from the latest server-side scan allow-list.
    pub fn is_scoped_scan(&self) -> bool {
        matches!(
            self,
            CleanupSource::Orphan
                | CleanupSource::Monitor
                | CleanupSource::Installer
                | CleanupSource::ToolCache
        )
    }

    pub(crate) fn specialty_scope(&self) -> Option<crate::scan_allow::AllowScope> {
        use crate::scan_allow::AllowScope;
        match self {
            Self::Monitor => Some(AllowScope::Monitor),
            Self::Installer => Some(AllowScope::Installer),
            Self::ToolCache => Some(AllowScope::ToolCache),
            _ => None,
        }
    }

    fn allow_ok(&self, item: &CleanupItem) -> bool {
        match self {
            CleanupSource::Orphan => crate::orphans::was_recent_orphan_item(item),
            _ => self
                .specialty_scope()
                .is_some_and(|scope| crate::scan_allow::scoped_item_was_reported(scope, item)),
        }
    }
}

/// Result of the shared leftover gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateDecision {
    Allow,
    /// Stable skip reason shown in dry-run / delete item details.
    Skip(&'static str),
}

impl GateDecision {
    pub fn is_allow(&self) -> bool {
        matches!(self, GateDecision::Allow)
    }

    pub fn message(&self) -> &'static str {
        match self {
            GateDecision::Allow => "",
            GateDecision::Skip(m) => m,
        }
    }
}

/// Expand `%VAR%` environment references in a PATH segment (gate-time only).
/// Delegates to the shared expander so the gate judges the SAME expanded
/// truth the scrub/restore path sees — a second, process-env-only expander
/// would disagree with it on machines where variables live in the registry
/// (service/SYSTEM or relocated-variable contexts).
fn expand_path_env(entry: &str) -> String {
    crate::regops::expand_env_string(entry)
}

/// Resolve an environment-variable ROOT through the shared expander.
/// `None` when the variable resolves nowhere (stays literal or empty).
fn env_root(var: &str) -> Option<String> {
    let v = expand_path_env(&format!("%{var}%"));
    if v.contains('%') {
        return None;
    }
    let root = v
        .replace('/', "\\")
        .to_lowercase()
        .trim_end_matches('\\')
        .to_string();
    if root.len() > 2 {
        Some(root)
    } else {
        None
    }
}

/// only a `%NAME%`-shaped remnant means "an env var we could not
/// expand". A literal `50% Off` directory is a real, scrubable PATH entry.
fn has_unexpanded_env_token(s: &str) -> bool {
    let mut i = 0;
    while i < s.len() {
        if !s[i..].starts_with('%') {
            i += s[i..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        let Some(rel_end) = s[i + 1..].find('%') else {
            return false;
        };
        let name = &s[i + 1..i + 1 + rel_end];
        if !name.is_empty()
            && name.len() <= 64
            && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            return true;
        }
        i += 1 + rel_end + 1;
    }
    false
}

/// PATH segments that must never be scrubbed (system PATH).
/// Public so write primitives can apply an intrinsic secondary gate.
pub fn is_dangerous_path_entry(entry: &str) -> bool {
    let expanded = expand_path_env(entry);
    let joined = expanded
        .trim()
        .trim_matches('"')
        .replace('/', "\\")
        .to_lowercase();
    // Win32 strips per-segment trailing dots/spaces — judge the resolved form
    // so `C:\Windows.` is not treated as a scrubbable PATH entry.
    let s = joined
        .split('\\')
        .map(|seg| seg.trim_end_matches(['.', ' ']))
        .collect::<Vec<_>>()
        .join("\\")
        .trim_end_matches('\\')
        .to_string();
    if s.is_empty() || s.len() <= 3 {
        return true;
    }
    // Drive root, relative junk, or unexpanded env
    let bytes = s.as_bytes();
    if bytes.len() < 3
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || bytes[2] != b'\\'
        || has_unexpanded_env_token(&s)
    {
        return true;
    }
    // Reject path traversal in PATH segments.
    if joined.split('\\').any(|seg| seg == ".." || seg == ".") {
        return true;
    }
    // 8.3 / extended-length shapes must not be judged by prefix matching —
    // `C:\PROGRA~1\WindowsApps` would otherwise slip past the
    // `c:\program files\windowsapps` danger root its long form is refused by.
    if crate::safety::is_abnormal_path_shape(&s) {
        return true;
    }
    let mut danger: Vec<String> = vec![
        r"c:\windows".into(),
        r"c:\windows\system32".into(),
        r"c:\windows\system32\wbem".into(),
        r"c:\windows\system32\windowspowershell\v1.0".into(),
        r"c:\windows\system32\openssh".into(),
        r"c:\program files\powershell".into(),
        r"c:\program files\powershell\7".into(),
        r"c:\program files (x86)\powershell".into(),
        r"c:\programdata\microsoft\windows\start menu\programs\startup".into(),
    ];
    // Env roots: only system PATH-shaped subtrees — not entire ProgramFiles/ProgramData.
    // Sourced through the SAME expander the entries use: in service/SYSTEM or
    // stripped-env contexts the process env may lack a variable the registry
    // defines, and divergent sources would leave those roots unprotected
    // exactly there.
    if let Some(root) = env_root("SystemRoot").or_else(|| env_root("windir")) {
        danger.push(root.clone());
        danger.push(format!(r"{root}\system32"));
        danger.push(format!(r"{root}\syswow64"));
        danger.push(format!(r"{root}\system32\wbem"));
        danger.push(format!(r"{root}\system32\windowspowershell\v1.0"));
        danger.push(format!(r"{root}\system32\openssh"));
    }
    if let Some(low) = env_root("ProgramFiles") {
        danger.push(format!(r"{low}\windowsapps"));
        danger.push(format!(r"{low}\powershell"));
        danger.push(format!(r"{low}\powershell\7"));
    }
    if let Some(low) = env_root("ProgramFiles(x86)") {
        danger.push(format!(r"{low}\windowsapps"));
        danger.push(format!(r"{low}\powershell"));
        danger.push(format!(r"{low}\powershell\7"));
    }
    danger
        .iter()
        .any(|d| s == *d || s.starts_with(&format!("{d}\\")))
}

/// Shared leftover gate for dry-run and full delete.
/// Order: server-side user_data/shared recompute → client flags → ignore → safety.
pub fn gate_cleanup_item(
    app: Option<&InstalledApp>,
    item: &CleanupItem,
    source: CleanupSource,
    ignore: &crate::ignore::IgnoreList,
) -> GateDecision {
    gate_item(app, item, source, ignore, false)
}

/// Only an adapter-verified installation and profile can supply this
/// association. There is no public cleanup-source string for this path.
pub(crate) fn gate_owned_cache(
    target: &crate::executor::app_cache::OwnedCache,
    ignore: &crate::ignore::IgnoreList,
) -> GateDecision {
    let (app, item) = target.parts();
    if item.kind != ItemKind::Dir
        || item.user_library
        || crate::safety::is_user_library_path(&item.path)
        || crate::shared::is_common_files_vendor_path(&item.path)
    {
        return GateDecision::Skip("protected cache location");
    }
    gate_item(Some(app), item, CleanupSource::Uninstall, ignore, true)
}
fn gate_item(
    app: Option<&InstalledApp>,
    item: &CleanupItem,
    source: CleanupSource,
    ignore: &crate::ignore::IgnoreList,
    bound_cache: bool,
) -> GateDecision {
    if source == CleanupSource::Orphan && !source.allow_ok(item) {
        return GateDecision::Skip("path not associated with app");
    }
    // Never trust client-only flags — recompute red lines server-side.
    if item.user_data {
        use crate::protection::tree::{PROTECTED, SHARED, UNKNOWN};
        match item.reason.as_str() {
            UNKNOWN => return GateDecision::Skip(UNKNOWN),
            SHARED => return GateDecision::Skip(SHARED),
            PROTECTED => return GateDecision::Skip(PROTECTED),
            _ => {}
        }
    }
    let (user_data, user_library) = crate::safety::user_path_flags(&item.path);
    if item.user_data || user_data {
        return GateDecision::Skip("user_data red line");
    }
    if crate::safety::looks_like_sync_conflict(&item.path) {
        return GateDecision::Skip("user_data red line");
    }
    // Library subpaths (Documents/<App>, …) may be cleaned only with a proven link to the
    // app (or in scoped scans: orphan/monitor/installer). Never free-standing leftovers.
    // Always enforce for non-scoped sources — a forged install_location must not unlock libraries.
    if user_library
        && !matches!(
            source,
            CleanupSource::Orphan
                | CleanupSource::Monitor
                | CleanupSource::Installer
                | CleanupSource::ToolCache
        )
        && (app.is_none() || !crate::association::path_associated_with_app(app.unwrap(), item))
    {
        return GateDecision::Skip("path not associated with app");
    }
    if item.service_bound {
        return GateDecision::Skip("service data directory");
    }
    // hard shared: client flag, name tokens, CF roots, Microsoft Shared, non-CF markers.
    // `is_hard_shared_item` matches name + path only, so the app name goes in the
    // name slot. Passing `item.reason` here fed the scan's free-text reason into
    // the token matcher, which permanently skipped every item whose reason
    // mentioned a shared runtime — inverting the WebView2/Electron cache
    // feature, since those items carry `"WebView2 / Electron cache folder"`.
    let app_name = app.map(|a| a.name.as_str()).unwrap_or("");
    if item.shared || crate::shared::is_hard_shared_item(app_name, &item.path, &item.reason) {
        return GateDecision::Skip("shared runtime");
    }
    if crate::ignore::should_skip_leftover_path(ignore, &item.path) {
        return GateDecision::Skip("ignored path");
    }

    match item.kind {
        ItemKind::Path => {
            // PATH scrub must not touch system segments.
            if is_dangerous_path_entry(&item.path) {
                return GateDecision::Skip("protected PATH entry");
            }
        }
        ItemKind::Registry => {
            if crate::safety::is_safe_to_delete_registry(&item.path).is_err() {
                return GateDecision::Skip("failed safety gate");
            }
        }
        ItemKind::File | ItemKind::Dir => {
            if !crate::safety::is_safe_fs_for_delete(std::path::Path::new(&item.path)) {
                return GateDecision::Skip("failed safety gate");
            }
        }
    }

    if let Some(app) = app {
        // client cleanup_source alone must not disable association.
        // scoped scans (orphan/monitor/installer/toolcache) must come from the
        // server-side scan allow-list. Forged empty InstalledApp + scoped source
        // must not delete arbitrary paths.
        let client_scoped = source.is_scoped_scan();
        if client_scoped {
            // A forged non-orphan app must not downgrade a scoped source to
            // name/install-root association. Scoped sources always have a
            // server-side allow-list, so it is the only acceptable proof.
            if !source.allow_ok(item) {
                return GateDecision::Skip("path not associated with app");
            }
            // Confirmed scan path/classification is the authorization proof;
            // client flags remain untrusted even for scoped orphan scans.
            // CF vendor paths still hard-skip (shared runtime).
            if matches!(item.kind, ItemKind::File | ItemKind::Dir)
                && crate::shared::is_common_files_vendor_path(&item.path)
            {
                return GateDecision::Skip("shared runtime");
            }
        } else if matches!(item.kind, ItemKind::File | ItemKind::Dir)
            && crate::shared::is_common_files_vendor_path(&item.path)
        {
            //CF vendor subpaths need vendor-segment association, not path substring.
            // Scoped scans never reach this branch; they were handled above.
            if !crate::association::cf_vendor_associated(app, &item.path) {
                return GateDecision::Skip("shared runtime");
            }
        } else if !bound_cache && !crate::association::path_associated_with_app(app, item) {
            // Registry/Path / non-CF FS also require association when app is known.
            return GateDecision::Skip("path not associated with app");
        }
    } else if matches!(item.kind, ItemKind::File | ItemKind::Dir)
        && crate::shared::is_common_files_vendor_path(&item.path)
    {
        // No app context — cannot prove vendor ownership.
        return GateDecision::Skip("shared runtime");
    } else if source.is_scoped_scan() {
        // Scoped scan without app: only paths from the last server-side scan.
        if !source.allow_ok(item) {
            return GateDecision::Skip("path not associated with app");
        }
    } else {
        // no app context and not a scoped allow-list flow — never default-allow FS deletes.
        if matches!(item.kind, ItemKind::File | ItemKind::Dir) {
            return GateDecision::Skip("path not associated with app");
        }
    }
    GateDecision::Allow
}

// --- Fa莽ade re-exports (single lookup for safety/manage/shared policy) ---

pub use crate::safety::{
    allow_manage_reg_write, allow_manage_service_write, critical_service_names, is_allowed_run_key,
    is_allowed_startup_approved_key, is_critical_service, is_safe_fs, is_safe_fs_for_delete,
    is_safe_to_delete_registry,
};
pub use crate::shared::{is_common_files_vendor_path, is_hard_shared_item, is_shared_item};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::{Confidence, RiskLevel};

    fn app(name: &str, loc: &str) -> InstalledApp {
        InstalledApp {
            name: name.into(),
            version: "1".into(),
            publisher: "Acme".into(),
            install_location: loc.into(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            source: "HKLM64".into(),
            registry_key: String::new(),
            estimated_size_kb: 0,
            install_date: String::new(),
            display_icon: String::new(),
        }
    }

    fn item(path: &str, kind: ItemKind) -> CleanupItem {
        CleanupItem {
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
        }
    }

    #[test]
    fn scoped_source_cannot_bypass_the_allow_list_with_a_forged_app() {
        let ignore = crate::ignore::IgnoreList::default();
        // A forged non-orphan app (machine source + install root) used to fall
        // back to name/root association and allow an arbitrary directory.
        let forged = app("Victim", r"D:\Data\Victim");
        let it = item(r"D:\Data\Victim", ItemKind::Dir);
        assert_eq!(
            gate_cleanup_item(Some(&forged), &it, CleanupSource::Orphan, &ignore),
            GateDecision::Skip("path not associated with app")
        );
        assert_eq!(
            gate_cleanup_item(Some(&forged), &it, CleanupSource::Monitor, &ignore),
            GateDecision::Skip("path not associated with app")
        );
    }

    #[test]
    fn service_bound_directories_are_refused() {
        let ignore = crate::ignore::IgnoreList::default();
        let mut it = item(r"C:\Program Files\Vendor\App", ItemKind::Dir);
        it.service_bound = true;
        assert_eq!(
            gate_cleanup_item(None, &it, CleanupSource::Uninstall, &ignore),
            GateDecision::Skip("service data directory")
        );
    }

    #[test]
    fn rejects_forged_user_data_and_shared_flags() {
        let ignore = crate::ignore::IgnoreList::default();
        // Client says user_data=false but path is a library root — must skip.
        let forged_root = item(r"C:\Users\a\Documents", ItemKind::Dir);
        assert_eq!(
            gate_cleanup_item(None, &forged_root, CleanupSource::Uninstall, &ignore),
            GateDecision::Skip("user_data red line")
        );
        // Library subpath without app context cannot prove association — skip too.
        let forged_ud = item(r"C:\Users\a\Documents\Important", ItemKind::Dir);
        assert_eq!(
            gate_cleanup_item(None, &forged_ud, CleanupSource::Uninstall, &ignore),
            GateDecision::Skip("path not associated with app")
        );
        // exact profile roots without trailing segment.
        for root in [
            r"C:\Users\a\Documents",
            r"C:\Users\a\Downloads",
            r"C:\Users\Public\Documents",
        ] {
            let it = item(root, ItemKind::Dir);
            assert!(
                !gate_cleanup_item(None, &it, CleanupSource::Uninstall, &ignore).is_allow(),
                "exact user_data root must skip: {root}"
            );
        }
        // exact Common Files root.
        for root in [
            r"C:\Program Files\Common Files",
            r"C:\Program Files (x86)\Common Files",
        ] {
            let it = item(root, ItemKind::Dir);
            assert!(
                !gate_cleanup_item(None, &it, CleanupSource::Uninstall, &ignore).is_allow(),
                "exact shared root must skip: {root}"
            );
        }
        //Microsoft Shared hard skip; CF vendor needs association.
        let ms = item(
            r"C:\Program Files\Common Files\Microsoft Shared\VxOps",
            ItemKind::Dir,
        );
        assert!(
            !gate_cleanup_item(None, &ms, CleanupSource::Uninstall, &ignore).is_allow(),
            "Microsoft Shared must skip"
        );
        let vendor = item(
            r"C:\Program Files\Common Files\Vendor\redist",
            ItemKind::Dir,
        );
        assert!(
            !gate_cleanup_item(None, &vendor, CleanupSource::Uninstall, &ignore).is_allow(),
            "CF vendor without app context must skip"
        );
        // Client says shared=false but path looks shared →must skip.
        let forged_sh = item(
            r"C:\Program Files\Common Files\Vendor\redist",
            ItemKind::Dir,
        );
        assert_eq!(
            gate_cleanup_item(None, &forged_sh, CleanupSource::Uninstall, &ignore),
            GateDecision::Skip("shared runtime")
        );
    }

    #[test]
    fn common_files_vendor_allows_only_with_association() {
        let ignore = crate::ignore::IgnoreList::default();
        let a = app("DemoApp", r"C:\Program Files\DemoApp");
        // Unassociated CF vendor →skip.
        let un = item(
            r"C:\Program Files\Common Files\OtherVendor\cache",
            ItemKind::Dir,
        );
        assert!(!gate_cleanup_item(Some(&a), &un, CleanupSource::Uninstall, &ignore).is_allow());
        // Associated via vendor **segment** equal to app name slug →allow.
        let assoc = item(
            r"C:\Program Files\Common Files\DemoApp\plugins",
            ItemKind::Dir,
        );
        assert!(
            gate_cleanup_item(Some(&a), &assoc, CleanupSource::Uninstall, &ignore).is_allow(),
            "associated CF vendor path should allow"
        );
        // Deeper segment merely *contains* name slug →must skip ().
        let loose = item(
            r"C:\Program Files\Common Files\Acme\demo_backup",
            ItemKind::Dir,
        );
        assert!(
            !gate_cleanup_item(Some(&a), &loose, CleanupSource::Uninstall, &ignore).is_allow(),
            "substring-only CF path must not allow"
        );
        // Orphan / Monitor never get CF vendor allow.
        let orphan_app = app("瀛ゅ効鎵弿", "");
        assert!(
            !gate_cleanup_item(Some(&orphan_app), &assoc, CleanupSource::Orphan, &ignore)
                .is_allow()
        );
        assert!(!gate_cleanup_item(Some(&a), &assoc, CleanupSource::Monitor, &ignore).is_allow());
        // Microsoft Shared still hard skip even with association-shaped path.
        let ms = item(
            r"C:\Program Files\Common Files\Microsoft Shared\DemoApp",
            ItemKind::Dir,
        );
        assert!(!gate_cleanup_item(Some(&a), &ms, CleanupSource::Uninstall, &ignore).is_allow());
        // item.shared=true still hard-skips CF vendor.
        let mut forged = assoc.clone();
        forged.shared = true;
        assert!(
            !gate_cleanup_item(Some(&a), &forged, CleanupSource::Uninstall, &ignore).is_allow()
        );
        // dry 鈮?full for CF vendor items (single gate).
        for it in [&un, &assoc, &loose] {
            let d = gate_cleanup_item(Some(&a), it, CleanupSource::Uninstall, &ignore);
            let f = gate_cleanup_item(Some(&a), it, CleanupSource::Uninstall, &ignore);
            assert_eq!(d, f, "dry/full mismatch {}", it.path);
        }
    }

    #[test]
    fn path_scrub_rejects_system_entries() {
        let ignore = crate::ignore::IgnoreList::default();
        // Always-dangerous PATH segments (env-independent).
        for p in [
            r"C:\Windows\System32",
            r"C:\Windows",
            r"c:\windows\system32\wbem\",
            "",
            r"C:",
            r"C:\Program Files\DemoApp\bin\..\..\..\Windows",
            r"C:Windows\System32",
            r"C:Vendor\bin",
            r"\Vendor\bin",
            r"C:\PROGRA~1\WindowsApps",
            r"C:\WINDOW~1\System32",
        ] {
            let it = item(p, ItemKind::Path);
            let d = gate_cleanup_item(None, &it, CleanupSource::Uninstall, &ignore);
            assert!(!d.is_allow(), "expected skip for PATH entry {p}");
        }
        // Env-expanded system subtrees (SystemRoot/ProgramFiles are set on CI Windows).
        if std::env::var("SystemRoot").is_ok() || std::env::var("windir").is_ok() {
            let it = item(r"%SystemRoot%\System32", ItemKind::Path);
            let d = gate_cleanup_item(None, &it, CleanupSource::Uninstall, &ignore);
            assert!(!d.is_allow(), "expected skip for %SystemRoot%\\System32");
        }
        // Always-allowed vendor PATH (literal; not under system trees).
        for p in [
            r"C:\Vendor\Tool\bin",
            r"C:\Program Files\DemoApp\bin",
            r"D:\Games\Tool\bin",
            // a literal percent is part of a real directory name, not an
            // unexpanded variable, and must remain scrubable/restorable.
            r"C:\Tools\50% Off\bin",
            r"D:\Games\100% Complete",
        ] {
            let it = item(p, ItemKind::Path);
            let d = gate_cleanup_item(None, &it, CleanupSource::Uninstall, &ignore);
            assert!(
                d.is_allow(),
                "expected allow for vendor PATH {p}, got {d:?}"
            );
        }
        // %ProgramFiles%\Vendor\* is allowed only when ProgramFiles expands, not a blanket deny.
        if let Ok(pf) = std::env::var("ProgramFiles") {
            if pf.trim().len() > 2 {
                let it = item(r"%ProgramFiles%\Vendor\Tool", ItemKind::Path);
                let d = gate_cleanup_item(None, &it, CleanupSource::Uninstall, &ignore);
                assert!(
                    d.is_allow(),
                    "expanded ProgramFiles vendor PATH should allow, got {d:?}"
                );
            }
        }
        let it = item(r"%ProgramFiles%\WindowsApps", ItemKind::Path);
        let d = gate_cleanup_item(None, &it, CleanupSource::Uninstall, &ignore);
        assert!(!d.is_allow(), "WindowsApps PATH must skip");
    }

    #[test]
    fn registry_path_ignore_forged_reason() {
        let ignore = crate::ignore::IgnoreList::default();
        let a = app("DemoApp", r"C:\Program Files\DemoApp");
        let mut it = item(r"D:\Unrelated\App\bin", ItemKind::Path);
        it.reason = format!("belongs to {}", a.install_location);
        assert!(
            !gate_cleanup_item(Some(&a), &it, CleanupSource::Uninstall, &ignore).is_allow(),
            "forged reason must not associate"
        );
        let trav = item(
            r"C:\Program Files\DemoApp\..\..\Windows\System32",
            ItemKind::File,
        );
        assert!(!gate_cleanup_item(Some(&a), &trav, CleanupSource::Uninstall, &ignore).is_allow());
    }

    #[test]
    fn registry_path_require_app_association() {
        let ignore = crate::ignore::IgnoreList::default();
        let a = app("DemoApp", r"C:\Program Files\DemoApp");
        // Unrelated PATH / registry with real app context →skip.
        let other_path = item(r"D:\TotallyOther\bin", ItemKind::Path);
        assert!(
            !gate_cleanup_item(Some(&a), &other_path, CleanupSource::Uninstall, &ignore).is_allow()
        );
        let other_reg = item(r"HKCU\Software\OtherVendor\Thing", ItemKind::Registry);
        assert!(
            !gate_cleanup_item(Some(&a), &other_reg, CleanupSource::Uninstall, &ignore).is_allow()
        );
        // Related PATH under install root →allow.
        let related = item(r"C:\Program Files\DemoApp\bin", ItemKind::Path);
        assert!(
            gate_cleanup_item(Some(&a), &related, CleanupSource::Uninstall, &ignore).is_allow()
        );
        // Vendor PATH under Program Files is not system-danger —still needs association when app known.
        let pf_vendor = item(r"C:\Program Files\UnrelatedVendor\bin", ItemKind::Path);
        assert!(
            !gate_cleanup_item(Some(&a), &pf_vendor, CleanupSource::Uninstall, &ignore).is_allow()
        );
        // orphan-shaped app + Orphan source + unscanned path must skip.
        let orphan_app = app("孤儿扫描", "");
        assert!(!gate_cleanup_item(
            Some(&orphan_app),
            &other_path,
            CleanupSource::Orphan,
            &ignore
        )
        .is_allow());
    }

    /// The two production entry points must agree on the same input. The old
    /// test called `gate_cleanup_item` twice, which only proved the function is
    /// deterministic — a missing gate in one caller would have stayed green.
    #[test]
    fn preview_and_full_entries_agree_on_the_same_items() {
        let _env = crate::test_support::EnvLock::new();
        let tmp = crate::test_support::TempDir::new("policy-entries");
        let a = app("DemoApp", r"C:\Program Files\DemoApp");
        let allowed = tmp.subdir("DemoApp");
        std::fs::write(allowed.join("payload.bin"), b"x").unwrap();
        let outside = tmp.subdir("Unrelated");
        std::fs::write(outside.join("other.bin"), b"x").unwrap();
        let items = vec![
            item(
                &allowed.join("payload.bin").to_string_lossy(),
                ItemKind::File,
            ),
            item(&outside.join("other.bin").to_string_lossy(), ItemKind::File),
        ];
        let preview = crate::executor::run_cleanup_dry_for_app(&a, &items);
        let full = crate::executor::run_full_cleanup(
            &a,
            &items,
            &crate::executor::FullCleanupOptions {
                batch_stamp: None,
                vendor_review: None,
                dry_run: true,
                skip_official_uninstall: true,
                backup_enabled: false,
                restore_point: false,
                cleanup_source: Some("uninstall".into()),
                scope_revision: None,
                uninstall_review: None,
            },
        );
        assert_eq!(
            preview.deleted_planned, full.deleted,
            "both count the same plan"
        );
        assert_eq!(preview.skipped, full.skipped);
        let preview_skips: Vec<&str> = preview
            .item_details
            .iter()
            .filter(|d| d.status == "skipped")
            .map(|d| d.path.as_str())
            .collect();
        let full_skips: Vec<&str> = full
            .item_details
            .iter()
            .filter(|d| d.status == "skipped")
            .map(|d| d.path.as_str())
            .collect();
        assert_eq!(
            preview_skips, full_skips,
            "both entries skip the same paths"
        );
    }

    #[test]
    fn dry_and_full_gate_decisions_match_same_items() {
        // T-N1: dry-run preview skip set must equal full-delete gate skip set.
        let ignore = crate::ignore::IgnoreList::default();
        let a = app("DemoApp", r"C:\Program Files\DemoApp");
        let items = vec![
            item(r"C:\Program Files\DemoApp\bin\x.exe", ItemKind::File),
            item(r"C:\Program Files\Unrelated\bin.exe", ItemKind::File),
            {
                let mut ud = item(r"C:\Users\a\Documents\Work", ItemKind::Dir);
                ud.user_data = false; // forged
                ud
            },
            item(r"C:\Windows\System32", ItemKind::Path),
            item(r"C:\Program Files\DemoApp\bin", ItemKind::Path),
        ];
        for it in &items {
            let dry = gate_cleanup_item(Some(&a), it, CleanupSource::Uninstall, &ignore);
            let full = gate_cleanup_item(Some(&a), it, CleanupSource::Uninstall, &ignore);
            assert_eq!(
                dry.is_allow(),
                full.is_allow(),
                "dry/full mismatch for {}",
                it.path
            );
        }
        assert!(
            gate_cleanup_item(Some(&a), &items[0], CleanupSource::Uninstall, &ignore).is_allow()
        );
        assert!(
            !gate_cleanup_item(Some(&a), &items[1], CleanupSource::Uninstall, &ignore).is_allow()
        );
        assert!(
            !gate_cleanup_item(Some(&a), &items[2], CleanupSource::Uninstall, &ignore).is_allow()
        );
        assert!(
            !gate_cleanup_item(Some(&a), &items[3], CleanupSource::Uninstall, &ignore).is_allow()
        );
        // Related PATH under install root ( association).
        assert!(
            gate_cleanup_item(Some(&a), &items[4], CleanupSource::Uninstall, &ignore).is_allow()
        );
    }

    #[test]
    fn user_data_and_shared_always_skip() {
        let ignore = crate::ignore::IgnoreList::default();
        let mut it = item(r"C:\Users\a\Documents\x", ItemKind::File);
        it.user_data = true;
        assert_eq!(
            gate_cleanup_item(None, &it, CleanupSource::Uninstall, &ignore),
            GateDecision::Skip("user_data red line")
        );
        let mut sh = item(r"C:\Program Files\Common Files\x", ItemKind::File);
        sh.shared = true;
        assert_eq!(
            gate_cleanup_item(None, &sh, CleanupSource::Uninstall, &ignore),
            GateDecision::Skip("shared runtime")
        );
    }

    #[test]
    fn dry_run_full_share_ar10_and_fs() {
        let ignore = crate::ignore::IgnoreList::default();
        let a = app("DemoApp", r"C:\Program Files\DemoApp");
        let ok = item(r"C:\Program Files\DemoApp\bin\x.exe", ItemKind::File);
        assert!(gate_cleanup_item(Some(&a), &ok, CleanupSource::Uninstall, &ignore).is_allow());
        let bad = item(r"C:\Program Files\Unrelated\bin.exe", ItemKind::File);
        assert_eq!(
            gate_cleanup_item(Some(&a), &bad, CleanupSource::Uninstall, &ignore),
            GateDecision::Skip("path not associated with app")
        );
        let orphan_app = app("瀛ゅ効鎵弿", "");
        let orphan_ok = item(r"C:\Program Files\SomeVendor\Tool", ItemKind::Dir);
        assert!(!gate_cleanup_item(
            Some(&orphan_app),
            &orphan_ok,
            CleanupSource::Orphan,
            &ignore
        )
        .is_allow());
        let orphan_win = item(r"C:\Windows", ItemKind::Dir);
        assert!(!gate_cleanup_item(
            Some(&orphan_app),
            &orphan_win,
            CleanupSource::Orphan,
            &ignore
        )
        .is_allow());
    }

    #[test]
    fn dry_and_full_gate_decisions_match() {
        // T-N1: dry-run and full delete must skip/allow the same items for the same input.
        let ignore = crate::ignore::IgnoreList::default();
        let a = app("DemoApp", r"C:\Program Files\DemoApp");
        let items = vec![
            item(r"C:\Program Files\DemoApp\bin\x.exe", ItemKind::File),
            item(r"C:\Users\a\Documents\Secret", ItemKind::Dir),
            item(r"C:\Windows\System32", ItemKind::Path),
            item(r"C:\Program Files\Common Files\X\y.dll", ItemKind::File),
            item(r"HKCU\Software\DemoApp\Config", ItemKind::Registry),
        ];
        for it in &items {
            let d = gate_cleanup_item(Some(&a), it, CleanupSource::Uninstall, &ignore);
            let f = gate_cleanup_item(Some(&a), it, CleanupSource::Uninstall, &ignore);
            assert_eq!(d, f, "dry/full gate mismatch for {}", it.path);
            assert_eq!(d.is_allow(), f.is_allow());
        }
        // Documents must skip even if flags say false.
        let docs = item(r"C:\Users\a\Documents\Secret", ItemKind::Dir);
        assert!(!gate_cleanup_item(Some(&a), &docs, CleanupSource::Uninstall, &ignore).is_allow());
        // PATH system entry must skip.
        let sys = item(r"C:\Windows\System32", ItemKind::Path);
        assert!(!gate_cleanup_item(Some(&a), &sys, CleanupSource::Uninstall, &ignore).is_allow());
        // Related install path allows.
        let ok = item(r"C:\Program Files\DemoApp\bin\x.exe", ItemKind::File);
        assert!(gate_cleanup_item(Some(&a), &ok, CleanupSource::Uninstall, &ignore).is_allow());
        // Related PATH under install root allows ( association).
        let ok_path = item(r"C:\Program Files\DemoApp\bin", ItemKind::Path);
        assert!(
            gate_cleanup_item(Some(&a), &ok_path, CleanupSource::Uninstall, &ignore).is_allow()
        );
        // Unrelated registry fails association.
        let bad_reg = item(r"HKCU\Software\UnrelatedApp\Config", ItemKind::Registry);
        assert!(
            !gate_cleanup_item(Some(&a), &bad_reg, CleanupSource::Uninstall, &ignore).is_allow()
        );
    }

    #[test]
    fn orphan_source_skips_ar10_slug_but_keeps_fs_gate() {
        let ignore = crate::ignore::IgnoreList::default();
        let orphan_app = app("瀛ゅ効鎵弿", "");
        let related = item(r"C:\Program Files\SomeVendor\Tool", ItemKind::Dir);
        assert!(
            !gate_cleanup_item(Some(&orphan_app), &related, CleanupSource::Orphan, &ignore)
                .is_allow()
        );
        let win = item(r"C:\Windows\System32\evil.dll", ItemKind::File);
        assert!(
            !gate_cleanup_item(Some(&orphan_app), &win, CleanupSource::Orphan, &ignore).is_allow()
        );
    }
    /// for installer/toolcache: forged empty app + scoped source + arbitrary path must skip.
    #[test]
    fn adversarial_forged_scoped_scan_requires_allow_list() {
        let empty = app("安装包与更新缓存", "");
        let p = r"C:\Users\a\Documents\secret.docx";
        let ok = item(p, ItemKind::File);
        let ignore = crate::ignore::IgnoreList::default();
        for src in [CleanupSource::Installer, CleanupSource::ToolCache] {
            assert!(
                !gate_cleanup_item(Some(&empty), &ok, src, &ignore).is_allow(),
                "forged scoped source {src:?} must skip {p}"
            );
        }
    }

    /// adversarial: forged empty InstalledApp + cleanup_source=orphan.
    #[test]
    fn adversarial_forged_orphan_app_cannot_delete_arbitrary_paths() {
        let ignore = crate::ignore::IgnoreList::default();
        // Shape-only orphan (empty install/uninstall strings) — classic IPC forgery.
        let forged = app("x", "");
        let paths = [
            (r"C:\Program Files\UnrelatedVendor\App", ItemKind::Dir),
            (r"D:\Games\Save", ItemKind::Dir),
            (r"C:\Users\a\Documents\work", ItemKind::Dir),
            (r"HKCU\Software\Unrelated\Key", ItemKind::Registry),
            (r"D:\Other\bin", ItemKind::Path),
            (
                r"C:\Program Files\Common Files\Vendor\redist",
                ItemKind::Dir,
            ),
        ];
        for (p, kind) in paths {
            let it = item(p, kind);
            for src in [CleanupSource::Orphan, CleanupSource::Monitor] {
                let d = gate_cleanup_item(Some(&forged), &it, src, &ignore);
                assert!(
                    !d.is_allow(),
                    "forged orphan must skip {p} via {src:?}, got {d:?}"
                );
            }
        }
        // Real apps still need association even under orphan source.
        let real = app("DemoApp", r"C:\Program Files\DemoApp");
        let un = item(r"C:\Program Files\Unrelated\bin.exe", ItemKind::File);
        assert!(
            !gate_cleanup_item(Some(&real), &un, CleanupSource::Orphan, &ignore).is_allow(),
            "orphan source must not disable association for real apps"
        );
    }

    /// The scan's free-text reason must not decide "shared runtime".
    /// `is_hard_shared_item` matches name + path only, so a WebView2/Electron
    /// cache item — whose reason literally names the runtime — used to be
    /// permanently skipped, inverting the feature: the folders holding hundreds
    /// of MB of cache could never be cleaned while the empty-looking ones could.
    #[test]
    fn reason_text_cannot_force_shared() {
        let _g = crate::scan_allow::test_lock();
        let ignore = crate::ignore::IgnoreList::default();
        let a = app("DemoApp", r"C:\Program Files\DemoApp");
        let mut webview = item(r"C:\Users\a\AppData\Local\DemoApp\EBWebView", ItemKind::Dir);
        webview.reason = "WebView2 / Electron cache folder".into();
        assert!(
            gate_cleanup_item(Some(&a), &webview, CleanupSource::Uninstall, &ignore).is_allow(),
            "a reason naming a shared runtime must not skip an associated app cache"
        );

        // The app's own name still counts, which is the intended channel.
        let mut named = item(r"C:\Program Files\Python\python.exe", ItemKind::File);
        named.reason = "Install location".into();
        let py = app("Python", r"C:\Program Files\Python");
        assert!(
            !gate_cleanup_item(Some(&py), &named, CleanupSource::Uninstall, &ignore).is_allow(),
            "an app actually named after a shared runtime must still skip"
        );
    }

    /// N-risk: installer / toolcache only delete paths from the latest server-side scan.
    #[test]
    fn installer_toolcache_require_allow_list() {
        let _g = crate::scan_allow::test_lock();
        let ignore = crate::ignore::IgnoreList::default();
        let orphanish = app("x", "");

        let listed = item(r"C:\Users\a\Downloads\app.msi", ItemKind::File);
        let updater = item(
            r"C:\Users\a\AppData\Local\perfectworldarena-updater",
            ItemKind::Dir,
        );
        crate::scan_allow::remember_for_test(
            crate::scan_allow::AllowScope::Installer,
            &[listed.clone(), updater.clone()],
        );
        let forged = item(r"C:\Users\a\Documents\save.dat", ItemKind::File);
        let sibling = item(r"C:\Users\a\AppData\Local\unscanned-updater", ItemKind::Dir);
        assert!(
            gate_cleanup_item(Some(&orphanish), &listed, CleanupSource::Installer, &ignore)
                .is_allow()
        );
        assert!(gate_cleanup_item(
            Some(&orphanish),
            &updater,
            CleanupSource::Installer,
            &ignore
        )
        .is_allow());
        assert!(
            !gate_cleanup_item(Some(&orphanish), &forged, CleanupSource::Installer, &ignore)
                .is_allow()
        );
        assert!(!gate_cleanup_item(
            Some(&orphanish),
            &sibling,
            CleanupSource::Installer,
            &ignore
        )
        .is_allow());
        assert!(!gate_cleanup_item(
            Some(&orphanish),
            &updater,
            CleanupSource::ToolCache,
            &ignore
        )
        .is_allow());

        let listed = item(r"C:\Users\a\AppData\Local\npm-cache\x", ItemKind::Dir);
        crate::scan_allow::remember_for_test(
            crate::scan_allow::AllowScope::ToolCache,
            std::slice::from_ref(&listed),
        );
        let forged = item(
            r"C:\Users\a\AppData\Roaming\Code\User\settings.json",
            ItemKind::File,
        );
        assert!(
            gate_cleanup_item(Some(&orphanish), &listed, CleanupSource::ToolCache, &ignore)
                .is_allow()
        );
        assert!(
            !gate_cleanup_item(Some(&orphanish), &forged, CleanupSource::ToolCache, &ignore)
                .is_allow()
        );
    }
}
