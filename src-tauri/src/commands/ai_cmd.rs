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

#[test]
fn narrative_recipient_binds_the_displayed_path_preference_and_service() {
    let mut cfg = ai::AiConfig::default();
    cfg.enabled = true;
    cfg.provider = "ollama".into();
    cfg.base_url = "http://localhost:11434/v1".into();
    cfg.model = "example".into();
    let wire = serde_json::json!({
        "provider":cfg.provider,"base_url":cfg.base_url,"model":cfg.model,"allow_cloud_paths":false
    });
    let target: NarrativeTarget = serde_json::from_value(wire.clone()).unwrap();
    assert!(target.matches(&cfg));
    cfg.allow_cloud_paths = true;
    assert!(!target.matches(&cfg));
    cfg.allow_cloud_paths = false;
    cfg.base_url = "http://localhost:11435/v1".into();
    assert!(!target.matches(&cfg));
    let mut missing = wire;
    missing.as_object_mut().unwrap().remove("allow_cloud_paths");
    assert!(serde_json::from_value::<NarrativeTarget>(missing).is_err());
}

#[test]
fn filter_recipient_is_bound_to_enabled_model_and_endpoint() {
    let mut cfg = ai::AiConfig::default();
    cfg.enabled = true;
    cfg.provider = "ollama".into();
    cfg.base_url = "http://localhost:11434/v1".into();
    cfg.model = "sample".into();
    let target = FilterTarget {
        provider: cfg.provider.clone(),
        base_url: cfg.base_url.clone(),
        model: cfg.model.clone(),
    };
    assert!(target.matches(&cfg));
    cfg.enabled = false;
    assert!(!target.matches(&cfg));
    cfg.enabled = true;
    cfg.model = "other".into();
    assert!(!target.matches(&cfg));
    cfg.model = target.model.clone();
    cfg.base_url = "http://localhost:11435/v1".into();
    assert!(!target.matches(&cfg));
    cfg.base_url = target.base_url.clone();
    cfg.provider = "openai".into();
    assert!(!target.matches(&cfg));
}

fn check_monitor(target: &apps::InstalledApp, name: &str, publisher: &str) -> Result<(), String> {
    if !matches!(name, "安装变更" | "Install changes")
        || name != target.name
        || !publisher.is_empty()
        || !target.publisher.is_empty()
        || !target.registry_key.is_empty()
        || !target.install_location.is_empty()
        || !target.uninstall_string.is_empty()
        || !target.quiet_uninstall_string.is_empty()
        || target.source != "Monitor"
    {
        return Err("ai:target_changed".into());
    }
    ignore::require_visible_app(&ignore::load_checked()?, target)
}

fn visible_inputs(
    target: &apps::InstalledApp,
    name: &str,
    publisher: &str,
    revision: Option<u64>,
    mut items: Vec<ai::ExplainInput>,
) -> Result<Vec<ai::ExplainInput>, String> {
    if target.source == "Monitor" {
        check_monitor(target, name, publisher)?;
        items = crate::scan_allow::monitor_candidates(
            revision,
            items
                .iter()
                .take(12)
                .map(|it| (it.kind.as_str(), it.path.as_str())),
        )?
        .into_iter()
        .filter(|it| !it.user_data && !it.user_library)
        .map(|it| ai::ExplainInput {
            path: it.path,
            kind: format!("{:?}", it.kind).to_lowercase(),
            confidence: format!("{:?}", it.confidence).to_lowercase(),
            risk: format!("{:?}", it.risk).to_lowercase(),
            reason: it.reason,
            evidence_labels: it.evidence.into_iter().map(|e| e.label).collect(),
        })
        .collect();
    } else {
        check_target(target, name, Some(publisher))?;
    }
    // Drop the whole candidate, including labels, before caching or serialization.
    let rules = ignore::load_checked()?;
    ignore::require_visible_app(&rules, target)?;
    items.retain(|it| !ignore::should_skip_leftover_path(&rules, &it.path));
    items.truncate(12);
    Ok(items)
}

