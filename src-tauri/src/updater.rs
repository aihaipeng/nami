use serde::{Deserialize, Serialize};
use std::time::Duration;
use tauri::AppHandle;

pub(crate) const UPDATER_ENDPOINT: &str =
    "https://github.com/aihaipeng/nami/releases/latest/download/latest.json";
pub(crate) const GITHUB_LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/aihaipeng/nami/releases/latest";
pub(crate) const GITHUB_RELEASES_URL: &str = "https://github.com/aihaipeng/nami/releases/latest";
const MAX_RELEASE_METADATA_BYTES: usize = 256 * 1024;
#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
const UPDATER_CHECK_TIMEOUT: Duration = Duration::from_secs(15);
#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
const UPDATER_INSTALL_TIMEOUT: Duration = Duration::from_secs(600);

/// Optional minisign public key injected at build time (`NAMI_UPDATER_PUBKEY`) for Windows
/// signed auto-updates. When absent, both platforms fall back cleanly to GitHub Releases checks.
pub(crate) fn configured_updater_pubkey() -> Option<&'static str> {
    option_env!("NAMI_UPDATER_PUBKEY")
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
    pub status: &'static str,
    pub current_version: String,
    pub latest_version: String,
    pub release_notes: Option<String>,
    pub release_url: String,
    pub can_install: bool,
}

#[derive(Deserialize)]
struct GithubLatestRelease {
    tag_name: String,
    body: Option<String>,
    html_url: Option<String>,
}

/// Parses `MAJOR.MINOR.PATCH` (stripping a leading `v` and tracking whether a prerelease suffix exists).
pub(crate) fn parse_semver(raw: &str) -> Option<(u64, u64, u64, bool)> {
    let trimmed = raw.trim().strip_prefix('v').unwrap_or(raw.trim());
    if trimmed.is_empty() {
        return None;
    }
    let without_build = trimmed.split('+').next().unwrap_or(trimmed);
    let (core, is_prerelease) = match without_build.split_once('-') {
        Some((c, _)) => (c, true),
        None => (without_build, false),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch, is_prerelease))
}

/// Returns `true` when `latest` represents a strictly newer stable version than `current`.
pub(crate) fn is_newer_version(current: &str, latest: &str) -> bool {
    let (Some((cmaj, cmin, cpat, cpre)), Some((lmaj, lmin, lpat, lpre))) =
        (parse_semver(current), parse_semver(latest))
    else {
        return false;
    };
    if lpre {
        return false;
    }
    if (lmaj, lmin, lpat) != (cmaj, cmin, cpat) {
        return (lmaj, lmin, lpat) > (cmaj, cmin, cpat);
    }
    cpre
}

fn safe_release_url(candidate: Option<&str>) -> String {
    let Some(raw) = candidate.map(str::trim).filter(|value| !value.is_empty()) else {
        return GITHUB_RELEASES_URL.to_owned();
    };
    match reqwest::Url::parse(raw) {
        Ok(url)
            if url.scheme() == "https"
                && url.host_str() == Some("github.com")
                && url.path().starts_with("/aihaipeng/nami/") =>
        {
            url.to_string()
        }
        _ => GITHUB_RELEASES_URL.to_owned(),
    }
}

fn normalize_version_display(raw: &str) -> String {
    raw.trim()
        .strip_prefix('v')
        .unwrap_or(raw.trim())
        .to_owned()
}

fn sanitize_notes(notes: Option<String>) -> Option<String> {
    let text = notes?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let truncated: String = trimmed.chars().take(600).collect();
    Some(truncated)
}

