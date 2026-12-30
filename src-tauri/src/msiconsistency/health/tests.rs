use super::*;
use crate::apps::{BrokenKey, BROKEN_INSTALL_MISSING_DIR};
const A: &str = "{593674B6-8B0D-4E23-8413-6B0E0DA19552}";
const B: &str = "{11111111-2222-3333-4444-555555555555}";

fn app(code: &str, source: &str) -> InstalledApp {
    InstalledApp {
        name: "Same".into(),
        publisher: "Publisher".into(),
        source: source.into(),
        registry_key: format!(r"{source}\Uninstall\{code}"),
        version: "1".into(),
        install_location: r"C:\Fixture\Missing".into(),
        uninstall_string: format!("msiexec /X{code}"),
        quiet_uninstall_string: String::new(),
        install_date: String::new(),
        estimated_size_kb: 0,
        display_icon: String::new(),
    }
}
fn broken(app: &InstalledApp) -> BrokenInstall {
    BrokenInstall {
        app: app.clone(),
        guid: A.to_lowercase(),
        reason: BROKEN_INSTALL_MISSING_DIR.into(),
        cleanup: Some(vec![BrokenKey {
            path: app.registry_key.clone(),
            stamp: "284".into(),
        }]),
        retry_stamp: None,
        observing: false,
    }
}
fn view(codes: &[&str], ok: bool) -> Collected<String> {
    Collected {
        rows: codes.iter().map(|x| x.to_string()).collect(),
        failures: if ok { vec![] } else { vec!["denied".into()] },
    }
}
fn project(
    rows: Vec<InstalledApp>,
    inventory_ok: bool,
    keys: Collected<String>,
    db: Collected<String>,
    items: &[BrokenInstall],
) -> Vec<Product> {
    let raw = Collected {
        rows,
        failures: if inventory_ok {
            vec![]
        } else {
            vec!["HKCU".into()]
        },
    };
    let facts = Facts::read(raw, Some(&Default::default()), |_| Some(false));
    facts.join(&keys, &db, items)
}

