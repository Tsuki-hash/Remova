//! Resolve the product, account and consumer graph from raw registrations.
//! A shared editor profile may have a separate, build-specific compiled cache.
use super::*;
use crate::{safe_copy, sysops};
use std::io::Read;
use windows::Win32::UI::Shell::{FOLDERID_LocalAppData, FOLDERID_Profile, FOLDERID_RoamingAppData};

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Context {
    pub(super) roaming: PathBuf,
    pub(super) local: PathBuf,
    pub(super) sid: String,
    pub(super) elevated: bool,
}
impl Context {
    pub(super) fn current() -> Result<Self, String> {
        let sid = safe_copy::interactive_account().map_err(|_| READ)?;
        let profile = sysops::lookup_known_folder(&FOLDERID_Profile).ok_or(READ)?;
        let roaming = sysops::lookup_known_folder(&FOLDERID_RoamingAppData).ok_or(READ)?;
        let local = sysops::lookup_known_folder(&FOLDERID_LocalAppData).ok_or(READ)?;
        for base in [&roaming, &local] {
            if !base.starts_with(&profile) || base == &profile {
                return Err(READ.into());
            }
            fsutil::pin_local_scan_path(base).map_err(|_| READ)?;
        }
        Ok(Self {
            roaming,
            local,
            sid,
            elevated: sysops::is_elevated_for_gate(),
        })
    }
}

fn code_build(install: &Path) -> Result<String, String> {
    if fsutil::local_scan_exists(&install.join("data")).map_err(|_| READ)? {
        return Err("cache:shared".into());
    }
    let text = fsutil::read_local_scan_text_with_limit(
        &install.join("resources/app/product.json"),
        2 * 1024 * 1024,
    )
    .map_err(|_| READ)?;
    let product: serde_json::Value = serde_json::from_str(&text).map_err(|_| READ)?;
    let commit = product["commit"].as_str().ok_or(READ)?;
    if product["applicationName"] != "code"
        || commit.len() != 40
        || !commit.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(READ.into());
    }
    Ok(commit.to_ascii_lowercase())
}

fn chrome_profile(user: &Path, image: &Path, version: &str) -> Result<PathBuf, String> {
    let last = fsutil::read_local_scan_text_with_limit(&user.join("Last Version"), 256)
        .map_err(|_| READ)?;
    let mut bytes = vec![];
    fsutil::open_local_regular_file(&user.join("Last Browser"))
        .map_err(|_| READ)?
        .take(65537)
        .read_to_end(&mut bytes)
        .map_err(|_| READ)?;
    if bytes.len() > 65536 || bytes.len() % 2 != 0 {
        return Err(READ.into());
    }
    let wide = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| u16::from_le_bytes([p[0], p[1]]))
        .collect::<Vec<_>>();
    let last_browser = String::from_utf16(&wide).map_err(|_| READ)?;
    if last.trim() != version
        || !last_browser
            .trim_end_matches('\0')
            .eq_ignore_ascii_case(image.to_str().ok_or(READ)?)
    {
        return Err("cache:shared".into());
    }
    Ok(user.join("Default"))
}

type Id = (u64, [u8; 16]);
#[derive(PartialEq, Eq)]
pub(super) struct Proof {
    pub(super) rules: ignore::IgnoreList,
    pub(super) profile: PathBuf,
    pub(super) stamp: u64,
    markers: Vec<(PathBuf, Id)>,
    account_id: Id,
    user_id: Option<Id>,
    builds: Vec<(PathBuf, String)>,
    chrome_version: Option<String>,
    common: bool,
    same_build: bool,
}

fn file(path: &Path) -> Result<(Vec<fsutil::DirPin>, Id), String> {
    let (mut parents, pin) = fsutil::open_local_scan_leaf(path, 0x81, 1).map_err(|_| READ)?;
    let meta = fsutil::pin_metadata(&pin).map_err(|_| READ)?;
    if !meta.is_file()
        || fsutil::is_reparse_metadata(&meta)
        || pin.file_link_count().map_err(|_| READ)? != 1
    {
        return Err(READ.into());
    }
    let id = fsutil::object_identity(&pin).map_err(|_| READ)?;
    parents.push(pin);
    Ok((parents, id))
}

