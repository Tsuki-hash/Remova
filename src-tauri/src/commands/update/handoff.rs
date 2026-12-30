//! Only the checker is exposed by the updater plugin. The payload and
//! its verifier stay together on the native side through handoff.
use super::{check_github_latest, online_update_supported, LatestReleaseInfo};
use std::{sync::Mutex, time::Duration};
use tauri::{Manager, Resource, ResourceId, Webview};
use tauri_plugin_updater::Update;

const MANUAL: &str = "update:manual_only_env";
const STALE: &str = "update:version_changed";
const FAILED: &str = "update:check_failed";
const BUSY: &str = "update:busy";
const TARGET: &str = "windows-x86_64-nsis";

struct Verified {
    update: Update,
    bytes: Mutex<Option<Vec<u8>>>,
}
impl Resource for Verified {}

fn matches_release(version: &str, target: &str, url: &str, release: &LatestReleaseInfo) -> bool {
    !version.is_empty()
        && target == TARGET
        && release.update_assets_available
        && release.version == version
        && release.download_url.as_deref() == Some(url)
        && url
            == format!(
                "{}/download/v{version}/Remova_{version}_x64-setup.exe",
                crate::constants::GITHUB_RELEASES_PAGE
            )
}

fn require_current(webview: &Webview) -> Result<(), String> {
    if !online_update_supported(webview.app_handle().clone()) {
        return Err(MANUAL.into());
    }
    if crate::executor::dispatch::waiting() || crate::config_export::paused() {
        return Err(BUSY.into());
    }
    Ok(())
}

#[tauri::command]
pub async fn download_verified_update(
    webview: Webview,
    rid: ResourceId,
    version: String,
    progress: tauri::ipc::Channel<(usize, Option<u64>)>,
) -> Result<ResourceId, String> {
    static DOWNLOAD: std::sync::LazyLock<tauri::async_runtime::Mutex<()>> =
        std::sync::LazyLock::new(Default::default);
    let _guard = DOWNLOAD.try_lock().map_err(|_| BUSY)?;
    require_current(&webview)?;
    let mut update = (*webview
        .resources_table()
        .get::<Update>(rid)
        .map_err(|_| STALE)?)
    .clone();
    if update.version != version || update.signature.trim().is_empty() {
        return Err(STALE.into());
    }
    let release = check_github_latest().await?.ok_or(FAILED)?;
    if !matches_release(
        &version,
        &update.target,
        update.download_url.as_str(),
        &release,
    ) {
        return Err(STALE.into());
    }
    require_current(&webview)?;
    update.timeout = Some(Duration::from_secs(600));
    // The locked plugin verifies both the signature and the signed version
    // before returning the bytes. No webview-provided bytes are accepted.
    let bytes = update
        .download(
            |count, total| {
                let _ = progress.send((count, total));
            },
            || {},
        )
        .await
        .map_err(|_| FAILED)?;
    require_current(&webview)?;
    Ok(webview.resources_table().add(Verified {
        update,
        bytes: Mutex::new(Some(bytes)),
    }))
}

fn consume<T>(
    bytes: &Mutex<Option<Vec<u8>>>,
    eligible: impl FnOnce() -> Result<(), String>,
    launch: impl FnOnce(&[u8]) -> Result<T, String>,
) -> Result<T, String> {
    let signed = bytes.lock().map_err(|_| STALE)?.take().ok_or(STALE)?;
    let _cleanup = crate::executor::CLEANUP_LOCK.try_lock().map_err(|_| BUSY)?;
    crate::installmon::while_idle(|| {
        eligible()?;
        launch(&signed)
    })
}

#[tauri::command]
pub async fn install_verified_update(webview: Webview, rid: ResourceId) -> Result<(), String> {
    let payload = webview
        .resources_table()
        .get::<Verified>(rid)
        .map_err(|_| STALE)?;
    consume(
        &payload.bytes,
        || require_current(&webview),
        |signed| payload.update.install(signed).map_err(|_| FAILED.into()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bound_payload_requires_matching_release_target_and_file() {
        let url = format!(
            "{}/download/v1.6.1/Remova_1.6.1_x64-setup.exe",
            crate::constants::GITHUB_RELEASES_PAGE
        );
        let mut release = LatestReleaseInfo {
            version: "1.6.1".into(),
            url: String::new(),
            download_url: Some(url.clone()),
            update_assets_available: true,
        };
        assert!(matches_release("1.6.1", TARGET, &url, &release));
        assert!(!matches_release("1.6.0", TARGET, &url, &release));
        assert!(!matches_release(
            "1.6.1",
            "windows-x86_64-msi",
            &url,
            &release
        ));
        assert!(!matches_release(
            "1.6.1",
            TARGET,
            &url.replace("setup.exe", "setup.exe.sig"),
            &release
        ));
        release.update_assets_available = false;
        assert!(!matches_release("1.6.1", TARGET, &url, &release));
        release.update_assets_available = true;
        let elsewhere = url.replace("/Remova/", "/Different/");
        release.download_url = Some(elsewhere.clone());
        assert!(!matches_release("1.6.1", TARGET, &elsewhere, &release));
    }
    #[test]
    fn changed_eligibility_or_active_work_never_launches_or_reuses_a_payload() {
        crate::test_support::isolated(check_update_handoff);
    }

    fn check_update_handoff() {
        use std::cell::Cell;
        let calls = Cell::new(0);
        let launch = |bytes: &[u8]| {
            assert_eq!(bytes, b"fixture");
            calls.set(calls.get() + 1);
            Ok(())
        };
        for reason in [MANUAL, BUSY] {
            let payload = Mutex::new(Some(b"fixture".to_vec()));
            assert_eq!(
                consume(&payload, || Err(reason.into()), launch).unwrap_err(),
                reason
            );
            assert_eq!(consume(&payload, || Ok(()), launch).unwrap_err(), STALE);
        }
        let blocked = Mutex::new(Some(b"fixture".to_vec()));
        std::thread::scope(|scope| {
            let (locked, ready) = std::sync::mpsc::channel();
            let (release, waiting) = std::sync::mpsc::channel();
            scope.spawn(move || {
                let _held = crate::executor::CLEANUP_LOCK.lock().unwrap();
                locked.send(()).unwrap();
                waiting.recv_timeout(Duration::from_secs(5)).unwrap();
            });
            ready.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(
                consume(&blocked, || panic!("busy handoff"), launch).unwrap_err(),
                BUSY
            );
            release.send(()).unwrap();
        });
        assert_eq!(consume(&blocked, || Ok(()), launch).unwrap_err(), STALE);
        assert_eq!(calls.get(), 0);
        let payload = Mutex::new(Some(b"fixture".to_vec()));
        consume(&payload, || Ok(()), launch).unwrap();
        assert_eq!(consume(&payload, || Ok(()), launch).unwrap_err(), STALE);
        assert_eq!(calls.get(), 1);
    }
}