fn filter_report_paths(input: &mut ai::ReportBriefInput, rules: &ignore::IgnoreList) {
    input.top_failed.truncate(5);
    input
        .top_failed
        .retain(|path| !ignore::should_skip_leftover_path(rules, path));
    if ignore::is_path_ignored(rules, &input.backup_dir) {
        input.backup_dir.clear();
    }
}

#[tauri::command]
pub async fn get_ai_config() -> Result<ai::AiConfigView, String> {
    super::settings_io(|| Ok(ai::AiConfigView::from(&ai::load_config()?))).await
}

/// Save AI settings. An omitted key keeps the stored key only when the
/// provider and normalized endpoint remain the same. Changing either source
/// requires a new key or an explicit empty value to clear it.
#[tauri::command]
pub async fn save_ai_config(
    enabled: bool,
    provider: String,
    base_url: String,
    model: String,
    allow_cloud_paths: bool,
    api_key: Option<String>,
) -> Result<ai::AiConfigView, String> {
    let api_key = api_key.map(zeroize::Zeroizing::new);
    ai::validate_setting_endpoint(&base_url)?;
    super::settings_io(move || {
        ai::update_config(move |c| {
            ai::replace_credential(c, &provider, &base_url, api_key);
            c.enabled = enabled;
            c.provider = provider;
            c.base_url = base_url;
            c.model = model;
            c.allow_cloud_paths = allow_cloud_paths;
        })
    })
    .await
}

/// The monitoring label is synthetic. Rebuild the summary solely from the
/// selected rows in this generation, including classifications and counts.
fn monitor_risk(
    target: &apps::InstalledApp,
    revision: Option<u64>,
    selected: &[(String, String)],
) -> Result<ai::RiskBriefInput, String> {
    check_monitor(target, &target.name, &target.publisher)?;
    let rows = crate::scan_allow::monitor_candidates(
        revision,
        selected
            .iter()
            .map(|(kind, path)| (kind.as_str(), path.as_str())),
    )?;
    let rules = ignore::load_checked()?;
    ignore::require_visible_app(&rules, target)?;
    let mut request = ai::RiskBriefInput {
        app_name: target.name.clone(),
        publisher: String::new(),
        action: "cleanup".into(),
        item_count: 0,
        kind_counts: Default::default(),
        has_service: false,
        has_run_key: false,
        has_shared_hint: false,
    };
    for it in rows {
        if ignore::is_path_ignored(&rules, &it.path) {
            continue;
        }
        request.item_count += 1;
        *request
            .kind_counts
            .entry(format!("{:?}", it.kind).to_lowercase())
            .or_default() += 1;
        request.has_service |= it.service_bound;
        request.has_run_key |= it.path.to_lowercase().contains("\\run");
        request.has_shared_hint |= it.shared;
    }
    if request.item_count == 0 {
        return Err("ai:target_changed".into());
    }
    Ok(request)
}

#[tauri::command]
pub async fn ai_risk_brief(
    recipient: NarrativeTarget,
    target: apps::InstalledApp,
    request: ai::RiskBriefInput,
    scope_revision: Option<u64>,
    selection: Option<Vec<(String, String)>>,
    locale: Option<String>,
) -> Result<Option<String>, String> {
    let cfg = recipient.config().await?;
    let locale = locale.unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || {
        let request = if target.source == "Monitor" {
            monitor_risk(
                &target,
                scope_revision,
                selection.as_deref().unwrap_or_default(),
            )?
        } else {
            check_target(&target, &request.app_name, Some(&request.publisher))?;
            request
        };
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
    recipient: NarrativeTarget,
    target: apps::InstalledApp,
    app_name: String,
    publisher: String,
    items: Vec<ai::ExplainInput>,
    scope_revision: Option<u64>,
    locale: Option<String>,
) -> Result<Vec<ai::ExplainOutput>, String> {
    let cfg = recipient.config().await?;
    let locale = locale.unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || {
        let items = visible_inputs(&target, &app_name, &publisher, scope_revision, items)?;
        if items.is_empty() {
            return Ok(vec![]);
        }
        ai::explain_items(&cfg, &app_name, &publisher, &items, &locale)
    })
    .await
    .map_err(|e| e.to_string())?
    // stable code + underlying reason (see ai_risk_brief).
    .map_err(|e| format!("ai:explain_failed::{e}"))
}

