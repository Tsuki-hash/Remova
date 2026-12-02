//! Runs the locked updater plugin against an isolated loopback installer fixture.

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::time::Duration;
    use tauri_plugin_updater::UpdaterExt;

    let args: Vec<_> = std::env::args().skip(1).collect();
    let [port, public_key_file, expectation] = args.as_slice() else {
        return Err(
            "expected local port, fixture public key file and install/reject/mismatch/equal".into(),
        );
    };
    let port: u16 = port.parse()?;
    if port == 0
        || !matches!(
            expectation.as_str(),
            "install" | "reject" | "mismatch" | "equal"
        )
    {
        return Err("invalid fixture arguments".into());
    }
    let public_key = std::fs::read_to_string(public_key_file)?;
    let mut context = tauri::generate_context!();
    context.config_mut().app.windows.clear();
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
    let updater = app
        .updater_builder()
        .target("windows-x86_64-nsis")
        .no_proxy()
        .timeout(Duration::from_secs(15))
        .restart_after_install(false)
        .build()?;
    tauri::async_runtime::block_on(async {
        let update = updater.check().await?;
        if expectation == "equal" {
            return if update.is_none() {
                Ok(())
            } else {
                Err("same-version update was offered".into())
            };
        }
        let update = update.ok_or("fixture upgrade not offered")?;
        if matches!(expectation.as_str(), "reject" | "mismatch") {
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
        update.download_and_install(|_, _| {}, || {}).await?;
        Err("Windows updater returned without handing off and exiting".into())
    })
}

#[cfg(not(windows))]
fn main() {}
