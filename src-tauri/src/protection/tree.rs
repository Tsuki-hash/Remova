//! Metadata only. No paths or per-file observations leave this operation.
use crate::fsutil::{self, DirPin};
use std::collections::{BTreeMap, BTreeSet};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub(crate) const UNKNOWN: &str = "personal data check incomplete";
pub(crate) const PROTECTED: &str = "protected personal data";
pub(crate) const CHANGED: &str = "protected scope changed";
pub(crate) const SHARED: &str = "another installation uses this location";
const MAX_DEPTH: usize = 16;
const MAX_ENTRIES: usize = 8192;
const MAX_TIME: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Ord, PartialOrd, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Reason {
    Accounts,
    Messages,
    Connections,
    Keys,
    Saves,
    Database,
    External,
    Shared,
    Unverified,
}

fn classify(name: &str, is_dir: bool) -> Option<Reason> {
    use Reason::*;
    let lower = name.trim_end_matches([' ', '.']).to_lowercase();
    let name = lower.as_str();
    if matches!(
        name,
        ".ssh"
            | ".gnupg"
            | ".aws"
            | "id_rsa"
            | "id_dsa"
            | "id_ed25519"
            | "id_ecdsa"
            | "private keys"
            | "credentials"
            | "credentials.json"
            | "wallet.dat"
            | "secring.gpg"
            | "keystore"
    ) || (!is_dir
        && [
            ".key",
            ".pem",
            ".ppk",
            ".p12",
            ".pfx",
            ".kdbx",
            ".jks",
            ".keystore",
        ]
        .iter()
        .any(|ext| name.ends_with(ext)))
    {
        return Some(Keys);
    }
    if matches!(
        name,
        "accounts"
            | "account"
            | "user data"
            | "userdata"
            | "profiles"
            | "profile"
            | "cookies"
            | "login data"
            | "history"
            | "logins.json"
            | "local state"
            | "session storage"
            | "sessions"
            | "sessionstore.jsonlz4"
            | "账号"
            | "账户"
            | "用户数据"
    ) {
        return Some(Accounts);
    }
    if matches!(
        name,
        "msg"
            | "messages"
            | "chat"
            | "chats"
            | "chat history"
            | "chathistory"
            | "wechat files"
            | "xwechat_files"
            | "tencent files"
            | "wexin"
            | "聊天记录"
            | "消息记录"
    ) || ([".db", ".sqlite", ".sqlite3"]
        .iter()
        .any(|suffix| name.ends_with(suffix))
        && [
            "msg",
            "messages",
            "chat",
            "micromsg",
            "history",
            "conversation",
        ]
        .iter()
        .any(|prefix| name.starts_with(prefix)))
    {
        return Some(Messages);
    }
    if matches!(
        name,
        "connections"
            | "connection"
            | "connection profiles"
            | "sites.xml"
            | "sitemanager.xml"
            | "known_hosts"
            | "authorized_keys"
            | "winscp.ini"
            | "data-sources.json"
            | "连接配置"
    ) || name.starts_with("connections.")
        || name.starts_with("connection.")
        || [".rdp", ".ovpn", ".sshconfig"]
            .iter()
            .any(|s| name.ends_with(s))
    {
        return Some(Connections);
    }
    if matches!(
        name,
        "save"
            | "saves"
            | "savegames"
            | "save games"
            | "saved games"
            | "savedata"
            | "savedata_backup"
            | "存档"
            | "游戏存档"
    ) || (!is_dir && [".sav", ".save", ".srm"].iter().any(|s| name.ends_with(s)))
    {
        return Some(Saves);
    }
    if !is_dir
        && [".db", ".sqlite", ".sqlite3", ".db-wal", ".db-shm", ".mdb"]
            .iter()
            .any(|ext| name.ends_with(ext))
    {
        return Some(Database);
    }
    if matches!(
        name,
        "external data"
            | "external_data"
            | "externaldata"
            | "data location"
            | "data-location"
            | "userdatapath"
            | "data_path.txt"
            | "datapath.ini"
            | "外置数据"
    ) {
        return Some(External);
    }
    None
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Mark {
    id: (u32, u64),
    attributes: u32,
    created: u64,
    length: u64,
    written: u64,
}
impl Mark {
    pub(crate) fn logical_file(&self) -> Option<((u32, u64), u64)> {
        (self.attributes & 0x10 == 0).then_some((self.id, self.length))
    }
    pub(crate) fn read(pin: &DirPin) -> std::io::Result<Self> {
        let md = fsutil::pin_metadata(pin)?;
        if fsutil::is_reparse_metadata(&md) || !(md.is_dir() || md.is_file()) {
            return Err(std::io::Error::other(UNKNOWN));
        }
        Ok(Self {
            id: pin.file_identity()?,
            attributes: md.file_attributes(),
            created: md.creation_time(),
            length: md.file_size(),
            // Empty-directory pinning can change a directory's last-write time.
            // All child names, identities and attributes are checked independently.
            written: if md.is_dir() { 0 } else { md.last_write_time() },
        })
    }
}

#[derive(Default, PartialEq, Eq)]
pub(crate) struct Tree {
    pub(crate) members: BTreeMap<PathBuf, Mark>,
    pub(crate) reasons: BTreeSet<Reason>,
}

pub(crate) struct Budget<'a> {
    rules: Option<crate::ignore::IgnoreList>,
    left: usize,
    depth: usize,
    stopped: Box<dyn Fn() -> bool + 'a>,
}
impl Budget<'_> {
    pub(crate) fn new() -> Self {
        Self {
            rules: crate::ignore::load_checked().ok(),
            left: MAX_ENTRIES,
            depth: MAX_DEPTH,
            stopped: Self::stop_at(Instant::now() + MAX_TIME),
        }
    }

    fn stop_at(deadline: Instant) -> Box<dyn Fn() -> bool> {
        Box::new(move || {
            Instant::now() >= deadline
                || crate::scan_task::cancelled()
                || crate::executor::scoped_cleanup_cancelled() == Some(true)
        })
    }

    // Independent roots get the same limits on scan and revalidation.
    // The whole scan still shares a deadline and an immutable ignore list.
    pub(crate) fn next_root(&mut self, deadline: Instant) {
        self.left = MAX_ENTRIES;
        self.stopped = Self::stop_at(deadline.min(Instant::now() + MAX_TIME));
    }
}

