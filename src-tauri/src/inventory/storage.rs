use super::*;
use crate::{fsutil, sysops};
use std::io::{Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{
    MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
};

pub(super) const LIMIT: &str = "inventory:limit";
const MAX_ROWS: usize = 10_000;
const MAX_BYTES: usize = 8 * 1024 * 1024;
pub(super) const STORAGE: &str = "inventory:storage";

#[cfg(test)]
thread_local! { pub(super) static TEST_FILE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) }; }

pub(super) fn path() -> Result<PathBuf, String> {
    #[cfg(test)]
    if let Some(file) = TEST_FILE.with_borrow(Clone::clone) {
        return Ok(file);
    }
    let local = sysops::lookup_known_folder(&windows::Win32::UI::Shell::FOLDERID_LocalAppData)
        .ok_or(STORAGE)?;
    fsutil::pin_local_scan_path(&local).map_err(|_| STORAGE)?;
    Ok(local.join("Remova").join("inventory-baseline.v1.json"))
}

pub(super) fn digest(bytes: &[u8]) -> Result<String, String> {
    let d = crate::path_seal::map_digest(bytes);
    if d.is_empty() {
        return Err(STORAGE.into());
    }
    Ok(d)
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Snapshot {
    pub format: u8,
    pub captured_at: u64,
    pub revision: String,
    pub scope: String,
    pub rules: String,
    pub entries: Vec<Entry>,
}
impl Snapshot {
    pub(super) fn bytes(&self) -> Result<Vec<u8>, String> {
        if self.entries.len() > MAX_ROWS {
            return Err(LIMIT.into());
        }
        let bytes = serde_json::to_vec(self).map_err(|_| STORAGE)?;
        if bytes.len() > MAX_BYTES {
            return Err(LIMIT.into());
        }
        Ok(bytes)
    }
    pub(super) fn valid(&self) -> bool {
        self.format == 1
            && self.captured_at > 0
            && !self.revision.is_empty()
            && !self.rules.is_empty()
            && !self.scope.is_empty()
            && self.entries.len() <= MAX_ROWS
            && self.entries.iter().all(|entry| {
                DESKTOP.contains(&entry.source.as_str())
                    && entry
                        .registry_key
                        .starts_with(&format!("{}\\", entry.source))
                    && !entry.name.is_empty()
                    && entry.aliases.len() <= 1
                    && entry.aliases.iter().all(|k| {
                        k.starts_with(match entry.source.as_str() {
                            "HKLM32" => "HKLM64\\",
                            "HKLM64" => "HKLM32\\",
                            _ => "\0",
                        }) && leaf(k).eq_ignore_ascii_case(leaf(&entry.registry_key))
                    })
            })
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Stamp {
    identity: (u64, [u8; 16]),
    digest: String,
}
struct Cancellable<R>(R);
impl<R: Read> Read for Cancellable<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if scan_task::cancelled() {
            return Err(std::io::Error::other("scan:cancelled"));
        }
        let limit = buffer.len().min(64 * 1024);
        self.0.read(&mut buffer[..limit])
    }
}

pub(super) fn load(file: &Path) -> Result<(Option<Stamp>, Option<Snapshot>), String> {
    let mut input = match fsutil::open_local_regular_file(file) {
        Ok(input) => input,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((None, None)),
        Err(_) => return Err(STORAGE.into()),
    };
    if fsutil::has_multiple_links(file) {
        return Err(STORAGE.into());
    }
    let identity = fsutil::object_identity(&input).map_err(|_| STORAGE)?;
    // Oversized old files can be acknowledged and replaced, but never
    // decoded. Bind confirmation to the entire file, including its tail.
    let size = input.metadata().map_err(|_| STORAGE)?.len();
    if size > MAX_BYTES as u64 {
        let mut reader = Cancellable(&mut input).take(size);
        let digest =
            crate::path_seal::publication_reader_digest(&mut reader).map_err(|_| STORAGE)?;
        if reader.limit() != 0 || reader.get_ref().0.metadata().map_err(|_| STORAGE)?.len() != size
        {
            return Err(STALE.into());
        }
        return Ok((Some(Stamp { identity, digest }), None));
    }
    let mut bytes = Vec::with_capacity(size as usize);
    Cancellable(&mut input)
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| STORAGE)?;
    if bytes.len() as u64 != size {
        return Err(STALE.into());
    }
    let stamp = Stamp {
        identity,
        digest: digest(&bytes)?,
    };
    let parsed = serde_json::from_slice::<Snapshot>(&bytes)
        .ok()
        .filter(Snapshot::valid);
    Ok((Some(stamp), parsed))
}

