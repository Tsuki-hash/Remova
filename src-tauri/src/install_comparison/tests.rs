use super::*;
use crate::test_support::TempDir;
fn app(root: &Path) -> InstalledApp {
    InstalledApp {
        name: "Acme Editor".into(),
        version: "4.2.0".into(),
        publisher: "Vendor".into(),
        install_location: root.display().to_string(),
        uninstall_string: "private command".into(),
        quiet_uninstall_string: String::new(),
        source: "HKCU".into(),
        registry_key: r"HKCU\Uninstall\Editor".into(),
        estimated_size_kb: 0,
        install_date: String::new(),
        display_icon: String::new(),
    }
}
fn full() -> ScanCompleteness {
    ScanCompleteness {
        roots_scanned: 4,
        ..Default::default()
    }
}
fn check(rows: &[InstalledApp], exe: &Path) -> Comparison {
    resolve(
        rows,
        &IgnoreList::default(),
        full(),
        None,
        exe.to_str(),
        |_| true,
    )
    .unwrap()
}
#[test]
fn path_boundary_proven_twins_and_shared_identity() {
    let dir = TempDir::new("install_compare");
    let root = dir.subdir("Viewer");
    let child = dir.subdir("Viewer/sub");
    let exe = child.join("acme.exe");
    std::fs::write(&exe, []).unwrap();
    let primary = app(&root);
    let mut other = app(&dir.subdir("View"));
    other.source = "HKLM64".into();
    other.version = "3.8.1".into();
    other.registry_key = r"HKLM64\Uninstall\Editor".into();
    let view = check(&[other.clone(), primary.clone()], &exe);
    assert_eq!(view.state, "matched");
    assert_eq!(view.installs[0].version, "4.2.0");
    assert_eq!(view.installs[1].relation, "other");
    assert!(!serde_json::to_string(&view)
        .unwrap()
        .contains("private command"));
    assert_eq!(
        check(std::slice::from_ref(&other), &exe).state,
        "unregistered"
    );
    other.install_location = child.display().to_string();
    assert_eq!(
        check(&[other.clone(), primary.clone()], &exe).state,
        "ambiguous"
    );
    other.install_location = primary.install_location.clone();
    assert_eq!(check(&[other.clone(), primary], &exe).state, "ambiguous");
    let mut twin = other.clone();
    twin.source = "HKLM32".into();
    twin.registry_key = r"HKLM32\Uninstall\Editor".into();
    for rows in [[other.clone(), twin.clone()], [twin.clone(), other.clone()]] {
        let v = check(&rows, &exe);
        assert_eq!(v.installs.len(), 1);
        assert_eq!(v.state, "matched");
    }
    twin.registry_key.push('2');
    let view = check(&[other, twin], &exe);
    assert_eq!(view.state, "ambiguous");
    assert!(view.app_key.is_none());
}
#[test]
fn hidden_owners_missing_roots_host_and_unverified_source_never_grant_a_target() {
    let dir = TempDir::new("install_unknown");
    let root = dir.subdir("Editor");
    let exe = root.join("viewer.exe");
    std::fs::write(&exe, []).unwrap();
    let a = app(&root);
    let mut b = a.clone();
    b.name = "HiddenProduct".into();
    let rules = IgnoreList {
        names: vec![b.name.clone()],
        ..Default::default()
    };
    let v = resolve(
        &[a.clone(), b.clone()],
        &rules,
        full(),
        None,
        exe.to_str(),
        |_| true,
    )
    .unwrap();
    assert_eq!(v.state, "ambiguous");
    assert!(v.hidden_conflict);
    assert!(!serde_json::to_string(&v).unwrap().contains("HiddenProduct"));
    b.name.clear();
    assert!(check(&[a.clone(), b.clone()], &exe).hidden_conflict);
    b.install_location.clear();
    b.display_icon = format!("\"{}\",0", exe.display());
    assert_eq!(check(&[a.clone(), b], &exe).state, "ambiguous");
    let rows = std::slice::from_ref(&a);
    let v = resolve(
        rows,
        &rules,
        ScanCompleteness::partial(3, vec!["Store".into()]),
        None,
        exe.to_str(),
        |_| true,
    )
    .unwrap();
    assert_eq!(v.state, "unknown");
    assert_eq!(
        resolve(rows, &rules, full(), None, exe.to_str(), |_| false)
            .unwrap()
            .state,
        "unknown"
    );
    for name in [
        "msedgewebview2.exe",
        "chrome.exe",
        "wscript.exe",
        "ShellExperienceHost.exe",
        "GameLauncher.exe",
    ] {
        let host = root.join(name);
        std::fs::write(&host, []).unwrap();
        assert_eq!(check(rows, &host).state, "host_only");
    }
}
#[test]
fn selection_performance_and_attribution() {
    let dir = TempDir::new("match_p95");
    let root = dir.subdir("Editor");
    let exe = root.join("editor.exe");
    std::fs::write(&exe, []).unwrap();
    let mut rows = vec![app(&root)];
    for i in 1..500 {
        let mut a = app(&dir.subdir(&format!("other{i}")));
        a.registry_key.push_str(&i.to_string());
        a.name.push_str(&i.to_string());
        rows.push(a);
    }
    let _ = check(&rows, &exe);
    let mut timings = Vec::new();
    for _ in 0..30 {
        let start = std::time::Instant::now();
        assert_eq!(check(&rows, &exe).state, "matched");
        timings.push(start.elapsed());
    }
    timings.sort();
    eprintln!(
        "500 rows, 30/30 unique (real directory IDs), nearest-rank P50/P95/max: {:?}/{:?}/{:?}",
        timings[14], timings[28], timings[29]
    );
    let view = resolve(
        &rows,
        &IgnoreList::default(),
        full(),
        Some(&rows[0]),
        None,
        |_| true,
    )
    .unwrap();
    assert_eq!(view.installs.len(), 1);
    assert_eq!(view.installs[0].relation, "selected");
}