#[test]
fn case_normalization_keeps_missing_folder_and_independent_reasons_and_exact_action() {
    let app = app(A, "HKLM64");
    let items = vec![broken(&app)];
    let out = project(vec![app], true, view(&[], true), view(&[A], true), &items);
    assert_eq!(out.len(), 1);
    let r = &out[0];
    assert_eq!(r.code, A);
    assert_eq!(r.sources, [Some(true), Some(false), Some(true)]);
    assert_eq!(r.records[0].exists, Some(false));
    assert_eq!(r.action, Some(0));
    assert_eq!(
        items[r.action.unwrap()].cleanup.as_ref().unwrap()[0].stamp,
        "284"
    );
    assert_eq!(r.reasons, vec!["missing_location", "missing_key"]);
}
#[test]
fn same_names_different_products_and_duplicate_contexts_never_inherit_an_action() {
    let first = app(A, "HKLM64");
    let items = vec![broken(&first)];
    for other in ["HKCU", "HKLM32"] {
        let out = project(
            vec![first.clone(), app(A, other), app(B, "HKCU")],
            true,
            view(&[A], true),
            view(&[A, B], true),
            &items,
        );
        assert_eq!(out.len(), 2);
        let row = out.iter().find(|r| r.code == A).unwrap();
        assert_eq!(row.records.len(), 2);
        assert!(row.conflict && row.action.is_none());
        assert!(out.iter().all(|r| r.action.is_none()));
        assert!(row.records.iter().any(|r| r.source == other));
    }
}
#[test]
fn partial_sources_keep_observations_but_never_prove_absence() {
    for which in 0..3 {
        let mut flags = [true; 3];
        flags[which] = false;
        let out = project(
            vec![app(A, "HKCU")],
            flags[0],
            view(if which == 1 { &[A] } else { &[B] }, flags[1]),
            view(if which == 2 { &[A] } else { &[B] }, flags[2]),
            &[],
        );
        assert_eq!(
            out.iter().find(|r| r.code == A).unwrap().sources[which],
            Some(true)
        );
        assert_eq!(
            out.iter().find(|r| r.code == B).unwrap().sources[which],
            None
        );
        assert!(out.iter().all(|r| r.action.is_none()));
    }
    for only_key in [true, false] {
        let mut key = view(&[], true);
        let mut db = view(&[], true);
        if only_key {
            key.rows.push(A.into())
        } else {
            db.rows.push(A.into())
        }
        let out = project(vec![], true, key, db, &[]);
        assert_eq!(
            out[0].sources,
            [Some(false), Some(only_key), Some(!only_key)]
        );
        assert!(out[0].action.is_none() && out[0].records.is_empty());
    }
}
#[test]
fn interruptions_keep_the_prefix_and_report_the_position_in_every_view() {
    for at in [0, 1, 7, 89] {
        let read = crate::regscan::diagnostic_read(100, |n| {
            if n == at {
                Err("denied")
            } else {
                Ok(Some(format!("key{n}")))
            }
        });
        assert_eq!(read.items.len(), at as usize);
        assert_eq!(read.stop.unwrap().at, at);
        let read = super::super::database_read(|n| {
            if n == at {
                Err("denied")
            } else {
                Ok(Some(A.into()))
            }
        });
        assert_eq!(read.items.len(), at as usize);
        assert_eq!(read.stop.unwrap().at, at);
    }
}
#[test]
fn hidden_unresolved_and_maintenance_rows_do_not_grant_access() {
    let mut row = app(A, "HKLM64");
    row.uninstall_string = format!("msiexec /I{A}");
    let mut other = app(B, "HKCU");
    other.name.clear();
    let raw = Collected::complete(vec![row, other]);
    for rules in [None, Some(crate::ignore::IgnoreList::default())] {
        let facts = Facts::read(raw.clone(), rules.as_ref(), |_| None);
        let out = facts.join(&view(&[A, B], true), &view(&[A, B], true), &[]);
        assert_eq!(out.len(), 2);
        for product in out {
            assert!(product.action.is_none());
            assert_eq!(product.hidden, rules.is_none());
            assert_eq!(product.records[0].exists, None);
            if rules.is_none() {
                assert!(product.records[0].key.is_empty() && product.records[0].name.is_empty());
            }
        }
    }
}

#[test]
fn missing_scope_details_never_prove_an_absent_record() {
    use crate::scan_contract::ScanCompleteness;
    let raw = super::super::uninstall_inventory((vec![], ScanCompleteness::partial(1, vec![])));
    let facts = Facts::read(raw, None, |_| None);
    let result = facts.join(&view(&[A], true), &view(&[], true), &[]);
    assert_eq!(result[0].sources, [None, Some(true), Some(false)]);
}
#[test]
fn duplicate_views_never_supply_a_stamp_or_action_to_a_different_app() {
    let mut stale = app(A, "HKLM64");
    stale.version = "2".into();
    let out = project(
        vec![app(A, "HKLM64")],
        true,
        view(&[A], true),
        view(&[A], true),
        &[broken(&stale)],
    );
    assert_eq!(out[0].action, None);
}