#[tauri::command]
pub async fn ai_summarize_report(
    recipient: NarrativeTarget,
    target: apps::InstalledApp,
    request: ai::ReportBriefInput,
    report_id: Option<String>,
    locale: Option<String>,
) -> Result<Option<String>, String> {
    let cfg = recipient.config().await?;
    let locale = locale.unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || {
        let mut request = if target.source == "Monitor" {
            check_monitor(&target, &request.app_name, "")?;
            crate::recheck::monitor_brief(
                report_id.as_deref(),
                &request.app_name,
                &request.top_failed,
            )?
        } else {
            check_target(&target, &request.app_name, None)?;
            let mut request = request;
            request.top_failed =
                crate::recheck::report_failures(report_id.as_deref(), &target, &request.top_failed);
            request
        };
        let rules = ignore::load_checked()?;
        ignore::require_visible_app(&rules, &target)?;
        filter_report_paths(&mut request, &rules);
        ai::summarize_report(&cfg, &request, &locale)
    })
    .await
    .map_err(|e| e.to_string())?
    .map(Some)
    // stable code + underlying reason (see ai_risk_brief).
    .map_err(|e| format!("ai:summarize_failed::{e}"))
}

// The visible disclosure is part of the request. Never switch to a new
// endpoint or a more permissive path preference between display and use.
#[derive(serde::Deserialize)]
pub struct NarrativeTarget {
    #[serde(flatten)]
    service: FilterTarget,
    allow_cloud_paths: bool,
}

impl NarrativeTarget {
    fn matches(&self, cfg: &ai::AiConfig) -> bool {
        self.service.matches(cfg) && self.allow_cloud_paths == cfg.allow_cloud_paths
    }

    async fn config(self) -> Result<ai::AiConfig, String> {
        let cfg = super::settings_io(ai::load_config).await?;
        if !self.matches(&cfg) {
            return Err("ai:recipient_changed".into());
        }
        Ok(cfg)
    }
}

#[derive(serde::Deserialize)]
pub(crate) struct FilterTarget {
    provider: String,
    base_url: String,
    model: String,
}

impl FilterTarget {
    fn matches(&self, cfg: &ai::AiConfig) -> bool {
        ai::AiConfigView::from(cfg).ready
            && self.provider == cfg.provider
            && self.base_url == cfg.base_url
            && self.model == cfg.model
    }
}