impl Tree {
    pub(crate) fn inspect(root: &Path, budget: &mut Budget<'_>) -> Self {
        Self::inspect_with_links(root, budget, false)
    }
    pub(crate) fn exclusive_cache(root: &Path, budget: &mut Budget<'_>) -> Self {
        Self::inspect_with_links(root, budget, true)
    }
    fn inspect_with_links(root: &Path, budget: &mut Budget<'_>, exclusive: bool) -> Self {
        let mut tree = Self::default();
        if (budget.stopped)() || root.file_name().is_none() {
            tree.reasons.insert(Reason::Unverified);
            return tree;
        }
        let inspected = fsutil::pin_local_scan_path(root).and_then(|pins| {
            let pin = pins.last().ok_or_else(|| std::io::Error::other(UNKNOWN))?;
            tree.visit(pin, root, 0, budget, false, exclusive)
        });
        if inspected.is_err()
            || (budget.stopped)()
            || budget
                .rules
                .as_ref()
                .is_none_or(|rules| tree.check_rules(rules).is_err())
        {
            tree.reasons.insert(Reason::Unverified);
        }
        tree
    }

    /// Read bounded metadata for size comparisons only. Never return an
    /// approvable Tree for a protected location. Ignored paths stay opaque.
    pub(crate) fn retained_stamp(root: &Path, budget: &mut Budget<'_>) -> Option<String> {
        let mut tree = Self::default();
        let pins = fsutil::pin_local_scan_path(root).ok()?;
        tree.visit(pins.last()?, root, 0, budget, true, false)
            .ok()?;
        if (budget.stopped)()
            || tree.members.is_empty()
            || tree.reasons.contains(&Reason::Unverified)
            || tree.reasons.contains(&Reason::External)
        {
            return None;
        }
        let stamp = tree.stamp();
        (!stamp.is_empty()).then_some(stamp)
    }

