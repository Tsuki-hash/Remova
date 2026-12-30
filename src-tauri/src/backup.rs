//! File / registry backup before cleanup.

use crate::scanner::{CleanupItem, ItemKind};
#[cfg(windows)]
use crate::sysops::current_user_sid;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
mod published_files;
#[cfg(windows)]
pub(crate) use published_files::PublishedFiles;

pub(crate) const MAX_METADATA_BYTES: u64 = 64 * 1024 * 1024;

pub(crate) fn read_backup_metadata(
    path: &Path,
    too_large: &str,
    cancelled: impl Fn() -> bool,
) -> Result<(Vec<u8>, fs::File), String> {
    use std::io::Read;

    if cancelled() {
        return Err("backup metadata read cancelled".into());
    }
    #[cfg(windows)]
    let file = crate::fsutil::open_local_regular_file(path);
    #[cfg(not(windows))]
    let file = fs::File::open(path);
    let file = file.map_err(|err| err.to_string())?;
    let size = file.metadata().map_err(|err| err.to_string())?.len();
    if size > MAX_METADATA_BYTES {
        return Err(too_large.into());
    }
    let mut bytes = Vec::new();
    let mut reader = (&file).take(size + 1);
    let mut buffer = [0; 64 * 1024];
    loop {
        if cancelled() {
            return Err("backup metadata read cancelled".into());
        }
        let count = reader.read(&mut buffer).map_err(|err| err.to_string())?;
        if count == 0 {
            break;
        }
        if (bytes.len() + count) as u64 > size {
            return Err("backup metadata changed while reading".into());
        }
        bytes.extend_from_slice(&buffer[..count]);
    }
    if bytes.len() as u64 != size {
        return Err("backup metadata changed while reading".into());
    }
    Ok((bytes, file))
}

#[cfg(test)]
#[test]
fn backup_metadata_rejects_oversized_files_and_can_stop_during_a_read() {
    let fixture = crate::test_support::TempDir::new("backup-metadata");
    for name in ["path_map.json", "path.json"] {
        let file = fixture.join(name);
        fs::File::create(&file)
            .unwrap()
            .set_len(MAX_METADATA_BYTES + 1)
            .unwrap();
        assert_eq!(
            read_backup_metadata(&file, "oversized", || false).unwrap_err(),
            "oversized"
        );
        fs::write(&file, vec![b' '; 128 * 1024]).unwrap();
        let checks = std::cell::Cell::new(0);
        let result = read_backup_metadata(&file, "oversized", || {
            checks.set(checks.get() + 1);
            checks.get() > 2
        });
        assert_eq!(result.unwrap_err(), "backup metadata read cancelled");
        let (bytes, _) = read_backup_metadata(&file, "oversized", || false).unwrap();
        assert_eq!(bytes.len(), 128 * 1024);
    }
}

/// tmp + fsync + rename via the shared helper — a crash mid-write must not
/// leave a half map/seal, and the tmp is pid/nonce-unique across processes.
fn write_bytes_atomic(p: &Path, bytes: &[u8]) -> Result<(), String> {
    crate::fsutil::write_bytes_atomic(p, bytes).map_err(|e| e.to_string())
}

fn export_with_view(raw: &str, view: &str) -> Result<String, String> {
    let (header, body) = raw
        .split_once('\n')
        .ok_or("missing registry export header")?;
    if header.trim_end_matches('\r') != "Windows Registry Editor Version 5.00" {
        return Err("invalid registry export header".into());
    }
    Ok(format!(
        "{header}\n; Remova registry view: {view}\r\n{body}"
    ))
}

pub fn backup_root() -> PathBuf {
    // the override is compile-time test-only — a production
    // parent process must not relocate the backup root (the seal binding
    // assumes the default layout).
    #[cfg(test)]
    {
        if let Ok(v) = std::env::var("REMOVA_BACKUP_DIR") {
            if !v.trim().is_empty() {
                return PathBuf::from(v);
            }
        }
    }
    crate::path_seal::program_data()
        .join("Remova")
        .join("Backup")
}

/// Serializes tests that mutate process-wide `REMOVA_BACKUP_DIR` so parallel
/// suites cannot steal each other's backup root.
///
/// This used to be its own `static Mutex`, separate from the one `test_support`
/// hands out — a guard protects a variable only
/// if every writer takes the *same* lock. `backup.rs`, `restore.rs`,
/// `pipeline_smoke.rs` and `commands/backup_cmd.rs` all write `REMOVA_BACKUP_DIR`,
/// so once one took the shared lock while the others took this one the suites
/// raced (`session_list_distinguishes_missing_empty_and_read_failure` passed alone
/// and failed in the full run). One lock, one variable.
#[cfg(test)]
pub(crate) fn lock_backup_env() -> crate::test_support::EnvLock {
    crate::test_support::EnvLock::new()
}

#[cfg(test)]
pub(crate) fn apply_private_acl(path: &Path) -> std::io::Result<()> {
    let sid = current_user_sid_for_acl()?;
    apply_private_acl_with_sid(path, &sid)
}

#[cfg(windows)]
fn apply_private_acl_with_sid(path: &Path, sid: &str) -> std::io::Result<()> {
    use windows::core::PCWSTR;
    use windows::Win32::Security::{
        SetFileSecurityW, DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
    };
    let wide = crate::fsutil::wide_path_for_security(path);
    with_private_descriptor(sid, |descriptor| {
        let ok = unsafe {
            SetFileSecurityW(
                PCWSTR(wide.as_ptr()),
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                descriptor,
            )
        };
        if ok.as_bool() {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    })
}

#[cfg(windows)]
fn with_private_descriptor(
    sid: &str,
    operation: impl FnOnce(windows::Win32::Security::PSECURITY_DESCRIPTOR) -> std::io::Result<()>,
) -> std::io::Result<()> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
    use windows::Win32::Security::PSECURITY_DESCRIPTOR;
    let user_ace = format!("(A;OICI;FA;;;{sid})");
    let sddl = format!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA){user_ace}");
    let sddl_wide: Vec<u16> = sddl.encode_utf16().chain(Some(0)).collect();
    let mut sd = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl_wide.as_ptr()),
            1,
            &mut sd,
            None,
        )
    }
    .map_err(|e| std::io::Error::other(e.to_string()))?;
    let result = operation(sd);
    unsafe {
        let _ = LocalFree(HLOCAL(sd.0.cast()));
    }
    result
}

#[cfg(not(windows))]
fn apply_private_acl_with_sid(_path: &Path, _sid: &str) -> std::io::Result<()> {
    Ok(())
}

pub(crate) const SECURE_TREE_DEPTH: u8 = 64;
pub(crate) const SECURE_TREE_BUDGET: u32 = 1_000_000;

#[cfg(test)]
fn secure_tree(path: &Path, depth: u8, budget: &mut u32) -> std::io::Result<()> {
    let sid = current_user_sid_for_acl()?;
    secure_tree_with_sid(path, depth, budget, &sid)
}