impl Proof {
    pub(super) fn read(
        app: &InstalledApp,
        ctx: &Context,
    ) -> Result<(Self, protection::Owners), String> {
        let code = crate::config_export::is_code(app);
        let chrome = app.name == "Google Chrome" && app.publisher == "Google LLC";
        if (!code && !chrome)
            || app.version.trim().is_empty()
            || !matches!(app.source.as_str(), "HKCU" | "HKLM64" | "HKLM32")
        {
            return Err("cache:unsupported".into());
        }
        if ctx.elevated && app.source == "HKCU" {
            return Err("cache:elevated".into());
        }
        let stamp = apps::registration_stamp(app).ok_or(STALE)?;
        let (rules, _) = inventory::visibility()?;
        ignore::require_visible_app(&rules, app).map_err(|_| STALE)?;
        let (rows, state) = apps::scan_install_registrations();
        if state.status != crate::scan_contract::ScanStatus::Complete
            || !state.failed_roots.is_empty()
            || rows
                .iter()
                .filter(|x| protection::same_registration(x, app))
                .count()
                != 1
        {
            return Err(READ.into());
        }
        let install = Path::new(app.install_location.trim_matches('"'));
        let exe = if code { "Code.exe" } else { "chrome.exe" };
        let image = install.join(exe);
        let mut paths = vec![image.clone()];
        let (profile, build, user_id) = if code {
            let profile = ctx.roaming.join("Code");
            let user_id =
                safe_copy::private_directory(&profile.join("User"), &ctx.sid).map_err(|_| READ)?;
            let profiles = profile.join("User/profiles");
            if fsutil::local_scan_exists(&profiles).map_err(|_| READ)?
                && !fsutil::read_local_entry_names(&profiles, 1)
                    .map_err(|_| READ)?
                    .is_empty()
            {
                return Err("cache:shared".into());
            }
            paths.push(install.join("resources/app/product.json"));
            (profile, Some(code_build(install)?), Some(user_id))
        } else {
            let user = ctx.local.join("Google/Chrome/User Data");
            let profile = chrome_profile(&user, &image, &app.version)?;
            paths.extend([
                user.join("Last Browser"),
                user.join("Last Version"),
                profile.join("Preferences"),
            ]);
            (profile, None, None)
        };
        let account_id = safe_copy::private_directory(&profile, &ctx.sid).map_err(|_| READ)?;
        let mut builds: Vec<_> = build
            .map(|id| (install.to_owned(), id))
            .into_iter()
            .collect();
        let mut common = false;
        let mut same_build = false;
        for other in rows.iter().filter(|r| {
            !protection::same_registration(r, app) && !inventory::duplicate_views(r, app)
        }) {
            if !inventory::may_share_profile(app, other, exe) {
                continue;
            }
            common = true;
            let other_root = Path::new(other.install_location.trim_matches('"'));
            if code && crate::config_export::is_code(other) && paths.len() < 16 {
                if let Ok(other_id) = code_build(other_root) {
                    if builds[0].1 != other_id {
                        paths.push(other_root.join("resources/app/product.json"));
                        builds.push((other_root.to_owned(), other_id));
                        continue;
                    }
                }
            }
            same_build = true;
        }
        let mut markers = vec![];
        for path in paths {
            let (_, id) = file(&path)?;
            markers.push((path, id));
        }
        if apps::registration_stamp(app) != Some(stamp) {
            return Err(STALE.into());
        }
        Ok((
            Self {
                rules,
                profile,
                stamp,
                markers,
                account_id,
                user_id,
                builds,
                chrome_version: chrome.then(|| app.version.clone()),
                common,
                same_build,
            },
            protection::Owners::from_rows(&rows, None, true),
        ))
    }
    pub(super) fn shared(&self, kind: &str) -> bool {
        if kind == "compiled" {
            self.same_build
        } else {
            self.common
        }
    }
    pub(super) fn candidates(&self) -> Vec<(&'static str, PathBuf)> {
        let mut roots = vec![
            ("web", self.profile.join("Cache/Cache_Data")),
            ("js", self.profile.join("Code Cache/js")),
        ];
        if let Some((_, build)) = self.builds.first() {
            roots.push(("compiled", self.profile.join("CachedData").join(build)))
        }
        roots
    }

