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
