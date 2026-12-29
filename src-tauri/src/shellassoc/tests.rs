#[cfg(windows)]
#[test]
fn compat_omissions_count_only_missing_targets_regardless_of_order() {
    let tmp = crate::test_support::TempDir::new("compat-values");
    let valid = tmp.join("installed.exe");
    std::fs::write(&valid, b"present").unwrap();
    for n in [RESULT_CAP, RESULT_CAP + 1] {
        let mut values: Vec<_> = (0..n)
            .map(|i| tmp.join(format!("missing-{i}.exe")).display().to_string())
            .collect();
        values.extend([valid.display().to_string(), "invalid".into()]);
        for _ in 0..2 {
            let report = diagnostics_tests::compatibility_fixture(values.clone());
            let items = report.orphans;
            let omitted = report.omitted;
            assert_eq!(items.len(), RESULT_CAP);
            assert_eq!(omitted as usize, n - RESULT_CAP);
            assert!(items.iter().all(|it| it.exe_path.contains("missing-")));
            values.reverse();
        }
    }
}

use super::*;

#[test]
fn command_orphan_judgement_rejects_env_unc_and_existing() {
    assert_eq!(
        orphan_command_exe(r#""C:\Gone\app.exe" "%*""#),
        Some(r"C:\Gone\app.exe".into())
    );
    assert_eq!(orphan_command_exe(r#""C:\Windows\explorer.exe""#), None);
    assert_eq!(orphan_command_exe(r#""\\server\share\app.exe""#), None);
    assert_eq!(orphan_command_exe(r#""%ProgramFiles%\x.exe""#), None);
    assert_eq!(orphan_command_exe(""), None);
}

#[test]
fn value_orphan_judgement_needs_a_local_missing_path() {
    assert_eq!(
        orphan_value_path(r"C:\Gone\app.exe"),
        Some(r"C:\Gone\app.exe".into())
    );
    assert_eq!(orphan_value_path(r"C:\Windows\explorer.exe"), None);
    assert_eq!(orphan_value_path("argon"), None);
}

fn orphan_command_exe(command: &str) -> Option<String> {
    let target = observe::direct(command, true).ok()?;
    (observe::Local.target(&target) == Some(false)).then_some(target)
}
fn orphan_value_path(raw: &str) -> Option<String> {
    let target = observe::direct(raw, false).ok()?;
    (observe::Local.target(&target) == Some(false)).then_some(target)
}