async fn read_bounded_body(
    mut response: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    if response
        .content_length()
        .is_some_and(|len| len > max_bytes as u64)
    {
        return Err("update_check_failed".to_owned());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "update_check_failed".to_owned())?
    {
        if body.len().saturating_add(chunk.len()) > max_bytes {
            return Err("update_check_failed".to_owned());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

async fn check_github_release(current_version: &str) -> Result<UpdateCheckResult, String> {
    let proxy = nami::net_proxy::current_system_proxy();
    let mut builder = reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::limited(5))
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(10))
        .user_agent(format!("Nami/{current_version}"))
        .no_proxy();
    if let Some(proxy_cfg) = proxy.to_reqwest_proxy() {
        builder = builder.proxy(proxy_cfg);
    }
    let client = builder
        .build()
        .map_err(|_| "update_check_failed".to_owned())?;
    let response = client
        .get(GITHUB_LATEST_RELEASE_API)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|err| {
            if err.is_connect() {
                nami::net_proxy::invalidate_system_proxy_cache();
            }
            "update_check_failed".to_owned()
        })?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(UpdateCheckResult {
            status: "upToDate",
            current_version: current_version.to_owned(),
            latest_version: current_version.to_owned(),
            release_notes: None,
            release_url: GITHUB_RELEASES_URL.to_owned(),
            can_install: false,
        });
    }
    if !response.status().is_success() {
        return Err("update_check_failed".to_owned());
    }
    let raw = read_bounded_body(response, MAX_RELEASE_METADATA_BYTES).await?;
    let release: GithubLatestRelease =
        serde_json::from_slice(&raw).map_err(|_| "update_check_failed".to_owned())?;
    let latest_display = normalize_version_display(&release.tag_name);
    let available = is_newer_version(current_version, &release.tag_name);
    Ok(UpdateCheckResult {
        status: if available { "available" } else { "upToDate" },
        current_version: current_version.to_owned(),
        latest_version: if available {
            latest_display
        } else {
            current_version.to_owned()
        },
        release_notes: if available {
            sanitize_notes(release.body)
        } else {
            None
        },
        release_url: safe_release_url(release.html_url.as_deref()),
        can_install: false,
    })
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn build_windows_updater(
    app: &AppHandle,
    pubkey: &str,
    timeout: Duration,
    err_code: &'static str,
) -> Result<tauri_plugin_updater::Updater, String> {
    use tauri_plugin_updater::UpdaterExt;
    let endpoint = tauri::Url::parse(UPDATER_ENDPOINT).map_err(|_| err_code.to_owned())?;
    let mut builder = app
        .updater_builder()
        .pubkey(pubkey)
        .timeout(timeout)
        .endpoints(vec![endpoint.clone()])
        .map_err(|_| err_code.to_owned())?;
    let proxy = nami::net_proxy::current_system_proxy();
    if let Some(proxy_url) = proxy
        .proxy_for_url(&endpoint)
        .and_then(|raw| tauri::Url::parse(&raw).ok())
    {
        builder = builder.proxy(proxy_url);
    }
    let app_for_exit = app.clone();
    builder = builder.on_before_exit(move || {
        // `on_before_exit` overrides tauri-plugin-updater's default hook and runs on a
        // Tokio worker thread before NSIS exits the process; run thread-safe backend teardown
        // first and still invoke Tauri's default `cleanup_before_exit`.
        crate::shutdown_backend_for_exit(&app_for_exit);
        app_for_exit.cleanup_before_exit();
    });
    builder.build().map_err(|_| err_code.to_owned())
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
struct InstallFlightGuard;

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
static UPDATE_INSTALL_IN_FLIGHT: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
impl InstallFlightGuard {
    fn try_acquire() -> Option<Self> {
        UPDATE_INSTALL_IN_FLIGHT
            .compare_exchange(
                false,
                true,
                std::sync::atomic::Ordering::SeqCst,
                std::sync::atomic::Ordering::SeqCst,
            )
            .ok()
            .map(|_| Self)
    }
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
impl Drop for InstallFlightGuard {
    fn drop(&mut self) {
        UPDATE_INSTALL_IN_FLIGHT.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

pub(crate) async fn check_for_updates(app: &AppHandle) -> Result<UpdateCheckResult, String> {
    let current_version = app.package_info().version.to_string();

    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    if let Some(pubkey) = configured_updater_pubkey() {
        let updater =
            build_windows_updater(app, pubkey, UPDATER_CHECK_TIMEOUT, "update_check_failed")?;
        let found = match updater.check().await {
            Ok(found) => found,
            Err(tauri_plugin_updater::Error::ReleaseNotFound) => {
                // Gracefully fall back to the GitHub Releases API when `latest.json` is not
                // yet published (404), which returns `upToDate` when no release exists.
                return check_github_release(&current_version).await;
            }
            Err(err) => {
                if matches!(
                    err,
                    tauri_plugin_updater::Error::Reqwest(_)
                        | tauri_plugin_updater::Error::Network(_)
                ) {
                    nami::net_proxy::invalidate_system_proxy_cache();
                }
                return Err("update_check_failed".to_owned());
            }
        };
        return match found {
            Some(update) => Ok(UpdateCheckResult {
                status: "available",
                current_version,
                latest_version: normalize_version_display(&update.version),
                release_notes: sanitize_notes(update.body),
                release_url: GITHUB_RELEASES_URL.to_owned(),
                can_install: true,
            }),
            None => Ok(UpdateCheckResult {
                status: "upToDate",
                current_version: current_version.clone(),
                latest_version: current_version,
                release_notes: None,
                release_url: GITHUB_RELEASES_URL.to_owned(),
                can_install: false,
            }),
        };
    }

    #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
    let _ = (UPDATER_ENDPOINT, configured_updater_pubkey());

    check_github_release(&current_version).await
}

pub(crate) async fn install_update(app: &AppHandle) -> Result<(), String> {
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    if let Some(pubkey) = configured_updater_pubkey() {
        let Some(_flight) = InstallFlightGuard::try_acquire() else {
            return Err("update_already_in_progress".into());
        };
        let updater = build_windows_updater(
            app,
            pubkey,
            UPDATER_INSTALL_TIMEOUT,
            "update_install_failed",
        )?;
        let Some(update) = updater.check().await.map_err(|err| {
            if matches!(
                err,
                tauri_plugin_updater::Error::Reqwest(_) | tauri_plugin_updater::Error::Network(_)
            ) {
                nami::net_proxy::invalidate_system_proxy_cache();
            }
            "update_install_failed".to_owned()
        })?
        else {
            return Ok(());
        };
        update
            .download_and_install(|_, _| {}, || {})
            .await
            .map_err(|err| {
                if matches!(
                    err,
                    tauri_plugin_updater::Error::Reqwest(_)
                        | tauri_plugin_updater::Error::Network(_)
                ) {
                    nami::net_proxy::invalidate_system_proxy_cache();
                }
                "update_install_failed".to_owned()
            })?;
        // On Windows NSIS, `download_and_install` launches the installer, executes our
        // `on_before_exit` hook (flushing SQLite and releasing the single-instance mutex),
        // and exits the process directly.
        return Ok(());
    }

    let _ = app;
    Err("manual_update_required".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_parsing_handles_prefixes_build_metadata_and_invalid_inputs() {
        assert_eq!(parse_semver("1.0.0"), Some((1, 0, 0, false)));
        assert_eq!(parse_semver("  v2.10.3+build.42 "), Some((2, 10, 3, false)));
        assert_eq!(parse_semver("v1.2.3-rc.1+sha.abc"), Some((1, 2, 3, true)));
        assert_eq!(parse_semver(""), None);
        assert_eq!(parse_semver("1.0"), None);
        assert_eq!(parse_semver("1.0.0.1"), None);
        assert_eq!(parse_semver("v1.x.0"), None);
    }

    #[test]
    fn semver_comparison_handles_tags_and_rejects_prereleases() {
        assert!(is_newer_version("1.0.0", "v1.0.1"));
        assert!(is_newer_version("1.0.9", "1.1.0"));
        assert!(is_newer_version("1.0.0-beta.1", "v1.0.0"));
        assert!(!is_newer_version("1.0.0", "v1.0.0"));
        assert!(!is_newer_version("1.2.0", "v1.1.9"));
        assert!(!is_newer_version("1.0.0", "1.0.0-rc.1"));
        assert!(!is_newer_version("1.0.0", "1.1.0-rc.1"));
        assert!(!is_newer_version("1.0.0-beta.1", "1.0.0-beta.2"));
        assert!(!is_newer_version("1.0.0", "invalid"));
    }

    #[test]
    fn normalize_version_display_trims_whitespace_and_v_prefix() {
        assert_eq!(normalize_version_display("  v1.2.3  "), "1.2.3");
        assert_eq!(normalize_version_display("1.0.0"), "1.0.0");
    }

    #[test]
    fn sanitize_notes_trims_blank_and_truncates_unicode_safely() {
        assert_eq!(sanitize_notes(None), None);
        assert_eq!(sanitize_notes(Some("   \n\t  ".to_owned())), None);
        let long_cjk = "更新说明".repeat(200);
        let sanitized = sanitize_notes(Some(format!("  {long_cjk}  "))).unwrap();
        assert_eq!(sanitized.chars().count(), 600);
    }

    #[test]
    fn safe_release_url_accepts_only_official_nami_github_urls() {
        assert_eq!(
            safe_release_url(Some(
                "https://github.com/aihaipeng/nami/releases/tag/v1.0.1"
            )),
            "https://github.com/aihaipeng/nami/releases/tag/v1.0.1"
        );
        assert_eq!(
            safe_release_url(Some("https://evil.example/nami")),
            GITHUB_RELEASES_URL
        );
        assert_eq!(
            safe_release_url(Some("javascript:alert(1)")),
            GITHUB_RELEASES_URL
        );
        assert_eq!(safe_release_url(None), GITHUB_RELEASES_URL);
    }
}