#[test]
#[ignore = "serial timing sample over synthetic desktop registration rows"]
fn combined_diagnosis_uses_a_single_inventory_and_keeps_both_views() {
    use std::time::Instant;
    let mut records = vec![];
    let mut keys = vec![];
    for n in 0..2000 {
        let id = format!("{{ABCDEF00-1111-2222-3333-{n:012}}}");
        let mut product = app(&id, "HKLM64");
        product.install_location = format!(r"C:\Generated\{n}");
        records.push(product);
        keys.push(id);
    }
    let raw = Collected::complete(records);
    let known = Collected::complete(keys);
    let pending = view(&[], false);
    let mut timings = vec![];
    let mut first = vec![];
    for round in 0..=20 {
        let mut reads = 0;
        let started = Instant::now();
        let facts = Facts::read(raw.clone(), Some(&Default::default()), |path| {
            reads += 1;
            Some(path.rsplit('\\').next().unwrap().parse::<usize>().unwrap() >= 200)
        });
        assert_eq!(reads, 2000);
        let early = facts.join(&pending, &pending, &[]);
        let ready = started.elapsed().as_micros();
        assert!(early.iter().all(|r| r.sources == [Some(true), None, None]));
        let partial = facts.join(&known, &pending, &[]);
        assert_eq!(partial.len(), 2000);
        let result = facts.join(&known, &known, &[]);
        assert_eq!(result.len(), 2000);
        assert_eq!(
            result
                .iter()
                .filter(|r| r.reasons.contains(&"missing_location"))
                .count(),
            200
        );
        if round > 0 {
            timings.push(started.elapsed().as_micros());
            first.push(ready);
        }
    }
    println!("health rows=2000 missing=200 early_us={first:?} completed_us={timings:?}");
}

#[test]
fn malformed_switches_only_veto_the_product_they_claim() {
    let current = app(A, "HKLM64");
    for (id, complete, action) in [(B, true, Some(0)), (A, true, None), (B, false, None)] {
        let mut peer = app(id, "HKCU");
        peer.uninstall_string.push_str(" TRANSFORMS=x.mst");
        let list = project(
            vec![current.clone(), peer],
            complete,
            view(&[A, B], true),
            view(&[A, B], true),
            &[broken(&current)],
        );
        assert_eq!(
            list.iter().find(|r| r.code == A).unwrap().action,
            action,
            "{id}"
        );
        assert!(list.iter().all(|r| r.code == A || r.action.is_none()));
    }
}

#[test]
fn cancelled_health_pass_does_not_begin_another_eligibility_lookup() {
    let id = crate::scan_task::begin().unwrap();
    let observed = std::cell::Cell::new(false);
    let result = crate::scan_task::run(id, || {
        assert!(crate::scan_task::cancel(id).unwrap());
        let row = broken(&app(A, "HKLM64"));
        let _ = crate::apps::scope_for_test(
            &row,
            std::slice::from_ref(&row.app),
            &ScanCompleteness::complete(),
            &|_| {
                observed.set(true);
                Err("unexpected lookup".into())
            },
        );
    });
    assert!(result.is_err());
    assert!(!observed.get());
}

#[test]
fn retry_stops_before_context_queries_when_a_peer_read_is_cancelled() {
    use crate::msi_target::lookup_probe::{CALLS, NEXT};
    let item = app(A, "HKLM64");
    let two = vec![item.clone(), app(B, "HKCU"), app(B, "HKLM32")];
    for cancel in [true, false] {
        let task = crate::scan_task::begin().unwrap();
        NEXT.set(cancel.then_some(task));
        CALLS.set(Some(0));
        let result = crate::scan_task::run(task, || crate::msi_target::verify(&item, Some(&two)));
        assert_eq!(CALLS.take(), Some(usize::from(!cancel)));
        assert_eq!(result.is_ok_and(|r| r.is_ok()), !cancel);
    }
}

#[test]
fn immutable_product_claims_are_parsed_once_for_both_action_checks() {
    use crate::msi_target::{self, lookup_probe};
    let rows = (0..32)
        .map(|n| app(&format!("{{593674B6-8B0D-4E23-8413-{n:012}}}"), "HKLM64"))
        .collect::<Vec<_>>();
    lookup_probe::CALLS.set(Some(0));
    lookup_probe::PARSED.set(0);
    let coverage = crate::scan_contract::ScanCompleteness::complete();
    let snapshot = msi_target::Snapshot::new(&rows);
    assert_eq!(lookup_probe::PARSED.get(), 0);
    for row in rows.iter().take(8) {
        let mut record = broken(row);
        record.guid = row.registry_key.rsplit('\\').next().unwrap().to_owned();
        let called = std::cell::Cell::new(false);
        let _ = apps::preview_scope(&record, &snapshot, &coverage, &|_| {
            called.set(true);
            Ok(vec![])
        });
        assert!(called.get());
        assert!(snapshot.permits_retry(row));
    }
    let calls = lookup_probe::CALLS.take();
    let parses = lookup_probe::PARSED.get();
    println!(
        "registrations={} eligible=8 context={calls:?} parses={parses}",
        rows.len()
    );
    assert_eq!(calls, Some(8));
    assert_eq!(parses, rows.len());
}

