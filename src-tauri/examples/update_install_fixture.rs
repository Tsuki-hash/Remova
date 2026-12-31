//! Runs the locked updater plugin against an isolated loopback installer fixture.

#[cfg(windows)]
use remova_lib::commands::update::{
    discover_release, evaluate_install,
    handoff::{dispatch_to, download_for},
    Channel,
};
#[cfg(windows)]
use tauri::Manager;

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::time::Duration;
    use tauri_plugin_updater::UpdaterExt;

    let args: Vec<_> = std::env::args().skip(1).collect();
    let [port, public_key_file, expectation, install_dir, product] = args.as_slice() else {
        return Err(
            "expected local port, fixture public key file, outcome and fixture installation directory and product".into(),
        );
    };
    let port: u16 = port.parse()?;
    if port == 0
        || !matches!(
            expectation.as_str(),
            "observe"
                | "install"
                | "reject"
                | "mismatch"
                | "equal"
                | "older"
                | "offline"
                | "truncated"
        )
    {
        return Err("invalid fixture arguments".into());
    }
    // The observer uses signed release bytes and an isolated directory without
    // writing to the registry. This mode can never invoke an installer.
    let observe = expectation == "observe" || product == "observe";
    if observe && expectation == "install" {
        return Err("the observer cannot install updates".into());
    }
    let dir = std::path::Path::new(install_dir);
    let public_key = std::fs::read_to_string(public_key_file)?;
    let mut context = tauri::generate_context!();
    context.config_mut().app.windows.clear();
    if observe {
        context.package_info_mut().version = "0.0.1".parse()?;
    }
    context.config_mut().identifier = "app.remova.update-fixture".into();
    context.config_mut().plugins.0.insert(
        "updater".into(),
        serde_json::json!({
            "pubkey": public_key.trim(),
            "endpoints": [format!("http://127.0.0.1:{port}/release-{expectation}.json")],
            "dangerousInsecureTransportProtocol": true,
            "requireSignedVersion": true,
            "windows": { "installMode": "passive" }
        }),
    );
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .build(context)?;
    let registration = || {
        if observe {
            return (
                Some(install_dir.clone()),
                Some(format!(r#""{install_dir}\uninstall.exe""#)),
            );
        }
        (
            remova_lib::regscan::read_string(&format!(r"HKCU\Software\{product}\{product}"), ""),
            remova_lib::regscan::read_string(
                &format!(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{product}"),
                "UninstallString",
            ),
        )
    };
    let evaluate = |bundle, elevated| {
        evaluate_install(
            bundle,
            &app.config().plugins.0["updater"],
            Some(elevated),
            Some(&dir.join("remova.exe")),
            registration,
        )
    };
    let gate = || {
        evaluate(true, !observe && remova_lib::sysops::is_elevated_for_gate()).map_err(String::from)
    };
    gate()?;
    assert_eq!(evaluate(false, false), Err("type"));
    assert_eq!(evaluate(true, true), Err("elevated"));
    let updater = app
        .updater_builder()
        .target("windows-x86_64-nsis")
        .no_proxy()
        .timeout(Duration::from_secs(15))
        .restart_after_install(false)
        .build()?;
    let window = tauri::WebviewWindowBuilder::new(
        &app,
        "probe",
        tauri::WebviewUrl::External("about:blank".parse()?),
    )
    .data_directory(
        dir.parent()
            .ok_or("missing fixture root")?
            .join("probe-webview"),
    )
    .visible(false)
    .build()?;
    let view = <_ as AsRef<tauri::Webview>>::as_ref(&window).clone();
    tauri::async_runtime::block_on(async {
        let checked = updater.check().await;
        if expectation == "offline" {
            return match checked {
                Err(tauri_plugin_updater::Error::Reqwest(_)) => Ok(()),
                Err(error) => Err(error.into()),
                Ok(_) => Err("a broken connection was accepted as a completed check".into()),
            };
        }
        let update = checked?;
        if matches!(expectation.as_str(), "equal" | "older") {
            return if update.is_none() {
                Ok(())
            } else {
                Err("a non-upgrade was offered".into())
            };
        }
        let update = update.ok_or("fixture upgrade not offered")?;
        let base = format!("http://127.0.0.1:{port}/{expectation}");
        let version = update.version.clone();
        let name = format!("Remova_{version}_x64-setup.exe");
        let assets = [name.clone(), format!("{name}.sig"), "latest.json".into()].map(|file|
            serde_json::json!({"name":file, "browser_download_url":format!("{base}/download/v{version}/{file}")}));
        let index = serde_json::json!({"tag_name":format!("v{version}"),"assets":assets});
        let fresh = || async {
            discover_release(&base, &index, evaluate(true, false).map(|()| Channel::Nsis))
                .ok_or_else(|| "missing release".to_string())
        };
        let rid = view.resources_table().add(update.clone());
        let download = || download_for(&view, rid, &version, &base, fresh(), gate, |_, _| {});
        assert_eq!(
            download_for(&view, rid, "0.0.0", &base, fresh(), gate, |_, _| {})
                .await
                .unwrap_err(),
            "update:version_changed"
        );
        if expectation == "truncated" {
            assert_eq!(download().await.unwrap_err(), "update:download_failed");
            let mut read = 0;
            let mut expected = None;
            let mut complete = false;
            let result = update
                .download(
                    |count, total| {
                        read += count;
                        expected = total;
                    },
                    || complete = true,
                )
                .await;
            return match result {
                Err(tauri_plugin_updater::Error::Reqwest(_))
                    if !complete && read > 0 && expected.is_some_and(|n| n > read as u64) =>
                {
                    Ok(())
                }
                Err(error) => Err(error.into()),
                Ok(_) => Err("truncated download reached verification".into()),
            };
        }
        if matches!(expectation.as_str(), "reject" | "mismatch") {
            assert_eq!(download().await.unwrap_err(), "update:verification_failed");
            return match update.download(|_, _| {}, || {}).await {
                Err(tauri_plugin_updater::Error::Minisign(_)) if expectation == "reject" => Ok(()),
                Err(tauri_plugin_updater::Error::SignedVersionMismatch { .. })
                    if expectation == "mismatch" =>
                {
                    Ok(())
                }
                Err(error) => Err(error.into()),
                Ok(_) => Err("signature mismatch was accepted".into()),
            };
        }
        for (bundle, elevated, expected) in [(false, false, "type"), (true, true, "elevated")] {
            assert_eq!(
                download_for(
                    &view,
                    rid,
                    &version,
                    &base,
                    fresh(),
                    || evaluate(bundle, elevated).map_err(String::from),
                    |_, _| {}
                )
                .await
                .unwrap_err(),
                expected
            );
        }
        let blocked = download().await?;
        let never = |_: &tauri_plugin_updater::Update, _: &[u8]| -> Result<(), String> {
            panic!("unexpected handoff")
        };
        assert_eq!(
            dispatch_to(&view, rid, gate, never).unwrap_err(),
            "update:version_changed"
        );
        assert_eq!(
            dispatch_to(&view, blocked, || Err("update:busy".into()), never).unwrap_err(),
            "update:busy"
        );
        assert_eq!(
            dispatch_to(&view, blocked, gate, never).unwrap_err(),
            "update:version_changed"
        );
        view.resources_table().close(blocked)?;
        let changed = download().await?;
        let moved = || {
            evaluate_install(
                true,
                &app.config().plugins.0["updater"],
                Some(false),
                Some(&dir.join("remova.exe")),
                || (None, None),
            )
            .map_err(String::from)
        };
        assert_eq!(
            dispatch_to(&view, changed, moved, never).unwrap_err(),
            "registration"
        );
        assert_eq!(
            dispatch_to(&view, changed, gate, never).unwrap_err(),
            "update:version_changed"
        );
        view.resources_table().close(changed)?;
        let verified = download().await?;
        if observe {
            let expected = std::fs::read(dir.parent().unwrap().join("asset.exe"))?;
            let mut calls = 0;
            dispatch_to(&view, verified, gate, |checked, bytes| {
                assert_eq!(checked.version, version);
                assert_eq!(bytes.len(), expected.len());
                assert!(bytes == expected);
                calls += 1;
                Ok(())
            })?;
            assert_eq!(calls, 1);
            assert_eq!(
                dispatch_to(&view, verified, gate, never).unwrap_err(),
                "update:version_changed"
            );
            view.resources_table().close(verified)?;
            view.resources_table().close(rid)?;
            println!(
                "Verified {version}, {} bytes, 1 handoff, no installation",
                expected.len()
            );
            return Ok(());
        }
        if expectation != "install" {
            return Err("unexpected fixture mode".into());
        }
        dispatch_to(&view, verified, gate, |checked, bytes| {
            checked.install(bytes).map_err(|e| e.to_string())
        })?;
        Err("Windows updater returned without handing off and exiting".into())
    })
}

#[cfg(not(windows))]
fn main() {}