#[tauri::command]
pub(crate) async fn ai_parse_intent(
    text: String,
    app_names: Vec<String>,
    target: FilterTarget,
    locale: Option<String>,
) -> Result<ai::NlIntent, String> {
    let cfg = super::settings_io(ai::load_config).await?;
    if !cfg.enabled {
        return Err("ai:parse_intent_failed::ai disabled".into());
    }
    if !target.matches(&cfg) {
        return Err("ai:filter_target_changed".into());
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
        let candidate = |path: &str| ai::ExplainInput {
            path: path.into(),
            kind: "dir".into(),
            risk: "low".into(),
            confidence: "confirmed".into(),
            reason: "caller".into(),
            evidence_labels: vec!["caller".into()],
        };
        let blocked = r"D:\Shared\private";
        ignore::save(&ignore::IgnoreList {
            paths: vec![r"d:\shared".into()],
            ..Default::default()
        })
        .unwrap();
        let allowed = visible_inputs(
            &app,
            &app.name,
            &app.publisher,
            None,
            vec![candidate(blocked), candidate(r"D:\SharedTools")],
        )
        .unwrap();
        assert_eq!(allowed.len(), 1);
        assert_eq!(allowed[0].path, r"D:\SharedTools");
        let mut brief = ai::ReportBriefInput {
            app_name: app.name.clone(),
            deleted: 0,
            failed: 1,
            skipped: 0,
            aborted: false,
            backup_dir: blocked.into(),
            restore_point_ok: false,
            top_failed: vec![blocked.into()],
        };
        filter_report_paths(&mut brief, &ignore::load_checked().unwrap());
        assert!(brief.top_failed.is_empty() && brief.backup_dir.is_empty());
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

#[test]
fn only_a_current_monitor_scan_can_supply_explanation_fields() {
    let _lock = crate::scan_allow::test_lock();
    let tmp = crate::test_support::TempDir::new("monitor-narrative");
    ignore::with_test_ignore_path(tmp.join("ignore.json"), || {
        let app = apps::InstalledApp {
            name: "Install changes".into(),
            source: "Monitor".into(),
            version: String::new(),
            publisher: String::new(),
            registry_key: String::new(),
            install_location: String::new(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            display_icon: String::new(),
            estimated_size_kb: 0,
            install_date: String::new(),
        };
        let path = tmp.subdir("item").display().to_string();
        let mut items = vec![crate::scan_allow::tests::cleanup_item(&path)];
        items[0].reason = "original".into();
        let rev = crate::scan_allow::remember(crate::scan_allow::AllowScope::Monitor, &mut items);
        let explain = |p: &str, rev| {
            visible_inputs(
                &app,
                &app.name,
                "",
                rev,
                vec![ai::ExplainInput {
                    path: p.into(),
                    kind: "dir".into(),
                    confidence: String::new(),
                    risk: String::new(),
                    reason: "caller".into(),
                    evidence_labels: vec![],
                }],
            )
        };
        let selected = [("dir".to_string(), path.clone())];
        let risk = monitor_risk(&app, rev, &selected).unwrap();
        assert_eq!(risk.item_count, 1);
        assert_eq!(risk.kind_counts["dir"], 1);
        assert!(monitor_risk(&app, None, &selected).is_err());
        assert!(monitor_risk(&app, rev, &[]).is_err());
        assert_eq!(explain(&path, rev).unwrap()[0].reason, "original");
        assert!(explain(&path, None).is_err() && explain("other", rev).is_err());
        crate::scan_allow::remember(crate::scan_allow::AllowScope::Monitor, &mut items);
        assert!(explain(&path, rev).is_err());
        assert!(monitor_risk(&app, rev, &selected).is_err());
        let read_only =
            crate::scan_allow::remember(crate::scan_allow::AllowScope::Monitor, &mut vec![]);
        assert!(monitor_risk(&app, read_only, &selected).is_err());
        assert!(explain(&path, read_only).is_err());
        assert!(crate::recheck::monitor_brief(None, &app.name, &[]).is_err());
        let mut report:crate::executor::FullCleanupReport=serde_json::from_value(serde_json::json!({
            "app_name":app.name,"dry_run":false,"backup_dir":"","uninstall_ok":false,"uninstall_message":"",
            "deleted":3,"failed":1,"skipped":0,"aborted":false,"restore_point_ok":false,
            "restore_point_msg":"","errors":[],"item_details":[{"status":"failed","kind":"dir","path":path,"message":"failed"}]
        })).unwrap();
        crate::recheck::register(&app, &mut report, None);
        let id = report.report_id.as_deref();
        assert!(crate::recheck::monitor_brief(id, "other", &[]).is_err());
        let brief =
            crate::recheck::monitor_brief(id, &app.name, &[path.clone(), "other".into()]).unwrap();
        assert_eq!(brief.deleted, 3);
        assert_eq!(brief.top_failed.as_slice(), std::slice::from_ref(&path));
        report.item_details[0].kind = "path".into();
        report.item_details[0].message = "User: unexpected type for Path User".into();
        crate::recheck::register(&app, &mut report, None);
        let brief =
            crate::recheck::monitor_brief(report.report_id.as_deref(), &app.name, &[path]).unwrap();
        assert!(brief.top_failed.is_empty());
    })
}