#[test]
fn snapshot_competitors_match_fresh_checks_including_hidden_and_invalid_claims() {
    use crate::msi_target::{self, lookup_probe};
    let target = app(A, "HKLM64");
    let record = broken(&target);
    let coverage = ScanCompleteness::complete();
    for change in [
        "none",
        "missing",
        "identical",
        "view",
        "quiet",
        "key",
        "invalid",
        "different",
        "different-invalid",
        "other-same-key",
    ] {
        let mut rows = vec![target.clone()];
        let mut other = app(B, "HKCU");
        match change {
            "missing" => rows.clear(),
            "identical" => other = target.clone(),
            "view" => other = app(A, "HKLM32"),
            "key" => other.registry_key = format!(r"HKCU\Uninstall\{A}"),
            "quiet" => {
                other.name.clear();
                other.quiet_uninstall_string = format!("msiexec /x {A}");
            }
            "invalid" => other.uninstall_string = format!("msiexec /x {A} TRANSFORMS=x.mst"),
            "different-invalid" => other.uninstall_string.push_str(" TRANSFORMS=x.mst"),
            "other-same-key" => other.registry_key = target.registry_key.to_lowercase(),
            _ => {}
        }
        if change != "none" {
            rows.push(other);
        }
        let snapshot = msi_target::Snapshot::new(&rows);
        lookup_probe::CALLS.set(Some(0));
        let retry = snapshot.permits_retry(&target);
        assert_eq!(
            retry,
            msi_target::verify(&target, Some(&rows)).is_ok(),
            "{change}"
        );
        lookup_probe::CALLS.set(None);
        let can_lookup = |read: bool| {
            let probed = std::cell::Cell::new(false);
            let lookup = |_: &BrokenInstall| {
                probed.set(true);
                Err("stop before registry".to_string())
            };
            let _ = if read {
                apps::preview_scope(&record, &snapshot, &coverage, &lookup)
            } else {
                apps::scope_for_test(&record, &rows, &coverage, &lookup)
            };
            probed.get()
        };
        assert_eq!(can_lookup(true), can_lookup(false), "{change}");
        assert_eq!(
            can_lookup(true),
            matches!(change, "none" | "different" | "different-invalid"),
            "{change}"
        );
    }
}

#[test]
fn diagnosis_limits_competitor_parsing_to_the_current_inventory() {
    use crate::msi_target::{lookup_probe, Snapshot};
    let rows = (0..2000)
        .map(|n| app(&format!("{{593674B6-8B0D-4E23-8413-{n:012}}}"), "HKLM64"))
        .collect::<Vec<_>>();
    let target = &rows[0];
    lookup_probe::CALLS.set(Some(0));
    lookup_probe::PARSED.set(0);
    let snapshot = Snapshot::new(&rows);
    let now = std::time::Instant::now();
    for row in rows.iter().take(200) {
        let code = row.registry_key.rsplit('\\').next().unwrap();
        assert!(snapshot.permits_removal(row, code));
        assert!(snapshot.permits_retry(row));
    }
    println!(
        "2000 registrations, 200 candidates, 400 decisions, {} parses, elapsed={:?}",
        lookup_probe::PARSED.get(),
        now.elapsed()
    );
    assert_eq!(lookup_probe::CALLS.take(), Some(200));
    assert_eq!(lookup_probe::PARSED.get(), rows.len());
    // An independently acquired inventory must not reuse those decisions.
    let mut next = rows.clone();
    next.push(app(
        target.registry_key.rsplit('\\').next().unwrap(),
        "HKCU",
    ));
    let changed = Snapshot::new(&next);
    assert!(!changed.permits_retry(target));
    assert!(!changed.permits_removal(target, target.registry_key.rsplit('\\').next().unwrap()));
    let task = crate::scan_task::begin().unwrap();
    lookup_probe::CALLS.set(Some(0));
    lookup_probe::PARSED.set(0);
    lookup_probe::NEXT.set(Some(task));
    let result = crate::scan_task::run(task, || Snapshot::new(&rows).permits_retry(target));
    assert!(result.is_err());
    assert_eq!(lookup_probe::PARSED.get(), 1);
    assert_eq!(lookup_probe::CALLS.take(), Some(0));
}

