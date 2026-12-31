//! Only the checker is exposed by the updater plugin. The payload and
//! its verifier stay together on the native side through handoff.
use super::{check_github_latest, online_update_supported, setup_url, LatestReleaseInfo};
use crate::constants::GITHUB_RELEASES_PAGE;
use std::{sync::Mutex, time::Duration};
use tauri::{Manager, Resource, ResourceId, Webview};
use tauri_plugin_updater::{Error, Update};

const MANUAL: &str = "update:manual_only_env";
const STALE: &str = "update:version_changed";
const BUSY: &str = "update:busy";
const TARGET: &str = "windows-x86_64-nsis";

struct Verified {
    update: Update,
    bytes: Mutex<Option<Vec<u8>>>,
}
impl Resource for Verified {}

fn release_error(version: &str, release: &LatestReleaseInfo) -> &'static str {
    if release.version != version {
        return STALE;
    }
    match release.manual_reason {
        Some("rate_limited") => "update:rate_limited",
        Some("assets") => "update:assets",
        Some(_) => MANUAL,
        None => STALE,
    }
}

fn matches_release(
    base: &str,
    version: &str,
    target: &str,
    url: &str,
    release: &LatestReleaseInfo,
) -> bool {
    !version.is_empty()
        && target == TARGET
        && release.update_assets_available
        && release.version == version
        && release.download_url.as_deref() == Some(url)
        && url == setup_url(base, version)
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
    require_current(&webview)?;
    let app = webview.app_handle().clone();
    download_for(
        &webview,
        rid,
        &version,
        GITHUB_RELEASES_PAGE,
        async move {
            check_github_latest(app)
                .await?
                .ok_or_else(|| STALE.to_string())
        },
        || require_current(&webview),
        download_progress(|count, total| {
            let _ = progress.send((count, total));
        }),
    )
    .await
}

// Keep the IPC delta contract. The initial indeterminate state is already
// visible, so unknown-length chunks need no UI messages.
fn download_progress(mut send: impl FnMut(usize, Option<u64>)) -> impl FnMut(usize, Option<u64>) {
    let mut received = 0_usize;
    let mut sent = 0;
    let mut last = None;
    move |chunk, total| {
        received = received.saturating_add(chunk);
        let Some(size) = total.filter(|size| *size != 0) else {
            return;
        };
        let percent = (received as u128 * 100 / u128::from(size)).min(100);
        if last != Some(percent) {
            send(received - sent, total);
            sent = received;
            last = Some(percent);
        }
    }
}

fn download_error(error: Error) -> String {
    match error {
        Error::Minisign(_)
        | Error::Base64(_)
        | Error::SignatureUtf8(_)
        | Error::SignedVersionMismatch { .. }
        | Error::MissingSignedVersion => "update:verification_failed",
        _ => "update:download_failed",
    }
    .into()
}

/// The release source is supplied by native code, never by the webview.
pub async fn download_for(
    webview: &Webview,
    rid: ResourceId,
    version: &str,
    base: &str,
    fresh: impl std::future::Future<Output = Result<LatestReleaseInfo, String>>,
    eligible: impl Fn() -> Result<(), String>,
    progress: impl FnMut(usize, Option<u64>),
) -> Result<ResourceId, String> {
    static DOWNLOAD: std::sync::LazyLock<tauri::async_runtime::Mutex<()>> =
        std::sync::LazyLock::new(Default::default);
    let _guard = DOWNLOAD.try_lock().map_err(|_| BUSY)?;
    eligible()?;
    let mut update = (*webview
        .resources_table()
        .get::<Update>(rid)
        .map_err(|_| STALE)?)
    .clone();
    if update.version != version || update.signature.trim().is_empty() {
        return Err(STALE.into());
    }
    let release = fresh.await?;
    eligible()?;
    if !matches_release(
        base,
        version,
        &update.target,
        update.download_url.as_str(),
        &release,
    ) {
        return Err(release_error(version, &release).into());
    }
    update.timeout = Some(Duration::from_secs(600));
    // The locked plugin verifies the signature and the signed version before returning bytes.
    let bytes = update
        .download(progress, || {})
        .await
        .map_err(download_error)?;
    eligible()?;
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
    let _cleanup = crate::executor::try_cleanup_lock(BUSY)?;
    crate::installmon::while_idle(|| {
        eligible()?;
        launch(&signed)
    })
}

#[tauri::command]
pub async fn install_verified_update(webview: Webview, rid: ResourceId) -> Result<(), String> {
    dispatch_to(
        &webview,
        rid,
        || require_current(&webview),
        |update, signed| {
            update
                .install(signed)
                .map_err(|_| "update:launch_failed".into())
        },
    )
}

pub fn dispatch_to(
    webview: &Webview,
    rid: ResourceId,
    eligible: impl FnOnce() -> Result<(), String>,
    launch: impl FnOnce(&Update, &[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let payload = webview
        .resources_table()
        .get::<Verified>(rid)
        .map_err(|_| STALE)?;
    consume(&payload.bytes, eligible, |signed| {
        launch(&payload.update, signed)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refresh_distinguishes_same_version_rate_limit_and_missing_assets() {
        let mut release = super::super::release_info_from_tag("v1.6.2").unwrap();
        assert_eq!(release_error("1.6.2", &release), "update:rate_limited");
        assert_eq!(release_error("1.6.1", &release), STALE);
        release.manual_reason = Some("assets");
        assert_eq!(release_error("1.6.2", &release), "update:assets");
        release.manual_reason = None;
        assert_eq!(release_error("1.6.2", &release), STALE);
    }
    #[test]
    fn download_notifications_coalesce_chunks_and_preserve_the_byte_total() {
        for total in [Some(8192), None, Some(0)] {
            let mut sent = vec![];
            {
                let mut notify = download_progress(|chunk, size| sent.push((chunk, size)));
                for _ in 0..8192 {
                    notify(1, total);
                }
            }
            if total == Some(8192) {
                assert_eq!(sent.len(), 101);
                assert_eq!(sent.iter().map(|x| x.0).sum::<usize>(), 8192);
            } else {
                assert!(sent.is_empty());
            }
        }
    }

    #[test]
    fn errors_distinguish_transfer_and_verification() {
        assert_eq!(
            download_error(Error::MissingSignedVersion),
            "update:verification_failed"
        );
        assert_eq!(
            download_error(Error::Network("private".into())),
            "update:download_failed"
        );
    }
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
            manual_reason: None,
        };
        assert!(matches_release(
            GITHUB_RELEASES_PAGE,
            "1.6.1",
            TARGET,
            &url,
            &release
        ));
        assert!(!matches_release(
            GITHUB_RELEASES_PAGE,
            "1.6.0",
            TARGET,
            &url,
            &release
        ));
        assert!(!matches_release(
            GITHUB_RELEASES_PAGE,
            "1.6.1",
            "windows-x86_64-msi",
            &url,
            &release
        ));
        assert!(!matches_release(
            GITHUB_RELEASES_PAGE,
            "1.6.1",
            TARGET,
            &url.replace("setup.exe", "setup.exe.sig"),
            &release
        ));
        release.update_assets_available = false;
        assert!(!matches_release(
            GITHUB_RELEASES_PAGE,
            "1.6.1",
            TARGET,
            &url,
            &release
        ));
        release.update_assets_available = true;
        let elsewhere = url.replace("/Remova/", "/Different/");
        release.download_url = Some(elsewhere.clone());
        assert!(!matches_release(
            GITHUB_RELEASES_PAGE,
            "1.6.1",
            TARGET,
            &elsewhere,
            &release
        ));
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
