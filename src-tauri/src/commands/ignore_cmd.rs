//! Ignore-list rules: read, mutate, suggest, apply.

use crate::ignore;

#[tauri::command]
pub async fn load_ignore() -> Result<ignore::IgnoreList, String> {
    super::settings_io(ignore::load_checked).await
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
pub fn suggest_ignore_rules(
    publisher: String,
    paths: Vec<String>,
) -> Result<Vec<ignore::IgnoreSuggestion>, String> {
    Ok(ignore::suggest_from_leftovers(&publisher, &paths))
}

#[tauri::command]
pub async fn apply_ignore_suggestions(
    suggestions: Vec<ignore::IgnoreSuggestion>,
) -> Result<ignore::IgnoreList, String> {
    super::settings_io(move || ignore::apply_suggestions(&suggestions)).await
}

#[cfg(test)]
mod tests {
    use tauri::async_runtime::block_on;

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