#[test]
fn inventory_cancellation_precedes_rules_and_preview() {
    let tmp = crate::test_support::TempDir::new("health-rules");
    crate::ignore::with_test_ignore_path(tmp.join("rules.json"), || {
        crate::ignore::save(&Default::default()).unwrap();
        for mode in ["task", "coverage", "live"] {
            let id = crate::scan_task::begin().unwrap();
            let _mock = crate::apps::inventory_test_support::use_source(move || {
                if mode == "task" {
                    assert!(crate::scan_task::cancel(id).unwrap());
                }
                (
                    vec![],
                    if mode == "live" {
                        ScanCompleteness::complete()
                    } else {
                        ScanCompleteness::cancelled(0)
                    },
                )
            });
            let before = crate::ignore::PARSES.get();
            let mut events = 0;
            let _ = crate::scan_task::run(id, || {
                check(id, |_| {
                    events += 1;
                    assert!(crate::scan_task::cancel(id).unwrap());
                })
            });
            assert!(crate::scan_task::progress(id).is_none());
            assert_eq!(
                (crate::ignore::PARSES.get() - before, events),
                if mode == "live" { (1, 1) } else { (0, 0) },
                "{mode}"
            );
        }
    });
}

#[test]
fn malformed_registrations_are_separate_from_read_errors() {
    let tmp = crate::test_support::TempDir::new("health-sources");
    crate::ignore::with_test_ignore_path(tmp.join("rules.json"), || {
        for failed in [false, true] {
            let id = crate::scan_task::begin().unwrap();
            let _mock = crate::apps::inventory_test_support::use_source(move || {
                let mut rows = vec![];
                for view in ["HKCU", "HKLM64", "HKLM32"] {
                    for i in 0..3 {
                        let mut row = app(if i == 1 { B } else { A }, view);
                        row.install_location.clear();
                        if i == 1 || (view == "HKLM32" && i != 1) {
                            row.uninstall_string.push_str(" TRANSFORMS=x.mst");
                        }
                        rows.push(row);
                    }
                }
                (
                    rows,
                    if failed {
                        ScanCompleteness::failed("HKCU".into())
                    } else {
                        ScanCompleteness::complete()
                    },
                )
            });
            let mut preview = None;
            let _ = crate::scan_task::run(id, || {
                check(id, |h| {
                    preview = Some(h);
                    assert!(crate::scan_task::cancel(id).unwrap());
                })
            });
            let h = preview.unwrap();
            assert_eq!(h.sources.len(), 3);
            for s in h.sources {
                let json = serde_json::to_value(&s).unwrap();
                assert_eq!(s.observed, 3);
                assert_eq!(s.stop.is_some(), failed && s.view == "HKCU");
                let expected = if s.view == "HKLM32" {
                    vec![1, 2, 3]
                } else {
                    vec![2]
                };
                assert_eq!(json["invalid_rows"], serde_json::json!(expected));
            }
        }
    });
}