fn secure_tree_with_sid(
    path: &Path,
    depth: u8,
    budget: &mut u32,
    sid: &str,
) -> std::io::Result<()> {
    if *budget == 0 {
        return Err(std::io::Error::other("backup ACL walk budget exhausted"));
    }
    if depth > SECURE_TREE_DEPTH {
        return Err(std::io::Error::other("backup ACL walk depth exceeded"));
    }
    *budget -= 1;
    let meta = std::fs::symlink_metadata(path)?;
    if crate::fsutil::is_reparse_point(path)
        || (!meta.is_dir() && crate::fsutil::has_multiple_links(path))
    {
        return Err(std::io::Error::other("backup staging entry is linked"));
    }
    apply_private_acl_with_sid(path, sid)?;
    if !meta.is_dir() {
        return Ok(());
    }
    for entry in std::fs::read_dir(path)? {
        secure_tree_with_sid(&entry?.path(), depth + 1, budget, sid)?;
    }
    Ok(())
}

fn current_user_sid_for_acl() -> std::io::Result<String> {
    #[cfg(windows)]
    {
        current_user_sid()
            .ok_or_else(|| std::io::Error::other("backup current user SID unavailable"))
    }
    #[cfg(not(windows))]
    {
        Ok(String::new())
    }
}

/// Apply the same private DACL to one file outside the backup tree (history).
/// Best-effort callers may log a failure, but a file created under a shared
/// ProgramData directory should not stay readable by every local account.
pub(crate) fn secure_private_path(path: &Path) -> std::io::Result<()> {
    let sid = current_user_sid_for_acl()?;
    apply_private_acl_with_sid(path, &sid)
}

#[cfg(windows)]
fn create_private_session_dir(path: &Path) -> std::io::Result<()> {
    use windows::core::PCWSTR;
    use windows::Win32::Security::SECURITY_ATTRIBUTES;
    use windows::Win32::Storage::FileSystem::CreateDirectoryW;

    let sid = current_user_sid_for_acl()?;
    let wide = crate::fsutil::wide_path_for_security(path);
    with_private_descriptor(&sid, |descriptor| {
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: false.into(),
        };
        unsafe { CreateDirectoryW(PCWSTR(wide.as_ptr()), Some(&attributes)) }
            .map_err(|error| std::io::Error::from_raw_os_error(error.code().0 & 0xffff))
    })
}

#[cfg(not(windows))]
fn create_private_session_dir(path: &Path) -> std::io::Result<()> {
    fs::create_dir(path)
}

pub fn create_session(app_name: &str) -> std::io::Result<PathBuf> {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    create_session_at(app_name, ts)
}

fn create_session_at(app_name: &str, ts: u64) -> std::io::Result<PathBuf> {
    // charset must match `is_session_name` (alnum + `-` `_` only).
    let safe: String = app_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(60)
        .collect();
    // Claim the session dir with create_dir — never exists-then-reuse (race).
    let root = backup_root();
    let _root_pins = crate::fsutil::create_dirs_pinned(&root)?;
    let mut claimed = None;
    for n in 0..100u32 {
        let dir = if n == 0 {
            root.join(format!("{ts}_{safe}"))
        } else {
            root.join(format!("{ts}_{safe}_{n}"))
        };
        match create_private_session_dir(&dir) {
            Ok(()) => {
                claimed = Some(dir);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 99 => continue,
            Err(e) => return Err(e),
        }
    }
    let dir = claimed.ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "session name exhausted under backup root",
        )
    })?;
    let _pins = crate::fsutil::create_dirs_pinned(&dir.join("files"))?;
    let _pins_reg = crate::fsutil::create_dirs_pinned(&dir.join("registry"))?;
    Ok(dir)
}

fn reg_view_flag(key_path: &str) -> &'static str {
    // An explicit Wow6432Node is a path component in the selected view.
    // Use the same view as the native reader and deleter.
    if key_path
        .split_once('\\')
        .is_some_and(|(alias, _)| alias.eq_ignore_ascii_case("HKLM32"))
    {
        "/reg:32"
    } else {
        "/reg:64"
    }
}

/// The `files/`-relative backup name for one fs item.
///
/// a 255-character file name plus the digest prefix exceeded the Windows
/// component limit and aborted the whole cleanup. The limit counts UTF-16 code
/// units, so the budget is spent in units (regression fix): the 16-hex digest plus `_`
/// leave 238 for the name, and the truncation always lands on a char boundary.
fn backup_rel_name(src: &Path, original: &str) -> String {
    let digest = format!("{:x}", crate::fsutil::fnv1a64(original));
    let lossy = src
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "item".into());
    let mut name = String::new();
    let mut units = 0usize;
    for ch in lossy.chars() {
        let ch_units = ch.len_utf16();
        if units + ch_units > 238 {
            break;
        }
        name.push(ch);
        units += ch_units;
    }
    format!("{digest}_{name}")
}

fn safe_name(path: &str) -> String {
    let base = path
        .replace(['\\', '/'], "__")
        .replace(':', "")
        .replace(['*', '?', '"', '<', '>', '|'], "_");
    let name: String = base.chars().take(180).collect();
    // `\`→`__` and `:` deletion are inherently lossy (a literal `C__A__B`
    // key folds the same), so every backup directory carries a digest
    // suffix — two distinct registry keys can never share one directory.
    format!(
        "{}_{}",
        name.trim_end_matches(['.', ' ']),
        crate::fsutil::fnv1a64(path)
    )
}