    fn visit(
        &mut self,
        pin: &DirPin,
        path: &Path,
        depth: usize,
        budget: &mut Budget<'_>,
        totals_only: bool,
        exclusive: bool,
    ) -> std::io::Result<()> {
        if (budget.stopped)() || depth > budget.depth {
            return Err(std::io::Error::other(UNKNOWN));
        }
        // The delete unit is the whole tree. A protected member must veto
        // its ancestors even when the member has no separate scan row.
        let name = path
            .to_str()
            .ok_or_else(|| std::io::Error::other(UNKNOWN))?;
        let rules = budget
            .rules
            .as_ref()
            .ok_or_else(|| std::io::Error::other(UNKNOWN))?;
        if crate::safety::looks_like_sync_conflict(name)
            || (!totals_only && crate::safety::is_profile_library_root(name))
            || (depth == 0 && crate::safety::libraries::includes_root(name))
            || crate::ignore::should_skip_leftover_path(rules, name)
        {
            self.reasons.insert(Reason::Unverified);
            return Ok(());
        }
        let before = fsutil::pin_metadata(pin)?;
        let label = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| std::io::Error::other(UNKNOWN))?;
        if let Some(reason) = classify(label, before.is_dir()) {
            self.reasons.insert(reason);
        }
        if fsutil::is_reparse_metadata(&before) {
            self.reasons.insert(Reason::External);
            return Err(std::io::Error::other(UNKNOWN));
        }
        self.members.insert(path.to_path_buf(), Mark::read(pin)?);
        if !before.is_dir() {
            if exclusive && pin.file_link_count()? != 1 {
                self.reasons.insert(Reason::Shared);
            }
            return Ok(());
        }
        let (entries, capped) =
            fsutil::read_pinned_directory_entries(pin, budget.left, &budget.stopped)?;
        if capped || entries.len() > budget.left {
            self.reasons.insert(Reason::Unverified);
        }
        budget.left = budget.left.saturating_sub(entries.len());
        for (name, attributes) in entries {
            if (budget.stopped)() || depth >= budget.depth {
                return Err(std::io::Error::other(UNKNOWN));
            }
            if attributes & 0x400 != 0 {
                self.reasons.insert(Reason::External);
                self.reasons.insert(Reason::Unverified);
                continue;
            }
            let result =
                fsutil::inspect_child(pin, &name, attributes & 0x10 != 0).and_then(|child| {
                    self.visit(
                        &child,
                        &path.join(&name),
                        depth + 1,
                        budget,
                        totals_only,
                        exclusive,
                    )
                });
            if result.is_err() {
                self.reasons.insert(Reason::Unverified);
            }
        }
        if fsutil::pin_metadata(pin)?.last_write_time() != before.last_write_time() {
            return Err(std::io::Error::other(CHANGED));
        }
        Ok(())
    }
    pub(crate) fn check_rules(
        &self,
        rules: &crate::ignore::IgnoreList,
    ) -> Result<(), &'static str> {
        // The first member is the root (the only prefix of every member).
        if !rules.paths.is_empty()
            && self.members.first_key_value().is_some_and(|(path, _)| {
                path.to_str().is_none_or(|p| {
                    super::ProtectedRoots::collect(rules.paths.iter().map(String::as_str))
                        .overlaps(p)
                })
            })
        {
            return Err(CHANGED);
        }
        Ok(())
    }

    pub(crate) fn blocked(&self) -> Option<&'static str> {
        if self.reasons.contains(&Reason::Shared) {
            Some(SHARED)
        } else if self.reasons.contains(&Reason::Unverified)
            || self.reasons.contains(&Reason::Database)
            || self.reasons.contains(&Reason::External)
        {
            Some(UNKNOWN)
        } else if !self.reasons.is_empty() {
            Some(PROTECTED)
        } else {
            None
        }
    }
    pub(crate) fn stamp(&self) -> String {
        let mut bytes = Vec::new();
        use std::os::windows::ffi::OsStrExt;
        for (path, mark) in &self.members {
            for c in path.as_os_str().encode_wide().chain([0]) {
                bytes.extend(c.to_le_bytes());
            }
            bytes.extend(mark.id.0.to_le_bytes());
            bytes.extend(mark.id.1.to_le_bytes());
            bytes.extend(mark.attributes.to_le_bytes());
            bytes.extend(mark.created.to_le_bytes());
            bytes.extend(mark.length.to_le_bytes());
            bytes.extend(mark.written.to_le_bytes());
        }
        crate::path_seal::map_digest(&bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    #[test]
    fn member_rules_block_parent_before_copy_and_disposition() {
        let tmp = TempDir::new("protected_member");
        let root = tmp.subdir("Editor");
        let cache = tmp.subdir("Editor/Cache");
        let notes = tmp.subdir("Editor/ProtectedNotes");
        std::fs::write(notes.join("draft.txt"), b"keep").unwrap();
        crate::ignore::with_test_ignore_path(tmp.join("ignore.json"), || {
            let before = Tree::inspect(&root, &mut Budget::new());
            assert_eq!(before.blocked(), None);
            crate::ignore::save(&crate::ignore::IgnoreList {
                paths: vec![notes.to_str().unwrap().into()],
                ..Default::default()
            })
            .unwrap();
            assert!(Tree::inspect(&root, &mut Budget::new()).blocked().is_some());
            assert!(Tree::inspect(&notes, &mut Budget::new())
                .blocked()
                .is_some());
            assert_eq!(Tree::inspect(&cache, &mut Budget::new()).blocked(), None);
            let dest = tmp.join("copy");
            assert!(
                fsutil::PinnedLocalDeleteTree::copy_reviewed(&root, &dest, &before, || Ok(()))
                    .is_err()
            );
            assert!(!dest.exists());
            let pinned =
                fsutil::PinnedLocalDeleteTree::with_entry_limit(&root, before.members.len())
                    .unwrap();
            assert!(pinned.check_reviewed(&before).is_err());
            drop(pinned);
            crate::ignore::remove_path(notes.to_str().unwrap()).unwrap();
            assert_eq!(Tree::inspect(&root, &mut Budget::new()).blocked(), None);
            let conflict = tmp.subdir("Editor/conflicts");
            std::fs::write(conflict.join("draft.txt"), b"keep").unwrap();
            assert!(Tree::inspect(&root, &mut Budget::new()).blocked().is_some());
            assert_eq!(Tree::inspect(&cache, &mut Budget::new()).blocked(), None);
            assert_eq!(std::fs::read(notes.join("draft.txt")).unwrap(), b"keep");
        });
    }

    #[test]
    fn keeps_mixed_tree_but_independent_cache_can_be_reviewed() {
        let tmp = TempDir::new("personal_mixed");
        let root = tmp.subdir("Editor");
        let cache = tmp.subdir("Editor/Cache");
        std::fs::write(cache.join("thumbnail.bin"), b"cache").unwrap();
        for name in [
            "account-a/chat.db",
            "account-b/messages.sqlite",
            "connections.json",
            "key.ppk",
            "Saves/save.sav",
            "plain.db",
        ] {
            let p = root.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"synthetic").unwrap();
        }
        let tree = Tree::inspect(&root, &mut Budget::new());
        assert_eq!(
            tree.reasons,
            BTreeSet::from([
                Reason::Messages,
                Reason::Connections,
                Reason::Keys,
                Reason::Saves,
                Reason::Database
            ])
        );
        assert_eq!(classify("data.db", false), Some(Reason::Database));
        let first = Tree::inspect(&cache, &mut Budget::new());
        assert_eq!(first.blocked(), None);
        std::fs::write(cache.join("thumbnail.bin"), b"different").unwrap();
        assert_ne!(
            first.stamp(),
            Tree::inspect(&cache, &mut Budget::new()).stamp()
        );
        std::fs::write(cache.join("secret.key"), b"test").unwrap();
        assert_eq!(
            Tree::inspect(&cache, &mut Budget::new()).blocked(),
            Some(PROTECTED)
        );
    }
    #[test]
    fn scoped_roots_share_a_deadline_but_not_the_previous_entry_count() {
        let dir = TempDir::new("independent-bounds");
        let root = dir.subdir("Cache");
        std::fs::write(root.join("one.bin"), b"content").unwrap();
        let mut budget = Budget {
            rules: Some(Default::default()),
            left: 0,
            depth: MAX_DEPTH,
            stopped: Box::new(|| false),
        };
        assert_eq!(Tree::inspect(&root, &mut budget).blocked(), Some(UNKNOWN));
        budget.next_root(Instant::now() + MAX_TIME);
        assert_eq!(Tree::inspect(&root, &mut budget).blocked(), None);
        budget.next_root(Instant::now());
        assert_eq!(Tree::inspect(&root, &mut budget).blocked(), Some(UNKNOWN));
    }

    #[test]
    fn a_complete_last_entry_is_not_truncation() {
        let tmp = TempDir::new("personal_limits");
        let root = tmp.subdir("Client");
        std::fs::write(root.join("first.bin"), b"x").unwrap();
        let budget = || Budget {
            rules: Some(Default::default()),
            left: 1,
            depth: 1,
            stopped: Box::new(|| false),
        };
        assert_eq!(Tree::inspect(&root, &mut budget()).blocked(), None);
        std::fs::write(root.join("second.bin"), b"x").unwrap();
        assert_eq!(Tree::inspect(&root, &mut budget()).blocked(), Some(UNKNOWN));
        let mut timeout = Budget {
            stopped: Box::new(|| true),
            ..budget()
        };
        assert_eq!(Tree::inspect(&root, &mut timeout).blocked(), Some(UNKNOWN));
        let nested = tmp.subdir("Nested/a/b");
        assert!(nested.exists());
        let mut shallow = Budget {
            left: 3,
            ..budget()
        };
        assert_eq!(
            Tree::inspect(&tmp.join("Nested"), &mut shallow).blocked(),
            Some(UNKNOWN)
        );
        let stop = std::cell::Cell::new(0);
        let mut cancelled = Budget {
            rules: Some(Default::default()),
            left: 100,
            depth: 10,
            stopped: Box::new(|| {
                stop.set(stop.get() + 1);
                stop.get() > 3
            }),
        };
        assert_eq!(
            Tree::inspect(&root, &mut cancelled).blocked(),
            Some(UNKNOWN)
        );
    }
    #[test]
    #[ignore = "temporary filesystem metadata budget calibration"]
    fn calibrate_bounded_tree() {
        let tmp = TempDir::new("personal_budget");
        let root = tmp.subdir("BrowserCache");
        for n in 0..1024 {
            std::fs::write(root.join(format!("{n}.bin")), b"fixture").unwrap();
        }
        let mut times = vec![];
        for _ in 0..30 {
            let start = Instant::now();
            let snapshot = Tree::inspect(&root, &mut Budget::new());
            assert_eq!(snapshot.blocked(), None);
            assert_eq!(snapshot.members.len(), 1025);
            times.push(start.elapsed().as_micros());
        }
        times.sort_unstable();
        eprintln!(
            "1024 entries x 30 (us) median={} p95={} max={}",
            times[14], times[28], times[29]
        );
    }
}
