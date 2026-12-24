//! AI command layer. AI only explains; it never deletes.

use crate::{ai, apps, ignore};

/// A caller cannot supply a different publisher or installation to bypass
/// current rules. Only the verified display fields enter the model request.
fn check_target(
    target: &apps::InstalledApp,
    name: &str,
    publisher: Option<&str>,
) -> Result<(), String> {
    let live = apps::trusted_app(target).ok_or("ai:target_changed")?;
    if !crate::protection::same_registration(&live, target)
        || live.name != name
        || publisher.is_some_and(|value| value != live.publisher)
    {
        return Err("ai:target_changed".into());
    }
    ignore::require_visible_app(&ignore::load_checked()?, &live)
}

#[tauri::command]
pub fn get_ai_config() -> Result<ai::AiConfigView, String> {
    Ok(ai::AiConfigView::from(&ai::load_config()?))
}

/// Save AI settings. An omitted key keeps the stored key only when the
/// provider and normalized endpoint remain the same. Changing either source
/// requires a new key or an explicit empty value to clear it.
#[tauri::command]
pub fn save_ai_config(
    enabled: bool,
    provider: String,
    base_url: String,
    model: String,
    allow_cloud_paths: bool,
    api_key: Option<String>,
) -> Result<ai::AiConfigView, String> {
    let api_key = api_key.map(zeroize::Zeroizing::new);
    ai::validate_setting_endpoint(&base_url)?;
    ai::update_config(move |c| {
        ai::replace_credential(c, &provider, &base_url, api_key);
        c.enabled = enabled;
        c.provider = provider;
        c.base_url = base_url;
        c.model = model;
        c.allow_cloud_paths = allow_cloud_paths;
    })
}

#[tauri::command]
pub async fn ai_risk_brief(
    target: apps::InstalledApp,
    request: ai::RiskBriefInput,
    locale: Option<String>,
) -> Result<Option<String>, String> {
    let cfg = ai::load_config()?;
    if !cfg.enabled {
        return Ok(None);
    }
    let locale = locale.unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || {
        check_target(&target, &request.app_name, Some(&request.publisher))?;
        ai::risk_brief(&cfg, &request, &locale)
    })
    .await
    .map_err(|e| e.to_string())?
    .map(Some)
    // keep the stable code, pass the underlying reason through —
    // `code::detail` (formatError maps the code, the tail carries the cause).
    .map_err(|e| format!("ai:risk_brief_failed::{e}"))
}

#[tauri::command]
pub async fn ai_explain_items(
    target: apps::InstalledApp,
    app_name: String,
    publisher: String,
    items: Vec<ai::ExplainInput>,
    locale: Option<String>,
) -> Result<Vec<ai::ExplainOutput>, String> {
    let cfg = ai::load_config()?;
    if !cfg.enabled {
        return Ok(vec![]);
    }
    let locale = locale.unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || {
        check_target(&target, &app_name, Some(&publisher))?;
        ai::explain_items(&cfg, &app_name, &publisher, &items, &locale)
    })
    .await
    .map_err(|e| e.to_string())?
    // stable code + underlying reason (see ai_risk_brief).
    .map_err(|e| format!("ai:explain_failed::{e}"))
}

#[tauri::command]
pub async fn ai_summarize_report(
    target: apps::InstalledApp,
    request: ai::ReportBriefInput,
    locale: Option<String>,
) -> Result<Option<String>, String> {
    let cfg = ai::load_config()?;
    if !cfg.enabled {
        return Ok(None);
    }
    let locale = locale.unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || {
        check_target(&target, &request.app_name, None)?;
        ai::summarize_report(&cfg, &request, &locale)
    })
    .await
    .map_err(|e| e.to_string())?
    .map(Some)
    // stable code + underlying reason (see ai_risk_brief).
    .map_err(|e| format!("ai:summarize_failed::{e}"))
}

#[tauri::command]
pub async fn ai_parse_intent(
    text: String,
    app_names: Vec<String>,
    locale: Option<String>,
) -> Result<ai::NlIntent, String> {
    let cfg = ai::load_config()?;
    if !cfg.enabled {
        return Err("ai:parse_intent_failed::ai disabled".into());
    }
    let locale = locale.unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || {
        let app_names = crate::apps::intent_sample(&app_names)?;
        ai::parse_nl_intent(&cfg, &text, &app_names, &locale)
    })
    .await
    .map_err(|e| format!("ai:parse_intent_failed::{e}"))?
    .map_err(|e| format!("ai:parse_intent_failed::{e}"))
}

#[test]
fn old_ai_target_must_still_match_and_be_visible() {
    let _guard = apps::trust_test_support::guard();
    let tmp = crate::test_support::TempDir::new("ai-visibility");
    let file = tmp.join("rules.json");
    ignore::with_test_ignore_path(file.clone(), || {
        let app = apps::InstalledApp {
            name: "Demo".into(),
            version: "1".into(),
            source: "HKCU".into(),
            publisher: "Vendor".into(),
            registry_key: "Demo".into(),
            install_location: r"D:\Demo".into(),
            uninstall_string: "a.exe".into(),
            quiet_uninstall_string: String::new(),
            display_icon: String::new(),
            estimated_size_kb: 0,
            install_date: String::new(),
        };
        apps::remember_uninstall_commands(std::slice::from_ref(&app));
        for rules in [
            ignore::IgnoreList {
                names: vec![app.name.clone()],
                ..Default::default()
            },
            ignore::IgnoreList {
                publishers: vec![app.publisher.clone()],
                ..Default::default()
            },
            ignore::IgnoreList {
                paths: vec![app.install_location.clone()],
                ..Default::default()
            },
        ] {
            ignore::save(&rules).unwrap();
            assert!(check_target(&app, "Demo", Some("Vendor")).is_err());
            assert!(check_target(&app, "Demo", None).is_err());
            ignore::save(&Default::default()).unwrap();
            assert!(check_target(&app, "Demo", Some("Vendor")).is_ok());
            assert!(check_target(&app, "Demo", Some("Other")).is_err());
        }
        std::fs::write(file, b"bad").unwrap();
        assert!(check_target(&app, "Demo", None).is_err());
    });
}