/// Serialize independent instances using a no-share handle in the same pinned
/// account directory. Compare file identity AND content even on corrupt input.
pub(super) fn update(
    path: &Path,
    expected: &Option<Stamp>,
    new: Option<&Snapshot>,
) -> Result<(), String> {
    let bytes = new.map(Snapshot::bytes).transpose()?;
    let parent = path.parent().ok_or(STORAGE)?;
    let _pins = fsutil::create_dirs_pinned(parent).map_err(|_| STORAGE)?;
    let _lock = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .custom_flags(windows::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE.0)
        .open(parent.join("inventory-baseline.lock"))
        .map_err(|_| STALE)?;
    let check = || -> Result<(), String> {
        if &load(path)?.0 == expected {
            Ok(())
        } else {
            Err(STALE.into())
        }
    };
    check()?;
    let Some(bytes) = bytes else {
        if expected.is_none() {
            return Err(STALE.into());
        }
        return std::fs::remove_file(path).map_err(|_| STORAGE.into());
    };
    let (tmp, mut out) = fsutil::create_atomic_tmp(path).map_err(|_| STORAGE)?;
    let result = (|| -> Result<(), String> {
        crate::backup::secure_private_path(&tmp).map_err(|_| STORAGE)?;
        let id = fsutil::object_identity(&out).map_err(|_| STORAGE)?;
        out.write_all(&bytes)
            .and_then(|_| out.sync_all())
            .map_err(|_| STORAGE)?;
        drop(out);
        let (stamp, parsed) = load(&tmp)?;
        if parsed.is_none()
            || stamp
                != Some(Stamp {
                    identity: id,
                    digest: digest(&bytes)?,
                })
        {
            return Err(STORAGE.into());
        }
        let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
        let src = wide(&tmp);
        let dest = wide(path);
        let mut flags = MOVEFILE_WRITE_THROUGH;
        if expected.is_some() {
            flags |= MOVEFILE_REPLACE_EXISTING;
        }
        check()?;
        unsafe { MoveFileExW(PCWSTR(src.as_ptr()), PCWSTR(dest.as_ptr()), flags) }
            .map_err(|_| STORAGE.to_string())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result
}

#[test]
fn cancel_at_any_chunk_stops_baseline_reads() {
    struct Stream {
        chunks: usize,
        stop: usize,
        id: u32,
    }
    impl Read for Stream {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            self.chunks += 1;
            if self.chunks == self.stop {
                assert!(scan_task::cancel(self.id).unwrap());
            }
            Ok(b.len())
        }
    }
    for count in [129, 256, 1024, 8192] {
        for stop in [1, count / 2, count] {
            let id = scan_task::begin().unwrap();
            let mut stream = Stream {
                chunks: 0,
                stop,
                id,
            };
            assert!(scan_task::run(id, || {
                let mut bytes = [0; 65536];
                let mut reader = Cancellable(&mut stream);
                for _ in 0..=count {
                    if reader.read(&mut bytes).is_err() {
                        break;
                    }
                }
            })
            .is_err());
            assert_eq!(stream.chunks, stop);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn snapshot() -> Snapshot {
        Snapshot {
            format: 1,
            captured_at: 1,
            scope: "machine".into(),
            rules: "x".into(),
            revision: "a".into(),
            entries: vec![],
        }
    }
    #[test]
    fn compare_and_swap_binds_missing_corrupt_and_replaced_files() {
        let dir = crate::test_support::TempDir::new("inventory");
        let p = dir.join("inventory-baseline.v1.json");
        assert!(load(&p).unwrap().0.is_none());
        let s = snapshot();
        update(&p, &None, Some(&s)).unwrap();
        assert!(update(&p, &None, Some(&s)).is_err());
        let original = load(&p).unwrap().0;
        update(&p, &original, Some(&s)).unwrap();
        assert!(update(&p, &original, None).is_err());
        for bytes in [b"bad".as_slice(), br#"{"format":2}"#, br#"{"format":1}"#] {
            std::fs::write(&p, bytes).unwrap();
            let (stamp, data) = load(&p).unwrap();
            assert!(data.is_none());
            std::fs::write(&p, b"changed").unwrap();
            assert!(update(&p, &stamp, None).is_err());
            assert_eq!(std::fs::read(&p).unwrap(), b"changed");
            update(&p, &load(&p).unwrap().0, Some(&s)).unwrap();
        }
        update(&p, &load(&p).unwrap().0, None).unwrap();
        assert!(!p.exists());
    }
    #[test]
    fn oversized_baseline_is_damaged_and_compares_the_last_byte_before_recovery() {
        let dir = crate::test_support::TempDir::new("oversized-inventory");
        let path = dir.join("baseline.json");
        let mut bytes = snapshot().bytes().unwrap();
        bytes.resize(MAX_BYTES, b' ');
        std::fs::write(&path, &bytes).unwrap();
        assert!(load(&path).unwrap().1.is_some());
        bytes.push(b' ');
        std::fs::write(&path, &bytes).unwrap();
        let (stamp, parsed) = load(&path).unwrap();
        assert!(stamp.is_some() && parsed.is_none());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        bytes[MAX_BYTES] = b'x';
        std::fs::write(&path, &bytes).unwrap();
        for new in [None, Some(&snapshot())] {
            assert_eq!(update(&path, &stamp, new).unwrap_err(), STALE);
        }
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert!(load(&path).is_err());
        drop(held);
        let current = load(&path).unwrap().0;
        update(&path, &current, Some(&snapshot())).unwrap();
        assert!(load(&path).unwrap().1.is_some());
        std::fs::write(&path, &bytes).unwrap();
        update(&path, &load(&path).unwrap().0, None).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn exact_limits_do_not_truncate() {
        let mut s = snapshot();
        s.entries = vec![Entry::from_app(&super::super::tests::app("x")); MAX_ROWS];
        assert!(s.bytes().is_ok());
        s.entries.push(s.entries[0].clone());
        assert_eq!(s.bytes().unwrap_err(), LIMIT);
        s.entries.clear();
        s.rules
            .push_str(&"x".repeat(MAX_BYTES - s.bytes().unwrap().len()));
        assert_eq!(s.bytes().unwrap().len(), MAX_BYTES);
        s.rules.push('x');
        assert_eq!(s.bytes().unwrap_err(), LIMIT);
    }
}
