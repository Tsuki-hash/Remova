//! Exercises the scanner with a registry/filesystem adapter exposing reads only.
use super::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
const A: &str = "{EA421305-45AA-4122-9934-1E51BCE79A33}";
const B: &str = "{EA421305-45AA-4122-9934-1E51BCE79A34}";
const OLD: &str = r"C:\Fixture\Old.exe";
const NEW: &str = r"C:\Fixture\New.exe";

#[derive(Default)]
struct Fixture {
    stop_read: Option<(u32, usize)>,
    reads: std::cell::Cell<usize>,
    names: BTreeMap<String, Vec<String>>,
    values: BTreeMap<(String, String), Result<Value, &'static str>>,
    incomplete: Option<String>,
    reverse: bool,
    local: bool,
    seen: RefCell<Vec<String>>,
    owners: Owners,
}
impl Fixture {
    fn add(&mut self, root: &str, name: &str) {
        self.names.entry(root.into()).or_default().push(name.into())
    }
    fn put(&mut self, key: &str, name: &str, text: &str, identity: &str) {
        self.values.insert(
            (key.to_owned(), name.to_owned()),
            Ok(Value {
                text: text.into(),
                identity: Some(identity.into()),
            }),
        );
    }
    fn route(&mut self, view: &str, id: &str, cmd: &str, identity: &str) {
        let root = format!(r"{view}\Software\Classes");
        self.add(&root, id);
        let key = format!(r"{root}\{id}");
        self.put(&key, "URL Protocol", "", "");
        self.put(&format!(r"{key}\shell\open\command"), "", cmd, identity);
    }
    fn com(&mut self, clsid: &str, cmd: &str) -> String {
        let root = r"HKLM64\Software\Classes\CLSID";
        self.add(root, clsid);
        let key = format!(r"{root}\{clsid}");
        self.put(&format!(r"{key}\LocalServer32"), "", cmd, clsid);
        key
    }
    fn run(&self) -> ShellAssocScanResult {
        scan_with(self, |_| {})
    }
}
impl Probe for Fixture {
    fn names(
        &self,
        root: &str,
        _values: bool,
        _deadline: Instant,
    ) -> crate::regscan::Reading<String> {
        let mut items = self.names.get(root).cloned().unwrap_or_default();
        if self.reverse {
            items.reverse()
        }
        let stop = (self.incomplete.as_deref() == Some(root)).then_some(crate::regscan::Stop {
            at: items.len() as u32,
            reason: "denied",
        });
        crate::regscan::Reading { items, stop }
    }
    fn value(&self, key: &str, name: &str) -> Result<Option<Value>, &'static str> {
        self.reads.set(self.reads.get() + 1);
        if let Some((id, at)) = self.stop_read {
            if self.reads.get() == at {
                assert!(crate::scan_task::cancel(id).unwrap());
            }
        }
        self.values
            .get(&(key.into(), name.into()))
            .cloned()
            .transpose()
    }
    fn target(&self, path: &str) -> Option<bool> {
        if self.local {
            return observe::Local.target(path);
        }
        assert!(
            path.get(2..).is_some_and(|s| s.starts_with(r"\Fixture\")),
            "{path}"
        );
        self.seen.borrow_mut().push(path.into());
        match path {
            _ if path.eq_ignore_ascii_case(NEW) => Some(true),
            r"C:\Fixture\denied.exe" => None,
            _ => Some(false),
        }
    }
    fn owners(&self) -> Owners {
        self.owners.clone()
    }
}
#[test]
fn user_machine_conflicts_and_identity_backed_shared_views() {
    let mut f = Fixture::default();
    f.route("HKLM64", "machine", OLD, "machine");
    f.route("HKCU32", "user32", OLD, "user");
    f.route("HKCU", "Edit", OLD, "one");
    f.route("HKLM32", "edit", NEW, "two");
    f.route("HKLM32", "shared", OLD, "shared");
    f.route("HKLM64", "shared", OLD, "shared");
    let result = f.run();
    assert_eq!(result.orphans.len(), 3, "{result:?}");
    assert_eq!(result.counts.conflict, 1);
    assert_eq!(
        result
            .details
            .iter()
            .find(|d| d.entry == "shared")
            .unwrap()
            .origins
            .len(),
        2
    );
    let conflict = result
        .details
        .iter()
        .find(|d| d.status == "conflict")
        .unwrap();
    assert_eq!(conflict.origins.len(), 2);
    assert!(conflict.origins.iter().any(|o| o.target == NEW));
    assert!(conflict.origins.iter().any(|o| o.target == OLD));
    f.route("HKCU32", "machine", OLD, "other-record");
    assert_eq!(f.run().counts.missing, 4);
}
#[test]
fn local_server_activation_overrides_and_indirect_commands_are_never_probed() {
    for case in [
        "plain",
        "service",
        "argument",
        "conflict",
        "denied",
        "host",
        "network",
        "variable",
        "ambiguous",
        "present",
        "used",
    ] {
        let mut f = Fixture::default();
        let cmd = match case {
            "host" => r#""C:\Windows\System32\rundll32.exe" foo.dll"#,
            "network" => r#""\\never\probe\missing.exe" /Embedding"#,
            "variable" => r"%LOCALAPPDATA%\missing.exe",
            "ambiguous" => r"C:\Program Files\Missing.exe",
            "denied" => r"C:\Fixture\denied.exe",
            "argument" => r#""C:\Fixture\Old.exe" -Embedding"#,
            "present" => NEW,
            _ => OLD,
        };
        let key = f.com(A, cmd);
        match case {
            "service" => {
                f.put(&key, "AppID", B, "appid");
                f.put(
                    &format!(r"HKLM64\Software\Classes\AppID\{B}"),
                    "LocalService",
                    "service",
                    "svc",
                );
            }
            "conflict" => f.put(&format!(r"{key}\LocalServer32"), "ServerExecutable", NEW, A),
            "used" => {
                f.owners.images.insert(crate::inventory::normalized(OLD));
            }
            _ => {}
        }
        let result = f.run();
        let expected = match case {
            "plain" | "argument" => "missing",
            "present" => "present",
            "used" => "used",
            "conflict" => "conflict",
            _ => "unknown",
        };
        assert_eq!(result.details[0].status, expected, "{case}");
        assert_eq!(result.orphans.len(), usize::from(expected == "missing"));
        if matches!(
            case,
            "host" | "network" | "variable" | "ambiguous" | "service"
        ) {
            assert!(f.seen.borrow().is_empty(), "{case}")
        }
        println!(
            "activation {case} status={expected} local_metadata={}",
            f.seen.borrow().len()
        );
    }
}
#[test]
fn a_denied_value_or_partial_view_invalidates_only_its_related_claims() {
    let mut f = Fixture::default();
    f.route("HKCU", "edit", OLD, "old");
    f.route("HKLM32", "edit", NEW, "unreadable");
    f.values.insert(
        (
            r"HKLM32\Software\Classes\edit\shell\open\command".into(),
            String::new(),
        ),
        Err("denied"),
    );
    f.route("HKCU", "independent", OLD, "independent");
    f.com(A, OLD);
    let data = f.run();
    assert_eq!(data.counts.unknown, 1);
    assert_eq!(data.orphans.len(), 2);
    f.incomplete = Some(r"HKLM64\Software\Classes".into());
    let data = f.run();
    assert_eq!(data.orphans.len(), 1);
    assert_eq!(data.orphans[0].class, "com");
    assert!(data.sources.iter().any(|s| s.stop.is_some()));
}
#[test]
fn resolve_every_source_before_applying_independent_display_caps() {
    for reverse in [false, true] {
        for conflict in [false, true] {
            let mut f = Fixture {
                reverse,
                ..Default::default()
            };
            for n in 0..121 {
                let id = format!("link-{n:03}");
                f.route("HKCU", &id, OLD, &id)
            }
            f.com(A, OLD);
            if conflict {
                f.route("HKLM64", "link-120", NEW, "other");
            }
            let report = f.run();
            let src = report
                .sources
                .iter()
                .find(|s| s.view == "HKCU" && s.kind == "classes")
                .unwrap();
            let usage = serde_json::to_value(src).unwrap();
            assert_eq!(usage["displayed_by_status"]["missing"], 120);
            if conflict {
                assert_eq!(usage["displayed_by_status"]["conflict"], 1);
            }
            assert_eq!(usage["shared_missing"], 120);
            assert_eq!(src.shown, 120 + u32::from(conflict));
            assert_eq!(src.omitted, u32::from(!conflict));
            assert_eq!(report.orphans.len(), 121, "{reverse} {conflict}");
            assert!(report.orphans.iter().any(|r| r.class == "com"));
            assert_eq!(report.omitted, u32::from(!conflict));
            assert_eq!(report.counts.conflict, u32::from(conflict));
            assert_eq!(report.counts.missing, 122 - u32::from(conflict));
            if conflict {
                assert!(!report.orphans.iter().any(|r| r.key.contains("link-120")));
            }
            println!(
                "reverse={reverse} conflict={conflict} shown={} omitted={} counts={:?}",
                report.orphans.len(),
                report.omitted,
                report.counts
            );
        }
    }
}
#[test]
fn compatibility_store_and_open_with_keep_their_original_class_and_distinct_sources() {
    let mut f = Fixture::default();
    f.add(COMPAT, OLD);
    let root = r"HKCU\Software\Classes\Applications";
    f.add(root, "Missing.exe");
    f.put(
        &format!(r"{root}\Missing.exe\shell\open\command"),
        "",
        OLD,
        "app",
    );
    f.route("HKCU", "example", OLD, "protocol");
    let r = f.run();
    assert_eq!(r.counts.missing, 3);
    for class in ["applications", "compat_store", "url_protocol"] {
        assert!(r.orphans.iter().any(|row| row.class == class));
    }
}

pub(super) fn compatibility_fixture(values: Vec<String>) -> ShellAssocScanResult {
    let mut fixture = Fixture {
        local: true,
        ..Default::default()
    };
    fixture.names.insert(COMPAT.into(), values);
    fixture.run()
}

#[test]
fn late_match_in_another_view_prevents_a_false_orphan_even_outside_its_display_page() {
    let mut f = Fixture::default();
    f.route("HKCU", "example", OLD, "original");
    for index in 0..120 {
        let name = format!("alternate-{index:03}");
        f.route("HKLM32", &name, OLD, &name);
    }
    f.route("HKLM32", "example", NEW, "later");
    let data = f.run();
    assert_eq!(data.counts.missing, 120);
    assert_eq!(data.counts.conflict, 1);
    assert!(data.orphans.iter().all(|row| !row.key.contains("example")));
    let last = data
        .sources
        .iter()
        .find(|r| r.view == "HKLM32" && r.kind == "classes")
        .unwrap();
    assert_eq!((last.enumerated, last.targets), (121, 121));
    assert_eq!(last.shown, 120);
    assert_eq!(last.omitted, 0);
    assert_eq!(serde_json::to_value(last).unwrap()["merged"], 1);
}
#[test]
fn partial_progress_never_certifies_a_missing_target_or_uses_cached_results() {
    let mut f = Fixture::default();
    f.route("HKCU", "example", OLD, "original");
    let mut partial = 0;
    let r = scan_with(&f, |snapshot| {
        assert!(snapshot.orphans.is_empty());
        assert_eq!(snapshot.counts.unknown, 1);
        partial += 1;
    });
    assert_eq!(partial, 2);
    assert_eq!(r.counts.missing, 1);
    f.owners.incomplete = true;
    assert_eq!(f.run().counts.missing, 0);
    for _ in 0..20 {
        let id = crate::scan_task::begin().unwrap();
        let cancelled = crate::scan_task::run_scoped(id, "fixture-shell", || {
            scan_with(&f, |_| {
                crate::scan_task::cancel(id).unwrap();
            })
        });
        assert_eq!(cancelled.unwrap_err(), "scan:cancelled");
        assert!(crate::scan_task::progress(id).is_none());
    }
}

#[test]
fn shared_service_activation_in_another_view_vetoes_a_direct_missing_server() {
    let mut f = Fixture::default();
    let key = f.com(A, OLD);
    f.put(&key, "AppID", B, "app");
    f.put(
        &format!(r"HKCU\Software\Classes\AppID\{B}"),
        "LocalService",
        "service",
        "service",
    );
    let result = f.run();
    assert!(result.orphans.is_empty());
    assert_eq!(result.details[0].origins[0].reason, Some("service"));
    assert!(f.seen.borrow().is_empty());
}
#[test]
fn long_class_views_keep_the_read_prefix_without_claiming_absence() {
    for n in [9_999, 10_000, 10_001] {
        let read = crate::regscan::diagnostic_read(ENUM_LIMIT, |i| Ok((i < n).then_some(i)));
        assert_eq!(read.items.len(), (n.min(ENUM_LIMIT)) as usize);
        assert_eq!(read.stop.is_some(), n >= ENUM_LIMIT);
        println!(
            "input={n} observed={} next={:?}",
            read.items.len(),
            read.stop.map(|s| s.at)
        )
    }
}

#[test]
fn a_delegate_or_dde_without_a_command_vetoes_a_missing_target_in_other_views() {
    for (sub, name) in [(r"command", "DelegateExecute"), ("ddeexec", "")] {
        for reverse in [false, true] {
            let mut f = Fixture {
                reverse,
                ..Default::default()
            };
            let root = r"HKCU\Software\Classes";
            f.add(root, "editor.file");
            f.put(
                &format!(r"{root}\editor.file\shell\open\command"),
                "",
                OLD,
                "a",
            );
            let root = r"HKLM32\Software\Classes";
            f.add(root, "editor.file");
            f.put(
                &format!(r"{root}\editor.file\shell\open\{sub}"),
                name,
                A,
                "b",
            );
            let r = f.run();
            assert_eq!(r.counts.missing, 0);
            assert_eq!(r.counts.unknown, 1);
            assert_eq!(r.details[0].origins.len(), 2);
            assert!(r.details[0]
                .origins
                .iter()
                .any(|o| o.reason == Some("host")));
            assert_eq!(*f.seen.borrow(), [OLD]);
            f.values
                .remove(&(format!(r"{root}\editor.file\shell\open\{sub}"), name.into()));
            assert_eq!(f.run().counts.missing, 1);
        }
    }
}

#[test]
fn registration_display_icon_ownership_in_shell_diagnostics() {
    let plain = r"C:\Fixture\Brand Team\Old.exe";
    let comma = r"C:\Fixture\Brand, Team\Old.exe";

    for (case, path, icon, has_root) in [
        ("no_icon", comma, String::new(), false),
        (
            "different_directory",
            comma,
            r"C:\Fixture\Team\Old.exe,0".into(),
            false,
        ),
        ("index", plain, format!(r#""{plain}",0"#), false),
        ("directory", comma, String::new(), true),
        ("comma_no_index", comma, comma.into(), false),
        ("comma_index", comma, format!(r#""{comma}",0"#), false),
        ("comma_negative", comma, format!(r#""{comma}",-1"#), false),
    ] {
        let app = crate::apps::InstalledApp {
            name: "Fixture Editor".into(),
            version: "1".into(),
            publisher: "Fixture".into(),
            install_location: if has_root {
                r"C:\Fixture\Brand, Team".into()
            } else {
                String::new()
            },
            uninstall_string: r"C:\Fixture\Other\Uninstall.exe".into(),
            quiet_uninstall_string: String::new(),
            source: "HKCU".into(),
            registry_key: r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Fixture"
                .into(),
            estimated_size_kb: 1,
            install_date: String::new(),
            display_icon: icon,
        };
        let _inventory = crate::apps::inventory_test_support::use_source(move || {
            (
                vec![app.clone()],
                crate::scan_contract::ScanCompleteness::complete(),
            )
        });
        let mut f = Fixture {
            owners: observe::Local.owners(),
            ..Default::default()
        };
        f.route("HKCU", "edit", &format!(r#""{path}" "%1""#), "one");
        let report = f.run();
        assert_eq!(report.details.len(), 1);
        let origin = &report.details[0].origins[0];
        assert_eq!(origin.target, path);
        assert_eq!(origin.exists, Some(false));
        assert_eq!(f.seen.borrow().len(), 1);
        let result = (
            origin.referenced,
            report.counts.used,
            report.counts.missing,
            report.orphans.len(),
        );
        let used = !matches!(case, "different_directory" | "no_icon");
        let expected = if used {
            (true, 1, 0, 0)
        } else {
            (false, 0, 1, 1)
        };
        assert_eq!(result, expected, "{case}");

        // All four routes share the registration evidence and the metadata read.
        f.add(COMPAT, path);
        f.com(A, &format!(r#""{path}""#));
        let apps = r"HKCU\Software\Classes\Applications";
        f.add(apps, "Old.exe");
        f.put(
            &format!(r"{apps}\Old.exe\shell\open\command"),
            "",
            &format!(r#""{path}" "%1""#),
            "app",
        );
        f.seen.borrow_mut().clear();
        let combined = f.run();
        assert_eq!(combined.details.len(), 4);
        assert_eq!(f.seen.borrow().as_slice(), &[path]);
        assert_eq!(combined.counts.used, if used { 4 } else { 0 });
        assert_eq!(combined.orphans.len(), if used { 0 } else { 4 });
        f.route("HKLM32", "edit", NEW, "different");
        f.incomplete = Some(apps.into());
        let partial = f.run();
        assert_eq!(partial.counts.conflict, 1);
        assert_eq!(partial.counts.unknown, 1);
        assert_eq!(partial.counts.used, if used { 2 } else { 0 });
    }
}

#[test]
fn com_service_and_different_targets_are_both_observable() {
    for (service, conflict, expected) in [
        (false, false, "missing"),
        (true, false, "unknown"),
        (false, true, "conflict"),
        (true, true, "conflict"),
    ] {
        let mut f = Fixture::default();
        let key = f.com(A, OLD);
        if conflict {
            f.put(&format!(r"{key}\LocalServer32"), "ServerExecutable", NEW, A);
        }
        if service {
            f.put(&key, "AppID", B, "appid");
            f.put(
                &format!(r"HKLM64\Software\Classes\AppID\{B}"),
                "LocalService",
                "service",
                "svc",
            );
        }
        let report = f.run();
        assert_eq!(report.details.len(), 1);
        let row = &report.details[0];
        let evidence = &row.origins[0];
        assert_eq!(evidence.target, OLD);
        assert_eq!(evidence.alternate.as_deref(), conflict.then_some(NEW));
        if service {
            assert_eq!(evidence.reason, Some("service"));
        }
        assert_eq!(f.seen.borrow().len(), usize::from(!service && !conflict));
        assert_eq!(report.orphans.len(), usize::from(expected == "missing"));
        assert_eq!(
            row.status, expected,
            "service={service}, conflict={conflict}"
        );
        assert_eq!(report.counts.conflict, u32::from(conflict));
        assert_eq!(report.counts.unknown, u32::from(service && !conflict));
    }
}

#[test]
fn service_target_evidence_survives_cross_view_order_and_identical_paths() {
    for (path, alternate, expected) in [
        (OLD, NEW, "conflict"),
        (NEW, OLD, "conflict"),
        (OLD, r"C:\Fixture\OLD.EXE", "unknown"),
    ] {
        for view in ["HKCU32", "HKLM64"] {
            let mut f = Fixture::default();
            let key = f.com(A, path);
            f.put(
                &format!(r"{key}\LocalServer32"),
                "ServerExecutable",
                alternate,
                A,
            );
            f.put(&key, "AppID", B, "appid");
            f.put(
                &format!(r"{view}\Software\Classes\AppID\{B}"),
                "LocalService",
                "svc",
                B,
            );
            let report = f.run();
            let entry = &report.details[0];
            assert_eq!(entry.status, expected, "{view} {path} {alternate}");
            assert_eq!(entry.origins[0].reason, Some("service"));
            assert_eq!(entry.origins[0].alternate.is_some(), expected == "conflict");
            assert!(report.orphans.is_empty());
            assert!(f.seen.borrow().is_empty());
        }
    }
}

#[test]
fn com_read_errors_preserve_independent_target_evidence() {
    for fault in [
        "none",
        "service",
        "invalid",
        "denied",
        "default",
        "alternate",
    ] {
        let mut f = Fixture::default();
        let base = f.com(A, OLD);
        let local = format!(r"{base}\LocalServer32");
        f.put(&local, "ServerExecutable", NEW, A);
        f.put(
            &base,
            "AppID",
            if fault == "invalid" { "invalid" } else { B },
            "app",
        );
        let service = format!(r"HKCU32\Software\Classes\AppID\{B}");
        match fault {
            "service" => f.put(&service, "LocalService", "svc", "host"),
            "denied" => {
                f.values
                    .insert((service, "LocalService".into()), Err("denied"));
            }
            "default" => {
                f.values.insert((local, String::new()), Err("denied"));
            }
            "alternate" => {
                f.values
                    .insert((local, "ServerExecutable".into()), Err("denied"));
            }
            _ => {}
        }
        let result = f.run();
        let origin = &result.details[0].origins[0];
        let two = !matches!(fault, "default" | "alternate");
        assert_eq!(result.counts.conflict, u32::from(two), "{fault}");
        assert_eq!(result.counts.unknown, u32::from(!two));
        assert_eq!(origin.target, if fault == "default" { "" } else { OLD });
        assert_eq!(
            origin.alternate.as_deref(),
            (fault != "alternate").then_some(NEW)
        );
        assert_eq!(
            origin.reason,
            Some(match fault {
                "none" => "conflict",
                "service" => "service",
                "invalid" => "ambiguous",
                _ => "denied",
            })
        );
        let errors = result.sources.iter().map(|s| s.errors).sum::<u32>();
        assert_eq!(errors, u32::from(!matches!(fault, "none" | "service")));
        assert!(result.orphans.is_empty());
        assert!(f.seen.borrow().is_empty());
    }
}

#[test]
fn com_path_equality_uses_the_same_rules_within_and_across_views() {
    for (cmd, exe) in [
        (OLD, r"C:\Fixture\OLD.EXE"),
        (r"C:\Fixture\Édit.exe", r"C:\Fixture\édit.exe"),
    ] {
        for service in [false, true] {
            let mut f = Fixture::default();
            let key = f.com(A, cmd);
            f.put(&format!(r"{key}\LocalServer32"), "ServerExecutable", exe, A);
            if service {
                f.put(&key, "LocalService", "svc", "local");
            }
            let report = f.run();
            let row = &report.details[0];
            assert_eq!(row.status, if service { "unknown" } else { "missing" });
            assert_eq!(row.origins[0].alternate, None);
            assert_eq!(row.origins[0].reason, service.then_some("service"));
            assert_eq!(f.seen.borrow().len(), usize::from(!service));
        }
    }
}

#[test]
fn accepted_stop_skips_remaining_values_and_target_probes() {
    for com in [false, true] {
        let mut f = Fixture::default();
        if com {
            let base = f.com(A, OLD);
            f.put(&base, "AppID", B, "id");
        } else {
            f.route("HKCU", "alpha", OLD, "id");
        }
        assert_eq!(f.run().counts.missing, 1);
        let count = f.reads.get();
        assert!(count > 1);
        assert_eq!(f.seen.borrow().len(), 1);
        for at in 1..=count {
            let id = crate::scan_task::begin().unwrap();
            f.stop_read = Some((id, at));
            f.reads.set(0);
            f.seen.borrow_mut().clear();
            let result = crate::scan_task::run_scoped(id, "interrupted-shell", || f.run());
            assert_eq!(result.unwrap_err(), "scan:cancelled");
            assert!(crate::scan_task::progress(id).is_none());
            assert_eq!(f.reads.get(), at);
            assert!(f.seen.borrow().is_empty());
        }
    }
}

#[test]
fn direct_commands_survive_partial_observations_in_every_view() {
    for class in ["protocol", "application", "command"] {
        for (view, other) in [("HKCU", "HKLM32"), ("HKLM32", "HKCU")] {
            for mode in [
                "normal",
                "delegate",
                "dde",
                "unreadable",
                "limit",
                "classification",
            ] {
                if mode == "classification" && class == "application" {
                    continue;
                }
                for peer in [None, Some(OLD), Some(r"C:\Fixture\NEW.EXE")] {
                    let mut f = Fixture::default();
                    let mut add = |view: &str, cmd: &str| {
                        let sub = if class == "application" {
                            r"\Applications"
                        } else {
                            ""
                        };
                        let root = format!(r"{view}\Software\Classes{sub}");
                        f.add(&root, "edit");
                        let base = format!(r"{root}\edit");
                        if class == "protocol" {
                            f.put(&base, "URL Protocol", "", "type");
                        }
                        let open = format!(r"{base}\shell\open");
                        f.put(&format!(r"{open}\command"), "", cmd, view);
                        (base, open)
                    };
                    if let Some(target) = peer {
                        add(other, target);
                    }
                    let (base, open) = add(view, NEW);
                    let cmd = format!(r"{open}\command");
                    let fault = match mode {
                        "delegate" => Some((cmd, "DelegateExecute", "invalid")),
                        "dde" => Some((format!(r"{open}\ddeexec"), "", "denied")),
                        "limit" => Some((cmd, "DelegateExecute", "limit")),
                        "classification" => Some((base, "URL Protocol", "denied")),
                        "unreadable" => Some((cmd, "", "denied")),
                        _ => None,
                    };
                    if let Some((k, name, error)) = &fault {
                        f.values.insert((k.clone(), name.to_string()), Err(*error));
                    }
                    let r = f.run();
                    let origin = r
                        .details
                        .iter()
                        .flat_map(|d| &d.origins)
                        .find(|o| o.view == view)
                        .unwrap();
                    let known = mode != "unreadable";
                    let conflict = peer == Some(OLD) && known;
                    assert_eq!(
                        origin.target,
                        if known { NEW } else { "" },
                        "{class} {view} {mode}"
                    );
                    assert_eq!(r.counts.conflict, u32::from(conflict));
                    assert_eq!(
                        r.sources.iter().map(|s| s.errors).sum::<u32>(),
                        u32::from(fault.is_some())
                    );
                    if let Some((_, _, error)) = fault {
                        assert_eq!(origin.reason, Some(error));
                        assert_eq!(origin.exists, None);
                        assert!(!f.seen.borrow().iter().any(|s| s == NEW));
                        if !conflict {
                            assert_eq!(r.counts.unknown, 1);
                        }
                    }
                    if mode == "normal" && !conflict {
                        assert_eq!(r.counts.present, 1 + u32::from(peer.is_some()));
                    }
                    assert!(r.orphans.is_empty(), "{class} {view} {mode} {peer:?}");
                }
            }
        }
    }
}

#[test]
fn later_service_is_visible_despite_an_incomplete_appid_view() {
    for reverse in [false, true] {
        let mut f = Fixture::default();
        let key = f.com(A, OLD);
        f.put(&key, "AppID", B, "appid");
        let (bad, good) = if reverse {
            ("HKLM32", "HKCU")
        } else {
            ("HKCU", "HKLM32")
        };
        f.values.insert(
            (
                format!(r"{bad}\Software\Classes\AppID\{B}"),
                "LocalService".into(),
            ),
            Err("denied"),
        );
        f.put(
            &format!(r"{good}\Software\Classes\AppID\{B}"),
            "LocalService",
            "svc",
            "host",
        );
        let result = f.run();
        let row = &result.details[0];
        assert_eq!(row.origins[0].reason, Some("service"));
        assert_eq!(row.origins[0].target, OLD);
        assert_eq!(row.status, "unknown");
        assert!(result.sources.iter().any(|s| s.errors > 0));
        assert!(result.orphans.is_empty() && f.seen.borrow().is_empty());
    }
}

#[test]
fn owner_paths_resolve_local_variables_only_for_read_only_evidence() {
    for (field, pattern, expected) in [
        ("none", "", "missing"),
        ("dir", r"%SystemDrive%\Fixture\Brand, Team", "used"),
        ("icon", r"%SystemDrive%\Fixture\Brand, Team\Old.exe", "used"),
        (
            "ordinary",
            r"%SystemDrive%\Fixture\Brand, Team\Old.exe",
            "used",
        ),
        (
            "quiet",
            r"%SystemDrive%\Fixture\Brand, Team\Old.exe",
            "used",
        ),
        (
            "icon",
            r"%REMOVA_TEST_UNSET%\Fixture\Brand, Team\Old.exe",
            "unknown",
        ),
        ("icon", r"@:\Fixture\.\Brand, Team\Old.exe", "used"),
        ("ordinary", r"@:\Fixture\\Brand, Team\Old.exe", "used"),
        ("quiet", r"@:\Fixture\Brand, Team\.\Old.exe", "used"),
        ("dir", r"@:\Fixture\\.\Brand, Team", "used"),
        ("icon", r"@:\Fixture\Brand, Team\%IMAGE%.exe", "unknown"),
        ("dir", r"@:\Fixture\Brand, %EDITION%", "unknown"),
        ("dir", r"@:\Fixture\%DIR%", "unknown"),
        (
            "icon",
            r"@:\Fixture\%BRAND%, %EDITION%\O%REST%.exe",
            "unknown",
        ),
        ("icon", r"@:\Fixture\Other\%VAR%\Old.exe", "missing"),
        ("icon", r"@:\Fixture\Brand, %VAR%\Old.dll", "missing"),
        ("dir", r"@:\Fixture\Other%BRAND%", "missing"),
        ("dir", r"@:\Fixture\Brand", "missing"),
    ] {
        let drive = std::env::var("SystemDrive").unwrap();
        let path = format!(r"{drive}\Fixture\Brand, Team\Old.exe");
        let image = pattern.replace("@:", &drive);
        let app = crate::apps::InstalledApp {
            name: "Fixture Editor".into(),
            version: "1".into(),
            publisher: "Fixture".into(),
            install_location: if field == "dir" {
                image.clone()
            } else {
                String::new()
            },
            uninstall_string: if field == "ordinary" {
                format!(r#""{image}" /remove"#)
            } else {
                String::new()
            },
            quiet_uninstall_string: if field == "quiet" {
                format!(r#""{image}" /S"#)
            } else {
                String::new()
            },
            source: "HKCU".into(),
            registry_key: r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Fixture"
                .into(),
            estimated_size_kb: 1,
            install_date: String::new(),
            display_icon: if field == "icon" {
                format!(r#""{image}",-1"#)
            } else {
                String::new()
            },
        };

        let _inventory = crate::apps::inventory_test_support::use_source(move || {
            (
                vec![app.clone()],
                crate::scan_contract::ScanCompleteness::complete(),
            )
        });
        let mut f = Fixture {
            owners: observe::Local.owners(),
            ..Default::default()
        };
        f.route("HKCU", "edit", &format!(r#""{path}" "%1""#), "route");
        f.add(COMPAT, &path);
        f.com(A, &format!(r#""{path}""#));
        let apps = r"HKCU\Software\Classes\Applications";
        f.add(apps, "Old.exe");
        f.put(
            &format!(r"{apps}\Old.exe\shell\open\command"),
            "",
            &format!(r#""{path}""#),
            "app",
        );
        f.route("HKCU", "unrelated", OLD, "other");
        let r = f.run();
        assert_eq!(r.details.len(), 5);
        assert_eq!(
            (
                r.counts.missing,
                r.counts.unknown,
                r.counts.used,
                r.orphans.len()
            ),
            match expected {
                "used" => (1, 0, 4, 1),
                "unknown" => (1, 4, 0, 1),
                _ => (5, 0, 0, 5),
            },
            "{field}: {pattern}"
        );
        f.route("HKLM32", "edit", NEW, "peer");
        assert_eq!(f.run().counts.conflict, 1);
    }
}
#[test]
fn incomplete_owner_sources_explain_their_view_and_keep_the_conflict() {
    for view in ["HKCU", "HKLM32", "HKLM64"] {
        let _inventory = crate::apps::inventory_test_support::use_source(move || {
            (
                vec![],
                crate::scan_contract::ScanCompleteness::failed(view.into()),
            )
        });
        let mut f = Fixture {
            owners: observe::Local.owners(),
            ..Default::default()
        };
        f.route("HKCU", "other", OLD, "other");
        f.route("HKCU", "edit", OLD, "one");
        f.route("HKLM32", "edit", NEW, "two");
        let r = f.run();
        assert_eq!(r.counts.unknown, 1);
        assert_eq!(r.counts.conflict, 1);
        assert!(r.orphans.is_empty());
        assert!(r.sources.iter().any(|s| s.view == view
            && s.kind == "installations"
            && s.stop.is_some_and(|stop| stop.reason == "unreadable")));
    }
}
