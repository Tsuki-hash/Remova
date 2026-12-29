//! Free bytes available to this user, never a claim of exclusive release.
use super::*;
use std::path::{Component, Prefix};

pub(super) fn drive(path: &Path) -> Option<char> {
    let Component::Prefix(prefix) = path.components().next()? else {
        return None;
    };
    match prefix.kind() {
        Prefix::Disk(c) | Prefix::VerbatimDisk(c) if path.is_absolute() => {
            Some(char::from(c).to_ascii_uppercase())
        }
        _ => None,
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct VolumeChange {
    drive: char,
    start: u64,
    end: u64,
    before: String,
    after: String,
}

struct Reading {
    mount: String,
    at: u64,
    free: u64,
}

#[cfg(test)]
thread_local! { static READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

fn read(letter: char) -> Option<Reading> {
    #[cfg(test)]
    READS.set(READS.get() + 1);
    let mount = crate::diskradar::volume_id(letter)?;
    let (_, free) = crate::diskradar::disk_bytes(&mount)?;
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis()
        .try_into()
        .ok()?;
    Some(Reading { mount, at, free })
}

fn pair(letter: char, before: Reading, after: Reading) -> Option<VolumeChange> {
    if before.mount != after.mount || after.at < before.at {
        return None;
    }
    Some(VolumeChange {
        drive: letter,
        start: before.at,
        end: after.at,
        before: before.free.to_string(),
        after: after.free.to_string(),
    })
}

pub(crate) struct Volumes(Vec<(char, Reading)>);
impl Volumes {
    #[cfg(test)]
    pub(crate) fn test_reads() -> usize {
        READS.get()
    }

    pub(crate) fn start<'a>(paths: impl IntoIterator<Item = &'a Path>) -> Self {
        let letters = paths.into_iter().filter_map(drive).collect::<BTreeSet<_>>();
        Self(
            letters
                .into_iter()
                .filter_map(|letter| Some((letter, read(letter)?)))
                .collect(),
        )
    }
    pub(crate) fn finish(self) -> Vec<VolumeChange> {
        self.0
            .into_iter()
            .filter_map(|(letter, before)| pair(letter, before, read(letter)?))
            .collect()
    }
}

#[test]
fn a_remount_or_clock_reversal_does_not_produce_a_delta() {
    let sample = |mount: &str, at, free| Reading {
        mount: mount.into(),
        at,
        free,
    };
    for (mount, at) in [("B", 2), ("A", 0)] {
        assert!(pair('D', sample("A", 1, 7), sample(mount, at, 9)).is_none());
    }
    for free in [0, 7, 12, u64::MAX] {
        let change = pair('D', sample("A", 1, 7), sample("A", 2, free)).unwrap();
        assert_eq!(change.before, "7");
        assert_eq!(change.after, free.to_string());
    }
    assert_eq!(drive(Path::new(r"\\?\d:\fixture")), Some('D'));
    assert_eq!(drive(Path::new(r"\\host\share\name")), None);
    assert_eq!(drive(Path::new("D:relative")), None);
}
