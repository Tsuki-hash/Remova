//! Ignore-list rules: read, mutate, suggest, apply.

use crate::ignore;

#[tauri::command]
pub async fn load_ignore() -> Result<ignore::IgnoreList, String> {
    super::settings_io(ignore::load_checked).await
}

/// The UI may retain a report after the installation left the inventory.
/// Resolve only against the current saved rules. Never return expanded paths.
fn visibility_projection(paths: &[String], expected: &[String]) -> Result<Vec<bool>, String> {
    if paths.len() > 256
        || paths
            .iter()
            .any(|value| value.len() > 32_768 || value.contains('\0'))
    {
        return Err("inventory:rules".into());
    }
    let rules = ignore::load_checked()?;
    if rules.paths != expected {
        return Err("inventory:rules".into());
    }
    Ok(paths
        .iter()
        .map(|path| ignore::is_path_ignored(&rules, path))
        .collect())
}

#[tauri::command]
pub async fn ignored_path_flags(
    paths: Vec<String>,
    expected: Vec<String>,
) -> Result<Vec<bool>, String> {
    super::settings_io(move || visibility_projection(&paths, &expected)).await
}

#[tauri::command]
pub async fn ignore_publisher(name: String) -> Result<ignore::IgnoreList, String> {
    super::settings_io(move || ignore::add_publisher(&name)).await
}

#[tauri::command]
pub async fn ignore_app_name(name: String) -> Result<ignore::IgnoreList, String> {
    super::settings_io(move || ignore::add_name(&name)).await
}

#[tauri::command]
pub async fn unignore_publisher(name: String) -> Result<ignore::IgnoreList, String> {
    super::settings_io(move || ignore::remove_publisher(&name)).await
}

#[tauri::command]
pub async fn unignore_app_name(name: String) -> Result<ignore::IgnoreList, String> {
    super::settings_io(move || ignore::remove_name(&name)).await
}

#[tauri::command]
pub async fn unignore_path(path: String) -> Result<ignore::IgnoreList, String> {
    super::settings_io(move || ignore::remove_path(&path)).await
}

/// Rule-based ignore suggestions from leftover paths (shared runtimes).
#[tauri::command]
pub async fn suggest_ignore_rules(
    publisher: String,
    paths: Vec<String>,
) -> Result<Vec<ignore::IgnoreSuggestion>, String> {
    super::settings_io(move || ignore::suggest_from_leftovers(&publisher, &paths)).await
}

#[tauri::command]
pub async fn apply_ignore_suggestions(
    suggestions: Vec<ignore::IgnoreSuggestion>,
    expected: Option<ignore::IgnoreList>,
) -> Result<ignore::IgnoreList, String> {
    super::settings_io(move || ignore::apply_suggestions(&suggestions, expected.as_ref())).await
}

#[cfg(test)]
mod tests {
    use tauri::async_runtime::block_on;

    #[test]
    fn visibility_projection_checks_current_rules_and_returns_only_decisions() {
        let _guard = crate::test_support::EnvLock::new();
        let tmp = crate::test_support::TempDir::new("report-projection");
        let _env = crate::test_support::EnvVar::set("REMOVA_VISIBILITY_ROOT", tmp.as_os_str());
        let file = tmp.join("ignore.json");
        crate::ignore::with_test_ignore_path(file.clone(), || {
            let absolute = tmp.join("Demo").display().to_string();
            let variable = r#""%REMOVA_VISIBILITY_ROOT%\Demo""#.to_owned();
            for (rule, path) in [(&absolute, &variable), (&variable, &absolute)] {
                let paths = vec![rule.clone()];
                crate::ignore::save(&crate::ignore::IgnoreList {
                    paths: paths.clone(),
                    ..Default::default()
                })
                .unwrap();
                let candidates = vec![path.clone(), format!("{absolute}Lite")];
                assert_eq!(
                    super::visibility_projection(&candidates, &paths).unwrap(),
                    [true, false]
                );
                assert!(super::visibility_projection(&candidates, &[]).is_err());
                assert!(super::visibility_projection(&vec![path.clone(); 257], &paths).is_err());
            }
            std::fs::write(file, b"{").unwrap();
            assert!(super::visibility_projection(&[], &[]).is_err());
        });
    }

    #[test]
    fn ignore_publisher_rejects_blank_name() {
        // Empty / whitespace publisher must never become an ignore rule.
        assert!(block_on(super::ignore_publisher("   ".to_string())).is_err());
        assert!(block_on(super::ignore_publisher("".to_string())).is_err());
    }

    #[test]
    fn ignore_app_name_rejects_blank_name() {
        assert!(block_on(super::ignore_app_name("".to_string())).is_err());
        assert!(block_on(super::ignore_app_name("\t".to_string())).is_err());
    }

    #[test]
    fn ignore_rejects_control_and_oversized_names() {
        assert!(block_on(super::ignore_app_name("bad\nname".to_string())).is_err());
        assert!(block_on(super::ignore_publisher("x".repeat(300))).is_err());
    }
}