pub(crate) fn registry_restore_snapshot(path: &str, value: bool) -> String {
    let filename = if value { "value.reg" } else { "export.reg" };
    format!("registry/{}/{filename}", safe_name(path))
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct PathSnapshot {
    #[serde(default)]
    pub items: Vec<PathSnapshotItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) cleanup_plan: Option<crate::regops::BackedPathPlan>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PathSnapshotItem {
    pub entry: String,
    /// Scopes that contained the entry at backup time (User / Machine).
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub user_path: String,
    #[serde(default)]
    pub machine_path: String,
}

/// Capture both PATH values once for every entry in this cleanup operation.
fn backup_path_entries(items: &[CleanupItem], session: &Path) -> Result<(), String> {
    let entries: Vec<_> = items
        .iter()
        .filter(|item| matches!(item.kind, ItemKind::Path))
        .map(|item| item.path.trim())
        .collect();
    if entries.is_empty() {
        return Ok(());
    }
    if entries.iter().any(|entry| entry.is_empty()) {
        return Err(crate::error::backup_path_err("empty path entry").to_ipc());
    }
    let mut plan = crate::regops::BackedPathPlan::capture(&entries)
        .map_err(|e| crate::error::backup_path_err(e).to_ipc())?;
    plan.limit_to(items);
    let [user_path, machine_path] = plan.expanded_scopes();
    let meta_dir = session.join("files").join("_path");
    fs::create_dir_all(&meta_dir).map_err(|e| e.to_string())?;
    let mut seen = std::collections::HashSet::new();
    let mut snapshots = Vec::new();
    for entry in entries {
        if !seen.insert(entry.to_ascii_lowercase()) {
            continue;
        }
        let scopes = plan.entry_scopes(entry);
        if scopes.is_empty() {
            continue;
        }
        write_bytes_atomic(
            &meta_dir.join(format!("{}.txt", safe_name(entry))),
            entry.as_bytes(),
        )?;
        snapshots.push(PathSnapshotItem {
            entry: entry.into(),
            scopes,
            user_path: user_path.clone(),
            machine_path: machine_path.clone(),
        });
    }
    let snapshot = PathSnapshot {
        items: snapshots,
        cleanup_plan: Some(plan.for_backup()),
    };
    let bytes = serde_json::to_vec_pretty(&snapshot).map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_METADATA_BYTES {
        return Err("seal:path_snapshot_too_large".into());
    }
    write_bytes_atomic(&session.join("path.json"), &bytes)
}

pub fn backup_item(item: &CleanupItem, session: &Path) -> Result<(), String> {
    if matches!(item.kind, ItemKind::File | ItemKind::Dir) && !Path::new(&item.path).exists() {
        return Ok(());
    }
    let (_, fail, errors) = backup_items(std::slice::from_ref(item), session);
    if fail > 0 {
        return Err(errors.join("; "));
    }
    Ok(())
}

pub fn backup_items(items: &[CleanupItem], session: &Path) -> (u32, u32, Vec<String>) {
    backup_reviewed(
        items,
        session,
        None,
        None,
        &mut crate::protection::LiveOwnership::new(
            crate::protection::RemovalOwner::Registered(None),
            None,
        ),
        &|| Ok(()),
    )
}

pub(crate) fn backup_reviewed(
    items: &[CleanupItem],
    session: &Path,
    trees: Option<&crate::protection::Trees>,
    scan: Option<&crate::scan_allow::AppFileSnapshot>,
    live: &mut crate::protection::LiveOwnership<'_>,
    verify_scope: &dyn Fn() -> Result<(), String>,
) -> (u32, u32, Vec<String>) {
    match backup_batch(items, session, trees, scan, live, verify_scope) {
        Ok(result) => result,
        Err(e) => (0, items.len().max(1) as u32, vec![e]),
    }
}

/// Publish the verified private stage into the session. A same-volume rename
/// avoids rewriting every backed-up byte; a copy is the fallback for filesystems
/// or antivirus locks that refuse the move. Either way the seal is written only
/// after the complete tree is in place.
trait PublishIo {
    fn entries(
        &mut self,
        private: &Path,
    ) -> std::io::Result<Box<dyn Iterator<Item = std::io::Result<PathBuf>>>>;
    fn rename(&mut self, src: &Path, dest: &Path) -> std::io::Result<()>;
    fn copy(&mut self, src: &Path, dest: &Path) -> std::io::Result<()>;
}

struct NativePublishIo;
impl PublishIo for NativePublishIo {
    fn entries(
        &mut self,
        private: &Path,
    ) -> std::io::Result<Box<dyn Iterator<Item = std::io::Result<PathBuf>>>> {
        let entries = fs::read_dir(private)?
            .map(|entry| entry.map(|e| e.path()))
            .collect::<std::io::Result<Vec<_>>>()?;
        Ok(Box::new(entries.into_iter().map(Ok)))
    }
    fn rename(&mut self, src: &Path, dest: &Path) -> std::io::Result<()> {
        fs::rename(src, dest)
    }
    fn copy(&mut self, src: &Path, dest: &Path) -> std::io::Result<()> {
        let meta = fs::symlink_metadata(src)?;
        if meta.is_dir() {
            crate::fsutil::copy_dir(src, dest)
        } else {
            crate::fsutil::copy_file_no_reparse(src, dest).map(|_| ())
        }
    }
}

fn publish_stage(private: &Path, session: &Path) -> Result<(), String> {
    #[cfg(test)]
    return publication_tests::with_io(|io| publish_stage_with_io(private, session, io));
    #[cfg(not(test))]
    publish_stage_with_io(private, session, &mut NativePublishIo)
}

fn publish_stage_with_io(
    private: &Path,
    session: &Path,
    io: &mut dyn PublishIo,
) -> Result<(), String> {
    for sub in ["files", "registry"] {
        match fs::remove_dir(session.join(sub)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("backup publish destination: {e}")),
        }
    }
    let entries = io
        .entries(private)
        .map_err(|e| format!("backup publish enumeration: {e}"))?;
    let sid = current_user_sid_for_acl().map_err(|err| err.to_string())?;
    let mut budget = SECURE_TREE_BUDGET;
    for entry in entries {
        // ReadDir may fail after returning earlier entries. Never flatten it.
        let src = entry.map_err(|e| format!("backup publish enumeration: {e}"))?;
        // A same-volume rename retains the stage DACL. Set the intended
        // access while these objects are still in the private staging tree.
        secure_tree_with_sid(&src, 0, &mut budget, &sid)
            .map_err(|e| format!("backup ACL securing failed: {e}"))?;
        let dest = session.join(src.file_name().ok_or("backup publish entry name")?);
        if let Err(rename_error) = io.rename(&src, &dest) {
            io.copy(&src, &dest).map_err(|e| {
                format!("backup publish copy failed: {e} (rename failed: {rename_error})")
            })?;
        }
    }
    Ok(())
}

/// Transient publication receipt, not a new seal field or restore authorization.
/// Capture it before moving anything: a vanished stage must never become a new
/// empty inventory. Include directories and file bytes to catch omitted children,
/// truncation and a faulty fallback copy, not just missing top-level entries.
fn publication_inventory(
    root: &Path,
) -> Result<std::collections::BTreeMap<PathBuf, Option<String>>, String> {
    fn walk(
        root: &Path,
        path: &Path,
        depth: u8,
        left: &mut u32,
        out: &mut std::collections::BTreeMap<PathBuf, Option<String>>,
    ) -> Result<(), String> {
        if depth > SECURE_TREE_DEPTH || *left == 0 {
            return Err("backup publication inventory budget exceeded".into());
        }
        if crate::executor::cleanup_cancelled() {
            return Err("cleanup cancelled during backup".into());
        }
        *left -= 1;
        let pin = crate::fsutil::pin_target_readonly(path).map_err(|e| e.to_string())?;
        let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        let digest = if meta.is_dir() {
            pin.check_data_streams().map_err(|e| e.to_string())?;
            None
        } else if meta.is_file() {
            Some(crate::path_seal::publication_file_digest(path)?)
        } else {
            return Err("backup publication unsupported entry".into());
        };
        // The root itself has no relative name; both sides compare only the
        // published children, so recording an empty key here would never match.
        if path != root {
            out.insert(
                path.strip_prefix(root)
                    .map_err(|e| e.to_string())?
                    .to_path_buf(),
                digest,
            );
        }
        if meta.is_dir() {
            for entry in fs::read_dir(path).map_err(|e| e.to_string())? {
                walk(
                    root,
                    &entry.map_err(|e| e.to_string())?.path(),
                    depth + 1,
                    left,
                    out,
                )?;
            }
        }
        Ok(())
    }
    let mut out = std::collections::BTreeMap::new();
    let mut budget = SECURE_TREE_BUDGET;
    walk(root, root, 0, &mut budget, &mut out)?;
    Ok(out)
}

