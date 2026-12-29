use super::*;
use crate::test_support::TempDir;
use std::fs;

fn observed(root: &Path, n: usize) -> Root {
    Root::new(root.into(), ["overview", "cache", "radar"][n], n == 1)
}

#[test]
fn two_bytes_stay_two_across_parent_child_hard_links_and_return_orders() {
    let tmp = TempDir::new("space-identity");
    let parent = tmp.subdir("Product");
    let cache = tmp.subdir("Product/Cache");
    let beside = tmp.subdir("Product2");
    fs::write(cache.join("one"), b"a").unwrap();
    fs::hard_link(cache.join("one"), parent.join("link")).unwrap();
    fs::write(parent.join("two"), b"a").unwrap();
    fs::write(beside.join("one"), b"b").unwrap();
    for reverse in [false, true] {
        let mut roots = vec![
            observed(&parent, 0),
            observed(&cache, 1),
            observed(&cache, 2),
        ];
        if reverse {
            roots.reverse();
        }
        let batch = measure(roots, &tmp, 20_000, || false).unwrap();
        assert_eq!(batch.bytes, "2");
        assert_eq!(batch.groups.len(), 2);
        assert_eq!(
            batch
                .groups
                .iter()
                .find(|g| g.roots.len() == 3)
                .unwrap()
                .bytes,
            "1"
        );
        assert!(batch.gaps.is_empty());
        let batch = measure(
            vec![observed(&parent, 0), observed(&beside, 0)],
            &tmp,
            20_000,
            || false,
        )
        .unwrap();
        assert_eq!(batch.bytes, "3");
        assert!(batch.groups.iter().all(|g| g.roots.len() == 1));
    }
}

#[test]
fn independent_volumes_and_inconsistent_lengths_are_not_an_exact_union() {
    let mut book = Book::default();
    for vol in [1, 2, 2] {
        book.record((vol, [1; 16]), 1, &[0]);
    }
    assert_eq!(book.total(), 2);
    book.record((1, [1; 16]), 9, &[0]);
    assert!(book.changed);
    assert_eq!(book.total(), 1);
    book.record((1, [1; 16]), 1, &[0]);
    assert_eq!(book.total(), 1);
}

#[test]
fn unreadable_unvisited_and_cancelled_coverage_is_not_zero() {
    let tmp = TempDir::new("space-budget");
    let root = tmp.subdir("Cache");
    for i in 0..4 {
        fs::write(root.join(format!("x{i}")), b"abc").unwrap();
    }
    let batch = measure(vec![observed(&root, 1)], &tmp, 2, || false).unwrap();
    assert_eq!(batch.bytes, "6");
    assert!(!batch.gaps.is_empty());
    assert!(measure(vec![observed(&root, 1)], &tmp, 4, || true).is_err());
    let missing = measure(vec![observed(&tmp.join("missing"), 0)], &tmp, 4, || false).unwrap();
    assert!(!missing.gaps.is_empty());
}

#[test]
fn a_logical_total_is_not_physical_space_saved() {
    let mut r = Processed::new(8192, false);
    assert!(r.net_bytes.is_none());
    let proof = Evidence {
        volume: "D".into(),
        start: 10,
        end: 11,
        exclusive: true,
        allocated: 4096,
        available_before: 100,
        available_after: 4196,
        backup: false,
        deferred: false,
        concurrent: false,
        recreated: false,
    };
    r.attribute(&proof);
    assert_eq!(r.net_bytes.as_deref(), Some("4096"));
    for variant in [
        Evidence {
            backup: true,
            ..proof.clone()
        },
        Evidence {
            deferred: true,
            ..proof.clone()
        },
        Evidence {
            exclusive: false,
            ..proof.clone()
        },
        Evidence {
            concurrent: true,
            ..proof.clone()
        },
        Evidence {
            recreated: true,
            ..proof.clone()
        },
        Evidence {
            available_after: 4195,
            ..proof.clone()
        },
    ] {
        r.attribute(&variant);
        assert!(r.net_bytes.is_none());
    }
}

