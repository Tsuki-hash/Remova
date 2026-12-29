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
        self.values
            .get(&(key.into(), name.into()))
            .cloned()
            .transpose()
    }
    fn target(&self, path: &str) -> Option<bool> {
        if self.local {
            return observe::Local.target(path);
        }
        assert!(path.starts_with(r"C:\Fixture\"), "{path}");
        self.seen.borrow_mut().push(path.into());
        match path {
            NEW => Some(true),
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