fn verify_publication(
    session: &Path,
    inventory: &std::collections::BTreeMap<PathBuf, Option<String>>,
    map: &std::collections::BTreeMap<String, String>,
    digests: &std::collections::BTreeMap<String, String>,
) -> Result<(), String> {
    // Compare the published tree with the receipt captured from the private
    // stage. Every entry the backup produced must be present with the same
    // bytes, and the published payload trees must not gain entries. Root-level
    // siblings the caller owns (a test seal store, for example) are not part of
    // the publication and are ignored.
    let published_inventory = publication_inventory(session)?;
    for (rel, digest) in inventory {
        if published_inventory.get(rel) != Some(digest) {
            return Err("backup publication inventory mismatch".into());
        }
    }
    let published_payload = published_inventory
        .keys()
        .filter(|rel| {
            rel.components().next().is_some_and(|component| {
                matches!(
                    component,
                    std::path::Component::Normal(name)
                        if name == "files" || name == "registry"
                )
            })
        })
        .filter(|rel| !inventory.contains_key(*rel))
        .count();
    if published_payload > 0 {
        return Err("backup publication inventory mismatch".into());
    }
    let published_map: std::collections::BTreeMap<String, String> = serde_json::from_slice(
        &fs::read(session.join("files/path_map.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    if &published_map != map || &crate::path_seal::collect_reg_digests(session)? != digests {
        return Err("backup publication snapshot mismatch".into());
    }
    for rel in map.keys() {
        if !inventory.contains_key(&PathBuf::from("files").join(rel)) {
            return Err("backup publication mapped payload missing".into());
        }
    }
    Ok(())
}

#[cfg(windows)]
fn validate_payload_capacity<'a>(keys: impl IntoIterator<Item = &'a str>) -> Result<(), String> {
    let mut counts = std::collections::BTreeMap::new();
    for key in keys {
        let root = key
            .strip_prefix("files/")
            .and_then(|relative| relative.split('/').next())
            .ok_or("backup payload path is invalid")?;
        let count = counts.entry(root).or_insert(0usize);
        *count += 1;
        if *count > crate::path_seal::MAX_PAYLOAD_NODES {
            return Err(format!(
                "backup payload exceeds the restore directory limit: {root}"
            ));
        }
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) fn publish_verified_stage(
    private: &Path,
    session: &Path,
    map: &std::collections::BTreeMap<String, String>,
    digests: &std::collections::BTreeMap<String, String>,
    before_seal: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    use crate::path_seal::{
        write_file_manifest, write_seal_with_manifest, FileManifest, FILE_MANIFEST_NAME,
    };

    // Preflight the actual imports named in the seal. In particular, a parent
    // export retained beside a value.reg is for manual recovery only.
    let mut registry_budget = crate::restore::RegistryRestoreBudget::default();
    for rel in digests.keys().filter(|key| key.starts_with("registry/")) {
        let bytes =
            registry_budget.read(rel, &private.join(rel), crate::executor::cleanup_cancelled)?;
        crate::restore::validated_registry_import(bytes).map_err(|err| {
            format!("registry backup cannot be automatically restored ({rel}): {err}")
        })?;
    }
    let json = serde_json::to_vec_pretty(map).map_err(|e| e.to_string())?;
    if json.len() as u64 > MAX_METADATA_BYTES {
        return Err("seal:path_map_too_large".into());
    }
    write_bytes_atomic(&private.join("files/path_map.json"), &json)?;
    let mut inventory = publication_inventory(private)?;
    let mut files = FileManifest::new();
    for (path, digest) in &inventory {
        if path.starts_with("files")
            && path != Path::new("files")
            && path != Path::new("files/path_map.json")
        {
            let key = path
                .to_str()
                .ok_or("backup file name is not valid Unicode")?;
            files.insert(key.replace('\\', "/"), digest.clone());
        }
    }
    validate_payload_capacity(files.keys().map(String::as_str))?;
    let manifest_digest = write_file_manifest(private, &files)?;
    crate::path_seal::check_manifest_seal_capacity(session, map, digests)?;
    drop(files);
    inventory.insert(
        PathBuf::from(FILE_MANIFEST_NAME),
        Some(manifest_digest.clone()),
    );

    // A partial public session is left unsealed, so callers keep their sources.
    publish_stage(private, session)?;
    before_seal(session)?;
    verify_publication(session, &inventory, map, digests)?;
    write_seal_with_manifest(session, map, digests, manifest_digest)
}

fn backup_batch(
    items: &[CleanupItem],
    session: &Path,
    trees: Option<&crate::protection::Trees>,
    scan: Option<&crate::scan_allow::AppFileSnapshot>,
    live: &mut crate::protection::LiveOwnership<'_>,
    verify_scope: &dyn Fn() -> Result<(), String>,
) -> Result<(u32, u32, Vec<String>), String> {
    if crate::executor::cleanup_cancelled() {
        return Err("cleanup cancelled during backup".into());
    }
    // One-shot sessions only. Never read and re-sign an existing public map/snapshot.
    if session.join("files/path_map.json").exists()
        || session.join("path.json").exists()
        || fs::read_dir(session.join("registry"))
            .into_iter()
            .flatten()
            .next()
            .is_some()
    {
        return Err("session snapshots pre-exist; refusing to merge".into());
    }
    #[cfg(windows)]
    let stage = crate::path_seal::backup_stage()?;
    #[cfg(windows)]
    let private = stage.path();
    #[cfg(not(windows))]
    let private: &Path = return Err("seal:windows_required".into());
    fs::create_dir_all(private.join("files")).map_err(|e| e.to_string())?;
    fs::create_dir_all(private.join("registry")).map_err(|e| e.to_string())?;
    let validate = || -> Result<(), String> {
        if let Some(trees) = trees {
            crate::protection::verify_all(trees)?;
            verify_scope()?;
        }
        Ok(())
    };
    validate()?;
    backup_path_entries(items, private)?;
    let mut map = std::collections::BTreeMap::new();
    let (mut ok, mut fail) = (0, 0);
    let mut errors = vec![];
    for item in items {
        let mut attempt = || -> Result<_, String> {
            if crate::executor::cleanup_cancelled() {
                return Err("cleanup cancelled during backup".into());
            }
            if let Some(scan) = scan {
                scan.check_registry(std::slice::from_ref(item))?;
            }
            Ok(backup_item_with_map(item, private, &mut map, trees, live))
        };
        // Preserve independent failures even when a later item is stopped.
        // Additional errors are useful, but can never make this stage publishable.
        let result = if errors.is_empty() {
            attempt()?
        } else {
            match crate::executor::observe_cancellation(attempt) {
                (_, true) => break,
                (Err(error), false) => {
                    errors.push(error);
                    break;
                }
                (Ok(result), false) => result,
            }
        };
        match result {
            Ok(()) => ok += 1,
            Err(e) => {
                fail += 1;
                errors.push(format!("{}: {e}", item.path));
            }
        }
    }
    // All inputs are produced in the privileged private stage, never re-read
    // from the user-writable session. Capture digests before publishing.
    if fail > 0 {
        // Partial batches must not publish: half-written registry exports or
        // missing files would be sealed and later restored as if complete.
        return Err(format!(
            "backup incomplete ({fail} failed); session not published: {}",
            errors.join("; ")
        ));
    }
    #[cfg(windows)]
    stage.verify_snapshots()?;
    let digests = crate::path_seal::collect_reg_digests(private)?;
    #[cfg(windows)]
    validate()?;
    publish_verified_stage(private, session, &map, &digests, |_| validate())?;
    Ok((ok, fail, errors))
}

fn backup_item_with_map(
    item: &CleanupItem,
    session: &Path,
    path_map: &mut std::collections::BTreeMap<String, String>,
    trees: Option<&crate::protection::Trees>,
    live: &mut crate::protection::LiveOwnership<'_>,
) -> Result<(), String> {
    #[cfg(test)]
    crate::test_support::io_failure::check("backup item").map_err(|e| e.to_string())?;
    match item.kind {
        ItemKind::Path => Ok(()), // staged together before any per-item backup
        ItemKind::Registry => {
            if crate::regops::is_task_cache_tree_item(&item.path) {
                return Err(crate::error::backup_reg_err(
                    "scheduled tasks cannot be backed up for automatic restore; leave this task unselected",
                ).to_ipc());
            }
            // Run/RunOnce values (`key|ValueName`): export the parent key so restore can recreate the value.
            let value = if item.path.contains('|') {
                Some(crate::regops::split_value_path(&item.path).ok_or_else(|| {
                    crate::error::backup_value_reg_err("invalid registry value path").to_ipc()
                })?)
            } else {
                None
            };
            let export_path = value.map_or(item.path.as_str(), |(parent, _)| parent);
            let dest = session.join(registry_restore_snapshot(&item.path, false));
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let (alias, rest) = export_path
                .split_once('\\')
                .ok_or_else(|| crate::error::backup_reg_err("bad key").to_ipc())?;
            let hive = match alias.to_uppercase().as_str() {
                "HKLM64" | "HKLM32" | "HKLM" => "HKLM",
                "HKCU" => "HKCU",
                _ => {
                    return Err(
                        crate::error::backup_reg_err(format!("unsupported hive {alias}")).to_ipc(),
                    )
                }
            };
            let mut cmd = Command::new(crate::regops::sys_tool("reg.exe"));
            cmd.args([
                "export",
                &format!("{hive}\\{rest}"),
                &dest.to_string_lossy(),
                "/y",
                reg_view_flag(export_path),
            ]);
            crate::regops::hide_console(&mut cmd);
            // `reg export` runs while the cleanup lock is held. Without a
            // deadline a stuck registry IO would keep every later cleanup,
            // restore and migration waiting on that same lock.
            match crate::bounded_cmd::run_bounded(
                cmd,
                crate::bounded_cmd::REG_TOOL_TIMEOUT,
                crate::bounded_cmd::PROBE_OUTPUT_CAP,
            ) {
                crate::bounded_cmd::BoundedOutput::Finished { success: true, .. } => {}
                crate::bounded_cmd::BoundedOutput::Finished { .. } => {
                    return Err(crate::error::backup_reg_err(format!(
                        "reg export failed for {}",
                        item.path
                    ))
                    .to_ipc())
                }
                crate::bounded_cmd::BoundedOutput::TimedOut => {
                    return Err(crate::error::backup_reg_err(format!(
                        "reg export timed out for {}",
                        item.path
                    ))
                    .to_ipc())
                }
                crate::bounded_cmd::BoundedOutput::Failed(e) => {
                    return Err(crate::error::backup_reg_err(format!(
                        "reg export failed for {}: {e}",
                        item.path
                    ))
                    .to_ipc())
                }
            }
            // The view belongs inside the authenticated export bytes; an
            // unsigned sidecar could redirect a sealed backup to another hive view.
            if value.is_none() {
                let size = fs::metadata(&dest).map_err(|err| err.to_string())?.len();
                crate::restore::RegistryRestoreBudget::default().add(&item.path, size)?;
            }
            let raw = crate::restore::decode_reg_text(fs::read(&dest).map_err(|e| e.to_string())?)?;
            let text =
                export_with_view(&raw, reg_view_flag(export_path).trim_start_matches("/reg:"))?;
            write_bytes_atomic(&dest, &crate::restore::encode_reg_text(&text))?;
            // Record the specific value name for Run items so restore knows what was targeted.
            if let Some((key, vname)) = value {
                let value_file = session.join(registry_restore_snapshot(&item.path, true));
                let dir = value_file
                    .parent()
                    .ok_or("registry backup directory missing")?;
                let meta = dir.join("value.txt");
                write_bytes_atomic(&meta, item.path.as_bytes())
                    .map_err(|e| crate::error::backup_reg_err(e.to_string()).to_ipc())?;
                // value.reg must succeed so restore can be single-value (not whole key).
                match crate::regops::export_reg_value(key, vname, &value_file) {
                    Ok(true) => {}
                    Ok(false) => {
                        return Err(crate::error::backup_value_reg_err(format!(
                            "value.reg export missing for {}",
                            item.path
                        ))
                        .to_ipc());
                    }
                    Err(e) => {
                        return Err(crate::error::backup_value_reg_err(format!(
                            "value.reg export failed: {e}"
                        ))
                        .to_ipc())
                    }
                }
            }
            Ok(())
        }
        ItemKind::File | ItemKind::Dir => {
            let src = Path::new(&item.path);
            let metadata = match fs::symlink_metadata(src) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(error) => return Err(error.to_string()),
            };
            // never copy through junction/mount reparse (backup exfil / restore write-through).
            if crate::fsutil::is_reparse_metadata(&metadata) {
                return Ok(());
            }
            let rel = backup_rel_name(src, &item.path);
            let dest = session.join("files").join(&rel);
            if let Some(trees) = trees {
                let expected = trees
                    .get(&item.path)
                    .ok_or(crate::protection::tree::UNKNOWN)?;
                let mut verify = live.for_tree(&item.path);
                let mut refusal = None;
                crate::fsutil::PinnedLocalDeleteTree::copy_reviewed(src, &dest, expected, || {
                    verify().map_err(|reason| {
                        refusal = Some(reason);
                        std::io::Error::other(reason)
                    })
                })
                .map_err(|error| {
                    // Retain the policy's controlled reason without returning
                    // arbitrary operating-system diagnostics or member names.
                    if let Some(reason) = refusal {
                        reason
                    } else if error.to_string().contains("named data streams") {
                        "named data streams cannot be backed up or restored"
                    } else {
                        crate::protection::tree::CHANGED
                    }
                })?;
            } else if metadata.is_dir() {
                // copy_dir pins each level (including this root) with a
                // non-following handle. A second outer pin that requests
                // DELETE without FILE_SHARE_DELETE conflicts with that open
                // (ERROR_SHARING_VIOLATION) — do not double-pin.
                copy_dir(src, &dest).map_err(|e| e.to_string())?;
            } else {
                if let Some(p) = dest.parent() {
                    fs::create_dir_all(p).map_err(|e| e.to_string())?;
                }
                crate::fsutil::copy_file_no_reparse(src, &dest).map_err(|e| e.to_string())?;
            }
            path_map.insert(rel, item.path.clone());
            Ok(())
        }
    }
}

fn copy_dir(src: &Path, dest: &Path) -> std::io::Result<()> {
    crate::fsutil::copy_dir(src, dest)
}

#[cfg(test)]
mod publication_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::{Confidence, RiskLevel};

    /// the truncated name must survive the real backup path, including the
    /// atomic temp file. A 238-unit ASCII name (rel = 255 units) and a
    /// 115-emoji name both used to fail at the temp component.
    #[test]
    fn long_names_backup_end_to_end() {
        use crate::scanner::ItemKind;
        for (label, name) in [
            ("ascii238", "a".repeat(238)),
            ("emoji115", "\u{1F980}".repeat(115)),
        ] {
            let root = crate::test_support::TempDir::new(&format!("bk_long_{label}"));
            let src = root.join(&name);
            std::fs::write(&src, b"payload").unwrap();
            let _store = crate::path_seal::TestStore::new(root.join("seals"));
            let session = root.join("sess");
            std::fs::create_dir_all(session.join("files")).unwrap();
            let item = CleanupItem {
                path: src.to_string_lossy().into_owned(),
                kind: ItemKind::File,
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
            backup_item(&item, &session).unwrap_or_else(|e| panic!("{label} must back up: {e}"));
            let files: Vec<_> = std::fs::read_dir(session.join("files"))
                .unwrap()
                .filter_map(|e| e.ok())
                .filter(|e| e.file_name() != "path_map.json")
                .collect();
            assert_eq!(files.len(), 1, "{label}");
            assert!(
                files[0]
                    .file_name()
                    .to_string_lossy()
                    .encode_utf16()
                    .count()
                    <= 255,
                "{label}: backup component must fit the limit"
            );
        }
    }

    /// regression fix: the component limit counts UTF-16 units. 130 astral chars are
    /// 260 units — a `chars().take(180)` budget kept them all and pushed the
    /// digest-prefixed name past 255, aborting the whole cleanup again.
    #[test]
    fn backup_name_budget_is_spent_in_utf16_units() {
        let astral = "\u{1F980}".repeat(130);
        let rel = backup_rel_name(Path::new(&format!(r"C:\t\{astral}")), r"C:\t\name");
        assert!(
            rel.encode_utf16().count() <= 255,
            "rel must fit the component limit, got {} units",
            rel.encode_utf16().count()
        );
        // The truncation is why it fits: the name itself stopped at 238 units.
        assert_eq!(rel.encode_utf16().count(), 17 + 238);
        // A plain ASCII name fits without truncation.
        let plain = backup_rel_name(Path::new(r"C:\t\setup.exe"), r"C:\t\setup.exe");
        assert_eq!(
            plain,
            format!("{:x}_setup.exe", crate::fsutil::fnv1a64(r"C:\t\setup.exe"))
        );
    }

    #[test]
    #[cfg(windows)]
    fn view_annotation_keeps_native_import_header_valid() {
        // No keys or values: native format acceptance without registry writes.
        let raw = "Windows Registry Editor Version 5.00\r\n\r\n";
        let path = std::env::temp_dir().join(format!(
            "remova-header-{}.reg",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let text = export_with_view(raw, "32").unwrap();
        assert_eq!(
            text.lines().next(),
            Some("Windows Registry Editor Version 5.00")
        );
        let bytes: Vec<u8> = std::iter::once(0xfeffu16)
            .chain(text.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        fs::write(&path, bytes).unwrap();
        let result = Command::new(crate::regops::sys_tool("reg.exe"))
            .args(["import", path.to_str().unwrap(), "/reg:32"])
            .output();
        fs::remove_file(&path).unwrap();
        assert!(result.unwrap().status.success());
        assert!(export_with_view("; comment\nWindows Registry Editor Version 5.00", "32").is_err());
    }

    #[test]
    fn private_stage_backup_file_and_path_roundtrip_refuses_existing_snapshots() {
        let root = std::env::temp_dir().join(format!("remova_v2_backup_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let _store = crate::path_seal::TestStore::new(root.join("seals"));
        let _path_lock = crate::regops::path_mock::lock_mock();
        crate::regops::path_mock::install(r"C:\Vendor\Tool;C:\Other", r"C:\Windows");
        let source = root.join("source/file.txt");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, b"backup bytes").unwrap();
        let session = root.join("1700000000_batch");
        fs::create_dir_all(session.join("files")).unwrap();
        fs::create_dir_all(session.join("registry")).unwrap();
        let mut item = CleanupItem {
            path: source.to_string_lossy().into_owned(),
            kind: ItemKind::File,
            score: 90,
            confidence: Confidence::Confirmed,
            risk: RiskLevel::Low,
            reason: "test".into(),
            evidence: vec![],
            shared: false,
            service_bound: false,
            user_data: false,
            user_library: false,
            size_kb: None,
            size_capped: false,
            bucket: None,
        };
        let file_item = item.clone();
        item.kind = ItemKind::Path;
        item.path = r"C:\Vendor\Tool".into();
        crate::regops::path_mock::set_fail_scope_read(Some("Machine"));
        let (ok, fail, errors) = backup_items(std::slice::from_ref(&item), &session);
        assert_eq!((ok, fail), (0, 1), "{errors:?}");
        assert!(!session.join("path.json").exists());
        assert!(crate::path_seal::verified_seal(&session).is_err());
        assert!(crate::regops::path_mock::get("User").contains(r"C:\Vendor\Tool"));
        crate::regops::path_mock::set_fail_scope_read(None);
        let (ok, fail, errors) = backup_items(&[file_item.clone(), item], &session);
        assert_eq!((ok, fail), (2, 0), "{errors:?}");
        let seal = crate::path_seal::verified_seal(&session).unwrap();
        assert!(seal.reg_digests.contains_key("path.json"));
        assert!(!fs::read_dir(root.join("seals"))
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("stage_")));
        fs::remove_file(&source).unwrap();
        // Exercise the actual committed write. An external change producing
        // the same PATH string is deliberately not a restore receipt.
        let snapshot: PathSnapshot =
            serde_json::from_slice(&fs::read(session.join("path.json")).unwrap()).unwrap();
        let result = snapshot
            .cleanup_plan
            .unwrap()
            .bind(&seal, true)
            .unwrap()
            .scrub();
        assert!(result[r"C:\Vendor\Tool"].removed);
        assert_eq!(crate::regops::path_mock::get("User"), r"C:\Other");
        crate::restore::restore_session(&session).unwrap();
        assert_eq!(fs::read(&source).unwrap(), b"backup bytes");
        assert!(crate::regops::path_mock::get("User").contains(r"C:\Vendor\Tool"));
        let before = fs::read(session.join("files/path_map.json")).unwrap();
        let (ok, fail, _) = backup_items(&[file_item], &session);
        assert_eq!((ok, fail), (0, 1));
        assert_eq!(
            before,
            fs::read(session.join("files/path_map.json")).unwrap()
        );
        crate::regops::path_mock::clear();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reg_view_flags() {
        assert_eq!(reg_view_flag(r"HKLM32\SOFTWARE\Foo"), "/reg:32");
        assert_eq!(reg_view_flag(r"HKLM\SOFTWARE\WOW6432Node\Foo"), "/reg:64");
        assert_eq!(reg_view_flag(r"HKCU\SOFTWARE\Foo"), "/reg:64");
    }

    #[test]
    fn safe_name_stable() {
        // Digest-suffixed form is deterministic for the same input.
        assert_eq!(
            safe_name(r"HKCU\SOFTWARE\A"),
            format!(
                "HKCU__SOFTWARE__A_{}",
                crate::fsutil::fnv1a64(r"HKCU\SOFTWARE\A")
            )
        );
        assert_eq!(safe_name(r"HKCU\SOFTWARE\A"), safe_name(r"HKCU\SOFTWARE\A"));
    }

    #[test]
    fn safe_name_disambiguates_lossy_folds() {
        // The `\`→`__` and `:` folds must not collide with literal keys.
        let folded = safe_name(r"HKCU\SOFTWARE\A B");
        let literal = safe_name(r"HKCU\SOFTWARE\A__B");
        assert_ne!(
            folded, literal,
            "space fold must not collide with literal __"
        );
        let colon_folded = safe_name(r"C:\Tools");
        let colon_literal = safe_name(r"C__Tools");
        assert_ne!(
            colon_folded, colon_literal,
            "colon deletion must not collide"
        );
        let a = safe_name(r"HKCU\SOFTWARE\A*B");
        let b = safe_name(r"HKCU\SOFTWARE\A?B");
        assert_ne!(a, b, "folded distinct keys must not collide");
        let t1 = safe_name(&format!(r"HKCU\SOFTWARE\{}", "X".repeat(200)));
        let t2 = safe_name(&format!(r"HKCU\SOFTWARE\{}", "X".repeat(199) + "Y"));
        assert_ne!(t1, t2, "truncation collisions must not share a dir");
    }

    #[test]
    fn session_dir_shape() {
        let _guard = lock_backup_env();
        // Self-restoring: a bare remove_var used to delete whatever override
        // another test had installed and never put it back, so the next test saw
        // the real ProgramData root.
        let _clear = crate::test_support::EnvVar::remove("REMOVA_BACKUP_DIR");
        let root = backup_root();
        assert!(!root.as_os_str().is_empty());
        assert!(
            root.to_string_lossy().replace('/', "\\").contains("Backup"),
            "backup root should land under a Backup folder: {root:?}"
        );
    }

    /// Partial batch must not publish a sealed session (failed items would
    /// ride along or leave half registry exports).
    #[test]
    fn backup_partial_failure_does_not_publish_seal() {
        let _guard = lock_backup_env();
        let root = std::env::temp_dir().join(format!("remova_partial_pub_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let _set = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", &root);
        let _store = crate::path_seal::TestStore::new(root.join("seals"));
        let source = root.join("src.txt");
        fs::write(&source, b"ok").unwrap();
        let good = CleanupItem {
            path: source.to_string_lossy().into_owned(),
            kind: ItemKind::File,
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
        let bad = CleanupItem {
            path: "ZZZ\\not-a-real-hive".into(),
            kind: ItemKind::Registry,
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
        let session = create_session("partial").unwrap();
        let (ok, fail, errors) = backup_items(&[good, bad], &session);
        assert!(fail >= 1, "{errors:?}");
        assert_eq!(ok, 0, "nothing publishes on partial failure");
        assert!(
            !session.join("files/path_map.json").exists(),
            "map must not publish on partial failure"
        );
        assert!(crate::path_seal::verified_seal(&session).is_err());
        // The override restores itself on drop; a bare remove_var here destroyed
        // whatever another test had installed.
        let _ = fs::remove_dir_all(&root);
    }

    fn occupy_session_names(root: &Path, ts: u64, count: u32) -> Vec<PathBuf> {
        (0..count)
            .map(|i| {
                let suffix = if i == 0 {
                    String::new()
                } else {
                    format!("_{i}")
                };
                let path = root.join(format!("{ts}_raceapp{suffix}"));
                fs::create_dir(&path).unwrap();
                fs::write(path.join("foreign.marker"), i.to_le_bytes()).unwrap();
                path
            })
            .collect()
    }

    fn assert_foreign_sessions_untouched(paths: &[PathBuf]) {
        for (i, path) in paths.iter().enumerate() {
            assert_eq!(fs::read_dir(path).unwrap().count(), 1, "{path:?}");
            assert_eq!(
                fs::read(path.join("foreign.marker")).unwrap(),
                (i as u32).to_le_bytes()
            );
        }
    }

    #[test]
    fn create_session_never_reuses_foreign_directory() {
        let _guard = lock_backup_env();
        let root = crate::test_support::TempDir::new("sess_claim");
        let _set = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", root.path());
        // Keep the occupied names and the claim in the same timestamp bucket,
        // regardless of how long writing the foreign files takes.
        let ts = 1_700_000_000;
        let occupied = occupy_session_names(&root, ts, 100);
        let result = create_session_at("raceapp", ts);
        assert_foreign_sessions_untouched(&occupied);
        assert_eq!(
            result.unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read_dir(&root).unwrap().count(), 100);

        // A later timestamp has its own namespace, even if the last one was full.
        let next = create_session_at("raceapp", ts + 3).unwrap();
        assert_eq!(next, root.join(format!("{}_raceapp", ts + 3)));
        assert!(next.join("files").is_dir() && next.join("registry").is_dir());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 101);

        // The public entry point uses the same claim path with the real clock.
        let live = create_session("other app").unwrap();
        assert_eq!(live.parent(), Some(root.path()));
        assert!(live
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .ends_with("_other_app"));
        assert!(live.join("files").is_dir() && live.join("registry").is_dir());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 102);
        assert_foreign_sessions_untouched(&occupied);
    }

    #[test]
    fn simultaneous_session_claims_have_only_one_winner_for_the_last_name() {
        let _guard = lock_backup_env();
        let root = crate::test_support::TempDir::new("sess_last");
        let _set = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", root.path());
        let ts = 1_700_000_000;
        let occupied = occupy_session_names(&root, ts, 99);
        let start = std::sync::Barrier::new(2);
        let claim = || {
            start.wait();
            create_session_at("raceapp", ts)
        };
        let (a, b) = std::thread::scope(|scope| {
            let worker = scope.spawn(claim);
            let current = claim();
            (current, worker.join().unwrap())
        });
        let (won, error) = match (a, b) {
            (Ok(won), Err(error)) | (Err(error), Ok(won)) => (won, error),
            other => panic!("expected exactly one new directory, got {other:?}"),
        };
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(won, root.join(format!("{ts}_raceapp_99")));
        assert!(won.join("files").is_dir() && won.join("registry").is_dir());
        assert_eq!(fs::read_dir(&won).unwrap().count(), 2);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 100);
        assert_foreign_sessions_untouched(&occupied);
    }

    #[test]
    fn backup_missing_file_ok() {
        let tmp = std::env::temp_dir().join(format!("remova_bk_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let item = CleanupItem {
            path: tmp.join("no_such_file_xyz").to_string_lossy().to_string(),
            kind: ItemKind::File,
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
        assert!(backup_item(&item, &tmp).is_ok());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn cancelled_backup_does_not_start_or_publish_any_item() {
        let tmp = crate::test_support::TempDir::new("backup-cancel");
        let session = tmp.path().join("session");
        fs::create_dir_all(session.join("files")).unwrap();
        fs::create_dir_all(session.join("registry")).unwrap();
        let source = tmp.path().join("source.bin");
        fs::write(&source, b"payload").unwrap();
        let item = CleanupItem {
            path: source.to_string_lossy().to_string(),
            kind: ItemKind::File,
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
        crate::executor::begin_cleanup_control();
        crate::executor::cancel_cleanup_operation();
        let (ok, fail, errors) = backup_items(std::slice::from_ref(&item), &session);
        assert_eq!(ok, 0);
        assert!(fail > 0);
        assert!(errors.iter().any(|e| e.contains("cancelled")), "{errors:?}");
        assert!(!session.join("files/path_map.json").exists());
        crate::executor::begin_cleanup_control();
    }

    #[test]
    fn path_backup_writes_snapshot_not_tree_copy() {
        let _guard = lock_backup_env();
        let _path_guard = crate::regops::path_mock::lock_mock();
        struct ClearPath;
        impl Drop for ClearPath {
            fn drop(&mut self) {
                crate::regops::path_mock::clear();
            }
        }
        let _clear = ClearPath;
        let tmp = std::env::temp_dir().join(format!("remova_path_bk_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(tmp.join("files")).unwrap();
        fs::create_dir_all(tmp.join("registry")).unwrap();

        // A PATH-shaped leftover that is also an existing directory (must NOT be tree-copied).
        let path_dir = tmp.join("some_path_dir");
        fs::create_dir_all(path_dir.join("nested")).unwrap();
        fs::write(path_dir.join("nested/f.bin"), b"x").unwrap();

        let item = CleanupItem {
            path: path_dir.to_string_lossy().to_string(),
            kind: ItemKind::Path,
            score: 40,
            confidence: Confidence::Suspected,
            risk: RiskLevel::Medium,
            reason: "path".into(),
            evidence: vec![],
            shared: false,
            service_bound: false,
            user_data: false,
            user_library: false,
            size_kb: None,
            size_capped: false,
            bucket: None,
        };
        crate::regops::path_mock::install(&item.path, "");
        backup_path_entries(std::slice::from_ref(&item), &tmp).unwrap();
        assert!(!tmp.join("files/path_map.json").exists());
        let pj = tmp.join("path.json");
        assert!(pj.exists(), "path.json snapshot missing");
        let raw = fs::read_to_string(&pj).unwrap();
        let snap: PathSnapshot = serde_json::from_str(&raw).unwrap();
        assert_eq!(snap.items.len(), 1);
        assert_eq!(snap.items[0].entry, item.path);
        // No recursive copy of the directory into files/
        let files = tmp.join("files");
        let copied: Vec<_> = fs::read_dir(&files)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert!(
            !copied.iter().any(|n| n.contains("nested")),
            "PATH backup must not tree-copy directory contents: {copied:?}"
        );
        let _ = fs::remove_dir_all(&tmp);
    }
}

#[cfg(all(test, windows))]
mod acl_tests {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT};
    use windows::Win32::Security::{
        GetSecurityDescriptorControl, ACL, DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION,
        PSECURITY_DESCRIPTOR, PSID, SE_DACL_PROTECTED,
    };

    /// Read the object's real DACL back and return (protected, allow SIDs).
    fn read_dacl(path: &Path) -> (bool, Vec<String>) {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        unsafe {
            let mut dacl: *mut ACL = std::ptr::null_mut();
            let mut sd = PSECURITY_DESCRIPTOR::default();
            GetNamedSecurityInfoW(
                PCWSTR(wide.as_ptr()),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | OWNER_SECURITY_INFORMATION,
                None,
                None,
                Some(&mut dacl),
                None,
                &mut sd,
            )
            .ok()
            .expect("GetNamedSecurityInfoW must succeed on a fixture path");
            assert!(!dacl.is_null(), "fixture must carry an explicit DACL");

            let mut control = 0u16;
            let mut revision = 0u32;
            GetSecurityDescriptorControl(sd, &mut control, &mut revision).unwrap();
            let protected = control & SE_DACL_PROTECTED.0 != 0;

            let mut sids = Vec::new();
            for i in 0..(*dacl).AceCount {
                let mut ace: *mut core::ffi::c_void = std::ptr::null_mut();
                windows::Win32::Security::GetAce(dacl, i.into(), &mut ace).unwrap();
                let header = &*(ace as *const windows::Win32::Security::ACE_HEADER);
                if header.AceType != 0 {
                    continue;
                }
                let allow = &*(ace as *const windows::Win32::Security::ACCESS_ALLOWED_ACE);
                let sid = PSID(std::ptr::addr_of!(allow.SidStart).cast_mut().cast());
                if let Some(text) = crate::sysops::sid_to_string(sid) {
                    sids.push(text);
                }
            }
            let _ = LocalFree(HLOCAL(sd.0.cast()));
            (protected, sids)
        }
    }

    #[test]
    fn the_applied_acl_is_read_back_with_the_current_user_and_no_inheritance() {
        let tmp = crate::test_support::TempDir::new("backup-acl-read");
        let dir = tmp.path().join("Backup");
        std::fs::create_dir_all(dir.join("files")).unwrap();
        std::fs::write(dir.join("files").join("sample.bin"), b"payload").unwrap();
        super::apply_private_acl(&dir).unwrap();

        let (protected, sids) = read_dacl(&dir);
        assert!(protected, "the backup DACL must not inherit BUILTIN\\Users");
        let me = current_user_sid().expect("current user SID must be resolvable");
        assert!(
            sids.iter().any(|s| s == &me),
            "the invoking user must be able to read back its own backup: {sids:?}"
        );
        assert!(
            sids.iter().any(|s| s == "S-1-5-18"),
            "SYSTEM must retain access: {sids:?}"
        );
        assert!(
            sids.iter().any(|s| s == "S-1-5-32-544"),
            "Administrators must retain access: {sids:?}"
        );
        assert!(
            !sids.iter().any(|s| s == "S-1-5-32-545"),
            "BUILTIN\\Users must not be granted access: {sids:?}"
        );
    }

    #[test]
    fn a_missing_staging_entry_and_an_exhausted_budget_are_reported() {
        let tmp = crate::test_support::TempDir::new("backup-acl-fail");
        let missing = tmp.path().join("does-not-exist");
        let mut budget = 10u32;
        assert!(secure_tree(&missing, 0, &mut budget).is_err());

        // A path that exists but cannot be re-secured must surface the error
        // rather than being silently skipped. A file with an invalid SDDL target
        // is hard to fabricate portably, so the guaranteed failure used here is
        // an exhausted budget on a real tree.
        let dir = tmp.path().join("Backup");
        std::fs::create_dir_all(&dir).unwrap();
        let mut exhausted = 0u32;
        assert!(secure_tree(&dir, 0, &mut exhausted).is_err());
    }

    #[test]
    fn an_exhausted_budget_stops_the_walk_with_an_error() {
        let tmp = crate::test_support::TempDir::new("backup-acl-budget");
        let dir = tmp.path().join("Backup");
        std::fs::create_dir_all(dir.join("files")).unwrap();
        let mut budget = 0u32;
        assert!(secure_tree(&dir, 0, &mut budget).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn listing_and_creating_backups_preserve_historical_and_linked_file_acls() {
        let _lock = lock_backup_env();
        let tmp = crate::test_support::TempDir::new("backup-acl-history");
        let root = tmp.path().join("Backup");
        let _env = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", &root);
        let historical = root.join("1700000000_historical");
        let target = tmp.path().join("outside-target");
        std::fs::create_dir_all(&historical).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        let outside = target.join("keep.bin");
        std::fs::write(&outside, b"must not be resecured").unwrap();
        std::fs::hard_link(&outside, historical.join("linked.bin")).unwrap();
        let link = root.join("session-link");
        let status = std::process::Command::new(crate::regops::sys_tool("cmd.exe"))
            .args(["/c", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .status()
            .unwrap();
        assert!(status.success(), "junction fixture creation failed");
        assert!(crate::fsutil::is_reparse_point(&link));

        let old_paths = [&root, &historical, &target, &outside];
        let before = old_paths.map(|path| read_dacl(path));
        assert_eq!(
            crate::restore::list_sessions().unwrap().as_slice(),
            std::slice::from_ref(&historical)
        );
        let created = create_session("fixture").unwrap();
        assert!(read_dacl(&created).0);
        assert_eq!(before, old_paths.map(|path| read_dacl(path)));
        std::fs::remove_dir(link).unwrap();
    }

    #[test]
    fn deep_backup_trees_are_fully_secured() {
        let tmp = crate::test_support::TempDir::new("backup-acl-deep");
        let mut dir = tmp.path().join("Backup");
        std::fs::create_dir_all(&dir).unwrap();
        // Deeper than the old depth cap, so the walk must not stop early.
        for i in 0..12 {
            dir = dir.join(format!("d{i}"));
        }
        std::fs::create_dir_all(&dir).unwrap();
        let leaf = dir.join("payload.bin");
        std::fs::write(&leaf, b"deep").unwrap();

        let root = tmp.path().join("Backup");
        secure_tree(&root, 0, &mut 100).unwrap();
        let (protected, sids) = read_dacl(&leaf);
        assert!(protected, "a deep payload must not keep inherited access");
        let me = current_user_sid().unwrap();
        assert!(sids.iter().any(|s| s == &me), "deep payload SIDs: {sids:?}");
    }
}