    // Keep product/profile markers immutable until the last close. A new
    // registry consumer invalidates the watch, even with no file changes.
    pub(super) fn pin(&self) -> Result<Vec<fsutil::DirPin>, String> {
        let mut held = Vec::new();
        for (path, expected) in &self.markers {
            let (pins, id) = file(path)?;
            if &id != expected {
                return Err(STALE.into());
            }
            held.extend(pins);
        }
        // The ID survives an in-place rewrite. Read the ownership data again
        // only after *all* leaves and ancestor chains deny writes and renames.
        for (root, expected) in &self.builds {
            if code_build(root).as_ref() != Ok(expected) {
                return Err(STALE.into());
            }
        }
        if let Some(version) = &self.chrome_version {
            let user = self.profile.parent().ok_or(STALE)?;
            if chrome_profile(user, &self.markers[0].0, version)? != self.profile {
                return Err(STALE.into());
            }
        }
        Ok(held)
    }
    pub(super) fn hold_profile(&self, ctx: &Context) -> Result<HeldProfile, String> {
        let hold = |dir: &Path, expected: Id| {
            let held = safe_copy::PrivateDirectory::hold(dir, &ctx.sid, false)?;
            if fsutil::object_identity(&held.pin).ok() != Some(expected) {
                return Err(STALE.into());
            }
            Ok::<_, String>(held)
        };
        let profile = hold(&self.profile, self.account_id)?;
        let user = self
            .user_id
            .map(|id| hold(&self.profile.join("User"), id))
            .transpose()?;
        let installs = self
            .builds
            .iter()
            .map(|(root, _)| fsutil::pin_local_scan_path(root).map_err(|_| STALE))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(HeldProfile {
            profile,
            user,
            installs,
        })
    }
}

pub(super) struct HeldProfile {
    profile: safe_copy::PrivateDirectory,
    user: Option<safe_copy::PrivateDirectory>,
    installs: Vec<Vec<fsutil::DirPin>>,
}

impl HeldProfile {
    pub(super) fn current(&self, ctx: &Context) -> bool {
        if self.profile.check(&ctx.sid).is_err() {
            return false;
        }
        let Some(user) = self.user.as_ref() else {
            return self.installs.is_empty();
        };
        // Resolve mutable children afresh under the same pinned parents.
        // Only a definite absence (or an empty profiles folder) is safe.
        if user.check(&ctx.sid).is_err() {
            return false;
        }
        for chain in &self.installs {
            let Some(parent) = chain.last() else {
                return false;
            };
            match fsutil::open_local_child(parent, "data".as_ref()) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                _ => return false,
            }
        }
        match fsutil::open_local_child(&user.pin, "profiles".as_ref()) {
            Ok(folder) => fsutil::read_pinned_directory_entries(&folder, 1, || false)
                .is_ok_and(|(names, capped)| !capped && names.is_empty()),
            Err(error) => error.kind() == std::io::ErrorKind::NotFound,
        }
    }
}

pub(super) fn cache_member(kind: &str, path: &Path, file: bool) -> bool {
    if path.as_os_str().is_empty() {
        return !file;
    }
    let Some(name) = path.to_str() else {
        return false;
    };
    let hex = |s: &str, len| s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit());
    if kind == "compiled" {
        return file
            && name
                .strip_suffix(".jsc")
                .is_some_and(|n| hex(n, 16) || hex(n, 32) || hex(n, 40) || hex(n, 64));
    }
    if !file {
        return name == "index-dir";
    }
    matches!(
        name,
        "index" | "data_0" | "data_1" | "data_2" | "data_3" | r"index-dir\the-real-index"
    ) || name.strip_prefix("f_").is_some_and(|n| hex(n, 6))
        || name
            .split_once('_')
            .is_some_and(|(id, suffix)| hex(id, 16) && matches!(suffix, "0" | "1" | "s"))
}