#[test]
fn nested_ignored_files_never_reenter_through_parent_or_alias_roots() {
    let tmp = TempDir::new("measurement-ignore");
    let parent = tmp.subdir("Fixture");
    let hidden = tmp.subdir("Fixture/Private");
    let visible = tmp.subdir("Fixture/Private2");
    fs::write(hidden.join("file"), b"secret").unwrap();
    fs::write(visible.join("file"), b"ok").unwrap();
    let mut rules = crate::ignore::IgnoreList::default();
    rules.paths.push(hidden.display().to_string());
    let root_list = || {
        vec![
            observed(&parent, 1),
            observed(&visible, 0),
            observed(&hidden, 2),
        ]
    };
    let batch = measure_scoped(root_list(), &tmp, 20_000, || false, &rules).unwrap();
    assert_eq!(batch.bytes, "2");
    assert_eq!(batch.roots.len(), 2);
    assert!(!batch.roots[0].selectable);
    assert!(batch.gaps.contains(&(Some(0), "ignored")));
    assert!(!batch.gaps.iter().any(|(i, _)| *i == Some(1)));
    let all = measure(root_list(), &tmp, 20_000, || false).unwrap();
    assert_eq!(all.bytes, "8");
    assert!(all.gaps.is_empty());
}

#[test]
fn a_shared_three_gibibytes_is_part_of_a_ten_gibibyte_total_in_any_order() {
    let mut observations = [
        ((1, [7; 16]), 7u64 << 30, 0),
        ((1, [3; 16]), 3u64 << 30, 0),
        ((1, [3; 16]), 3u64 << 30, 1),
        ((1, [3; 16]), 3u64 << 30, 2),
    ];
    for _ in 0..2 {
        let mut book = Book::default();
        for (id, len, root) in observations {
            book.record(id, len, &[root]);
        }
        assert_eq!(book.total(), 10 << 30);
        let groups = book.groups();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[1].roots, [0, 1, 2]);
        assert_eq!(groups[1].bytes, "3221225472");
        observations.reverse();
    }
}

#[test]
fn the_enumerated_prefix_is_charged_before_descending() {
    let tmp = TempDir::new("meter-nested");
    for root in ["one", "two"] {
        for branch in ["a", "b"] {
            let dir = tmp.subdir(&format!("{root}/{branch}"));
            fs::write(dir.join("item"), b"abc").unwrap();
        }
    }
    for limit in 1..=9 {
        ENUMERATED.set(0);
        let report = measure(
            vec![observed(&tmp.join("one"), 0), observed(&tmp.join("two"), 1)],
            &tmp,
            limit,
            || false,
        )
        .unwrap();
        assert_eq!(ENUMERATED.get(), report.visited, "limit={limit}");
        assert!(report.visited <= limit);
        if limit >= 8 {
            assert_eq!(report.bytes, "12");
            assert!(report.gaps.is_empty())
        } else {
            assert!(!report.gaps.is_empty());
        }
    }
}
#[test]
fn the_batch_and_radar_observe_the_same_volume() {
    let tmp = TempDir::new("meter-volume");
    let drive = tmp.path().to_str().unwrap().chars().next().unwrap();
    let r = measure(vec![observed(&tmp, 1)], &tmp, 100, || false).unwrap();
    let value = serde_json::to_value(&r).unwrap();
    let volume = crate::diskradar::volume_id(drive).unwrap();
    assert_eq!(value["mount"].as_str(), Some(volume.as_str()));
}

#[test]
fn a_size_conflict_marks_all_observing_roots_but_not_an_independent_empty_root() {
    for reverse in [false, true] {
        let tmp = TempDir::new("meter-content-change");
        let mut roots = Vec::new();
        let original = tmp.subdir("first").join("data");
        fs::write(&original, b"x").unwrap();
        for name in ["first", "second", "third", "empty"] {
            let dir = tmp.subdir(name);
            if name == "second" || name == "third" {
                fs::hard_link(&original, dir.join("alias")).unwrap();
            }
            roots.push(observed(&dir, 0));
        }
        if reverse {
            roots[..3].reverse();
        }
        let changed = std::cell::Cell::new(false);
        ENUMERATED.set(0);
        let batch = measure(roots, &tmp, 100, || {
            if ENUMERATED.get() == 2 && !changed.replace(true) {
                fs::write(&original, b"new bytes").unwrap();
            }
            false
        })
        .unwrap();
        assert!(changed.get());
        assert_eq!(batch.bytes, "0");
        assert!(batch.gaps.contains(&(None, "changed")));
        for index in 0..4 {
            assert_eq!(batch.gaps.contains(&(Some(index), "changed")), index < 3);
        }
    }
}
