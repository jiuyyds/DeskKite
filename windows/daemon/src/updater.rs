use std::cmp::Ordering;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use freedesk_core::api::{ApiClient, AppReleaseInfo, ARCH, PLATFORM};
use freedesk_windows_ipc::UpdateStatus;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio::sync::{mpsc, Notify, RwLock};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;
use tracing::{error, info, warn};

use crate::host_gateway::probe_capture_health;
use crate::ipc_server::DaemonState;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

pub fn current_build() -> u64 {
    option_env!("STEEDDESK_BUILD")
        .or(option_env!("DESKKITE_BUILD"))
        .and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|&v| v > 0)
        .unwrap_or(1)
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn parse_semver(version: &str) -> (u64, u64, u64) {
    let core = version
        .trim()
        .trim_start_matches('v')
        .split(['-', '+'])
        .next()
        .unwrap_or("0.0.0");
    let mut parts = core.split('.');
    let major = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (major, minor, patch)
}

/// Returns true when `(next_ver, next_build)` is strictly newer than `(cur_ver, cur_build)`.
pub fn is_newer_release(cur_ver: &str, cur_build: u64, next_ver: &str, next_build: u64) -> bool {
    match parse_semver(next_ver).cmp(&parse_semver(cur_ver)) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => next_build > cur_build,
    }
}

pub fn build_ws_url(api_base_url: &str, hostname: &str, version: &str, build: u64) -> String {
    let trimmed = api_base_url.trim().trim_end_matches('/');
    let ws_base = if let Some(rest) = trimmed.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        format!("wss://{trimmed}")
    };
    let clean_host: String = hostname
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(48)
        .collect();
    let host_param = if clean_host.is_empty() {
        "pc".to_string()
    } else {
        clean_host
    };
    format!(
        "{ws_base}/api/updates/ws?platform={PLATFORM}&arch={ARCH}&version={version}&build={build}&hostname={host_param}"
    )
}

pub fn build_ws_url_with_device(
    api_base_url: &str,
    hostname: &str,
    version: &str,
    build: u64,
    device_id: Option<&str>,
) -> String {
    let base = build_ws_url(api_base_url, hostname, version, build);
    match device_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) => {
            let clean_id: String = id
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
                .take(128)
                .collect();
            if clean_id.is_empty() {
                base
            } else {
                format!("{base}&device_id={clean_id}")
            }
        }
        None => base,
    }
}

#[derive(Debug, Deserialize)]
struct WsServerMessage {
    #[serde(rename = "type")]
    msg_type: String,
    release: Option<AppReleaseInfo>,
    #[serde(default)]
    device_id: Option<String>,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Clone)]
pub struct UpdaterController {
    api: ApiClient,
    status: Arc<RwLock<UpdateStatus>>,
    release_tx: mpsc::UnboundedSender<(AppReleaseInfo, bool)>,
    ws_reconnect_notify: Arc<Notify>,
}

impl UpdaterController {
    pub async fn status(&self) -> UpdateStatus {
        self.status.read().await.clone()
    }

    /// Reconnects the Cloudflare push WebSocket so the server tags the current `device_id`.
    pub fn reconnect_push(&self) {
        self.ws_reconnect_notify.notify_one();
    }

    /// Feeds a release discovered via WebSocket push or heartbeat piggybacking into the worker.
    pub fn notify_release(&self, release: AppReleaseInfo) {
        let _ = self.release_tx.send((release, false));
    }

    /// Immediately queries Cloudflare `/api/updates/latest`, updates status, and triggers silent
    /// update if a newer release is available.
    pub async fn check_now(&self) -> UpdateStatus {
        {
            let mut st = self.status.write().await;
            st.state = "checking".to_string();
            st.last_error = None;
        }
        match self.api.fetch_latest_release(PLATFORM, ARCH).await {
            Ok(Some(rel)) => {
                let newer = is_newer_release(
                    CURRENT_VERSION,
                    current_build(),
                    &rel.version,
                    rel.build,
                );
                {
                    let mut st = self.status.write().await;
                    st.last_checked_at = Some(unix_now());
                    st.latest_version = Some(rel.version.clone());
                    st.latest_build = Some(rel.build);
                    st.latest_notes = if rel.notes.trim().is_empty() {
                        None
                    } else {
                        Some(rel.notes.clone())
                    };
                    st.last_error = None;
                    if !newer {
                        st.state = "up_to_date".to_string();
                    }
                }
                if newer {
                    let _ = self.release_tx.send((rel, true));
                }
            }
            Ok(None) => {
                let mut st = self.status.write().await;
                st.last_checked_at = Some(unix_now());
                st.state = "up_to_date".to_string();
                st.last_error = None;
            }
            Err(e) => {
                let mut st = self.status.write().await;
                st.last_checked_at = Some(unix_now());
                st.state = "error".to_string();
                st.last_error = Some(e.to_string());
            }
        }
        self.status.read().await.clone()
    }
}

pub fn spawn_updater(
    api: ApiClient,
    daemon_state: Arc<RwLock<DaemonState>>,
    is_service_mode: bool,
    kick_tx: mpsc::UnboundedSender<String>,
) -> (UpdaterController, Vec<JoinHandle<()>>) {
    let auto_update_enabled = std::env::var("STEEDDESK_DISABLE_AUTO_UPDATE")
        .or_else(|_| std::env::var("DESKKITE_DISABLE_AUTO_UPDATE"))
        .map(|v| v.trim() != "1" && !v.eq_ignore_ascii_case("true"))
        .unwrap_or(true);

    let status = Arc::new(RwLock::new(UpdateStatus {
        current_version: CURRENT_VERSION.to_string(),
        current_build: current_build(),
        auto_update_enabled,
        push_connected: false,
        state: "idle".to_string(),
        latest_version: None,
        latest_build: None,
        latest_notes: None,
        last_checked_at: None,
        last_error: None,
    }));

    let (release_tx, release_rx) = mpsc::unbounded_channel::<(AppReleaseInfo, bool)>();
    let ws_reconnect_notify = Arc::new(Notify::new());
    let controller = UpdaterController {
        api: api.clone(),
        status: Arc::clone(&status),
        release_tx: release_tx.clone(),
        ws_reconnect_notify: Arc::clone(&ws_reconnect_notify),
    };

    let ws_api_url = api.base_url().to_string();
    let ws_status = Arc::clone(&status);
    let ws_tx = release_tx.clone();
    let ws_state = Arc::clone(&daemon_state);
    let ws_reconnect = Arc::clone(&ws_reconnect_notify);
    let ws_handle = tokio::spawn(async move {
        run_ws_push_loop(ws_api_url, ws_state, ws_status, ws_tx, kick_tx, ws_reconnect).await;
    });

    let worker_status = Arc::clone(&status);
    let worker_handle = tokio::spawn(async move {
        run_update_worker(
            api,
            daemon_state,
            worker_status,
            release_rx,
            is_service_mode,
            auto_update_enabled,
        )
        .await;
    });

    (controller, vec![ws_handle, worker_handle])
}

async fn run_ws_push_loop(
    api_base_url: String,
    daemon_state: Arc<RwLock<DaemonState>>,
    status: Arc<RwLock<UpdateStatus>>,
    release_tx: mpsc::UnboundedSender<(AppReleaseInfo, bool)>,
    kick_tx: mpsc::UnboundedSender<String>,
    reconnect_notify: Arc<Notify>,
) {
    let hostname = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "WINDOWS-PC".into());
    let mut backoff_secs: u64 = 3;

    loop {
        let current_device_id = {
            let guard = daemon_state.read().await;
            guard.session.as_ref().map(|s| s.device_id.clone())
        };
        let ws_url = build_ws_url_with_device(
            &api_base_url,
            &hostname,
            CURRENT_VERSION,
            current_build(),
            current_device_id.as_deref(),
        );
        info!("Connecting to Cloudflare update push hub: {}", ws_url);
        match tokio_tungstenite::connect_async(&ws_url).await {
            Ok((ws_stream, _)) => {
                info!("Connected to Cloudflare update push hub");
                backoff_secs = 3;
                {
                    let mut st = status.write().await;
                    st.push_connected = true;
                }

                let (mut sink, mut stream) = ws_stream.split();
                let mut ping_interval = tokio::time::interval(Duration::from_secs(45));
                ping_interval.tick().await;

                loop {
                    tokio::select! {
                        _ = reconnect_notify.notified() => {
                            info!("Reconnecting push hub to refresh device_id binding");
                            let _ = sink.close().await;
                            break;
                        }
                        _ = ping_interval.tick() => {
                            let ping_msg = serde_json::json!({ "type": "ping", "ts": unix_now() }).to_string();
                            if let Err(e) = sink.send(Message::Text(ping_msg.into())).await {
                                warn!("Update push hub ping failed: {e}");
                                break;
                            }
                        }
                        incoming = stream.next() => {
                            match incoming {
                                Some(Ok(Message::Text(text))) => {
                                    if let Ok(msg) = serde_json::from_str::<WsServerMessage>(text.as_ref()) {
                                        if msg.msg_type == "update_available" {
                                            if let Some(rel) = msg.release {
                                                info!(
                                                    "Received instant update push: v{} build {} ({})",
                                                    rel.version, rel.build, rel.kind
                                                );
                                                let _ = release_tx.send((rel, false));
                                            }
                                        } else if msg.msg_type == "device_revoked" {
                                            let reason = msg.reason.unwrap_or_else(|| "deleted".to_string());
                                            warn!(
                                                "Received instant device_revoked push (device_id={:?}, reason={})",
                                                msg.device_id, reason
                                            );
                                            let _ = kick_tx.send(reason);
                                        }
                                    }
                                }
                                Some(Ok(Message::Ping(payload))) => {
                                    let _ = sink.send(Message::Pong(payload)).await;
                                }
                                Some(Ok(Message::Close(_))) | None => {
                                    warn!("Update push hub closed connection; will reconnect");
                                    break;
                                }
                                Some(Err(e)) => {
                                    warn!("Update push hub read error: {e}");
                                    break;
                                }
                                _ => {}
                            }
                        }
                    }
                }

                {
                    let mut st = status.write().await;
                    st.push_connected = false;
                }
            }
            Err(e) => {
                warn!("Update push hub connect failed (retry in {}s): {e}", backoff_secs);
                let mut st = status.write().await;
                st.push_connected = false;
            }
        }

        tokio::select! {
            _ = reconnect_notify.notified() => {
                backoff_secs = 3;
            }
            _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {
                backoff_secs = (backoff_secs * 2).min(60);
            }
        }
    }
}

async fn run_update_worker(
    api: ApiClient,
    daemon_state: Arc<RwLock<DaemonState>>,
    status: Arc<RwLock<UpdateStatus>>,
    mut release_rx: mpsc::UnboundedReceiver<(AppReleaseInfo, bool)>,
    is_service_mode: bool,
    auto_update_enabled: bool,
) {
    let download_http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(240))
        .build()
        .expect("update download http client");

    let mut last_failed: Option<(String, u64, Instant)> = None;
    let mut apply_launched = false;

    // Initial check shortly after startup, then periodic fallback poll every 5 minutes
    let mut poll_interval = tokio::time::interval_at(
        tokio::time::Instant::now() + Duration::from_secs(8),
        Duration::from_secs(300),
    );

    loop {
        let candidate: Option<(AppReleaseInfo, bool)> = tokio::select! {
            Some(item) = release_rx.recv() => Some(item),
            _ = poll_interval.tick() => {
                match api.fetch_latest_release(PLATFORM, ARCH).await {
                    Ok(Some(rel)) => {
                        let mut st = status.write().await;
                        st.last_checked_at = Some(unix_now());
                        st.latest_version = Some(rel.version.clone());
                        st.latest_build = Some(rel.build);
                        st.latest_notes = if rel.notes.trim().is_empty() { None } else { Some(rel.notes.clone()) };
                        if !is_newer_release(CURRENT_VERSION, current_build(), &rel.version, rel.build) {
                            if st.state == "idle" || st.state == "checking" {
                                st.state = "up_to_date".to_string();
                            }
                            None
                        } else {
                            Some((rel, false))
                        }
                    }
                    Ok(None) => {
                        let mut st = status.write().await;
                        st.last_checked_at = Some(unix_now());
                        if st.state == "idle" || st.state == "checking" {
                            st.state = "up_to_date".to_string();
                        }
                        None
                    }
                    Err(e) => {
                        warn!("Periodic update poll failed: {e}");
                        None
                    }
                }
            }
        };

        let Some((release, force_manual)) = candidate else {
            continue;
        };

        if apply_launched {
            continue;
        }

        if !is_newer_release(
            CURRENT_VERSION,
            current_build(),
            &release.version,
            release.build,
        ) {
            let mut st = status.write().await;
            st.last_checked_at = Some(unix_now());
            st.latest_version = Some(release.version.clone());
            st.latest_build = Some(release.build);
            st.latest_notes = if release.notes.trim().is_empty() {
                None
            } else {
                Some(release.notes.clone())
            };
            st.state = "up_to_date".to_string();
            continue;
        }

        if !force_manual {
            if let Some((ref ver, bld, at)) = last_failed {
                if ver == &release.version
                    && bld == release.build
                    && at.elapsed() < Duration::from_secs(600)
                {
                    continue;
                }
            }
        }

        {
            let mut st = status.write().await;
            st.last_checked_at = Some(unix_now());
            st.latest_version = Some(release.version.clone());
            st.latest_build = Some(release.build);
            st.latest_notes = if release.notes.trim().is_empty() {
                None
            } else {
                Some(release.notes.clone())
            };
            st.last_error = None;
        }

        if !auto_update_enabled || !is_service_mode {
            info!(
                "New release v{} build {} detected (service_mode={}, auto_update={}); skipping auto-apply",
                release.version, release.build, is_service_mode, auto_update_enabled
            );
            let mut st = status.write().await;
            st.state = "available_manual".to_string();
            continue;
        }

        {
            let mut st = status.write().await;
            st.state = "downloading".to_string();
        }

        let pkg_path = match download_and_verify(&download_http, &release).await {
            Ok(path) => path,
            Err(err) => {
                error!(
                    "Failed to download/verify update v{} build {}: {}",
                    release.version, release.build, err
                );
                last_failed = Some((release.version.clone(), release.build, Instant::now()));
                let mut st = status.write().await;
                st.state = "error".to_string();
                st.last_error = Some(err);
                continue;
            }
        };

        // Wait until no remote control session is active (neither controlling nor controlled)
        loop {
            let busy_state = {
                let guard = daemon_state.read().await;
                guard.active_controlled_by.is_some() || guard.active_controlling.is_some()
            };
            let busy_stream = probe_capture_health().await.streaming;
            if !busy_state && !busy_stream {
                break;
            }
            {
                let mut st = status.write().await;
                if st.state != "waiting_idle" {
                    info!(
                        "Update v{} build {} downloaded; waiting for active remote session to finish",
                        release.version, release.build
                    );
                    st.state = "waiting_idle".to_string();
                }
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }

        {
            let mut st = status.write().await;
            st.state = "applying".to_string();
        }

        match spawn_silent_applier(&pkg_path, &release) {
            Ok(()) => {
                info!(
                    "Silent update script launched for v{} build {} ({}); service will restart shortly",
                    release.version, release.build, release.kind
                );
                apply_launched = true;
            }
            Err(err) => {
                error!("Failed to spawn silent update applier: {err}");
                last_failed = Some((release.version.clone(), release.build, Instant::now()));
                let mut st = status.write().await;
                st.state = "error".to_string();
                st.last_error = Some(err);
            }
        }
    }
}

fn updates_dir() -> PathBuf {
    let program_data =
        std::env::var("ProgramData").unwrap_or_else(|_| r"C:\ProgramData".to_string());
    PathBuf::from(program_data).join("FreeDesk").join("updates")
}

async fn download_and_verify(
    http: &reqwest::Client,
    release: &AppReleaseInfo,
) -> Result<PathBuf, String> {
    let dir = updates_dir();
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| format!("failed to create updates dir {}: {e}", dir.display()))?;

    let ext = if release.kind == "installer" {
        "exe"
    } else {
        "zip"
    };
    let safe_ver: String = release
        .version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    let final_path = dir.join(format!("steeddesk-{safe_ver}-b{}.{ext}", release.build));
    let part_path = dir.join(format!("steeddesk-{safe_ver}-b{}.{ext}.part", release.build));

    // Reuse already-downloaded file if its SHA-256 already matches
    if final_path.is_file() {
        if verify_file_sha256(&final_path, &release.sha256).unwrap_or(false) {
            info!("Reusing cached verified update package {}", final_path.display());
            return Ok(final_path);
        }
        let _ = tokio::fs::remove_file(&final_path).await;
    }

    info!(
        "Downloading update v{} build {} ({} bytes) from {}",
        release.version, release.build, release.size_bytes, release.download_url
    );

    let mut res = http
        .get(&release.download_url)
        .send()
        .await
        .map_err(|e| format!("download request failed: {e}"))?;

    if !res.status().is_success() {
        return Err(format!("download returned HTTP {}", res.status().as_u16()));
    }

    let mut file = tokio::fs::File::create(&part_path)
        .await
        .map_err(|e| format!("failed to create temp file {}: {e}", part_path.display()))?;

    let mut hasher = Sha256::new();
    let mut written: u64 = 0;

    while let Some(chunk) = res
        .chunk()
        .await
        .map_err(|e| format!("download stream failed: {e}"))?
    {
        file.write_all(&chunk)
            .await
            .map_err(|e| format!("write failed: {e}"))?;
        hasher.update(&chunk);
        written += chunk.len() as u64;
    }

    file.flush()
        .await
        .map_err(|e| format!("flush failed: {e}"))?;
    drop(file);

    let actual_hex = hex::encode(hasher.finalize());
    let expected_hex = release.sha256.trim().to_ascii_lowercase();
    if actual_hex != expected_hex {
        let _ = tokio::fs::remove_file(&part_path).await;
        return Err(format!(
            "SHA-256 mismatch: expected {expected_hex}, got {actual_hex}"
        ));
    }

    if release.size_bytes > 0 && written != release.size_bytes {
        let _ = tokio::fs::remove_file(&part_path).await;
        return Err(format!(
            "size mismatch: expected {} bytes, got {written} bytes",
            release.size_bytes
        ));
    }

    tokio::fs::rename(&part_path, &final_path)
        .await
        .map_err(|e| format!("failed to finalize package {}: {e}", final_path.display()))?;

    info!(
        "Verified update package {} ({} bytes, sha256={}...)",
        final_path.display(),
        written,
        &actual_hex[..12]
    );
    Ok(final_path)
}

fn verify_file_sha256(path: &Path, expected_hex: &str) -> Result<bool, String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()) == expected_hex.trim().to_ascii_lowercase())
}

fn ps_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn build_apply_script(install_dir: &Path, pkg_path: &Path, release: &AppReleaseInfo) -> String {
    let dir_ps = ps_single_quote(&install_dir.to_string_lossy());
    let pkg_ps = ps_single_quote(&pkg_path.to_string_lossy());
    let ver_ps = ps_single_quote(&release.version);
    let kind_ps = ps_single_quote(&release.kind);
    let log_path = updates_dir()
        .parent()
        .unwrap_or_else(|| Path::new(r"C:\ProgramData\FreeDesk"))
        .join("updater.log");
    let log_ps = ps_single_quote(&log_path.to_string_lossy());
    let stage_dir = updates_dir().join(format!("stage-{}-b{}", release.version, release.build));
    let stage_ps = ps_single_quote(&stage_dir.to_string_lossy());

    format!(
        r#"$ErrorActionPreference = 'Stop'
$InstallDir = {dir_ps}
$PkgPath = {pkg_ps}
$Version = {ver_ps}
$Build = {build}
$Kind = {kind_ps}
$LogPath = {log_ps}
$StageDir = {stage_ps}

function Write-Log([string]$msg) {{
    $ts = Get-Date -Format 'yyyy-MM-dd HH:mm:ss'
    Add-Content -Path $LogPath -Value "[$ts] $msg" -Encoding UTF8 -ErrorAction SilentlyContinue
}}

Write-Log "=== Starting silent update to v$Version build $Build ($Kind) ==="

$uiProcs = @(Get-Process -Name 'SteedDesk','DeskKite' -ErrorAction SilentlyContinue)
$wasUiRunning = $uiProcs.Count -gt 0
$wasUiVisible = ($uiProcs | Where-Object {{ $_.MainWindowHandle -ne 0 }}).Count -gt 0
Write-Log "UI state before update: running=$wasUiRunning visible=$wasUiVisible"

function Relaunch-UiIfNeeded {{
    if (-not $wasUiRunning) {{ return }}
    $daemonExe = Join-Path $InstallDir 'freedesk-daemon.exe'
    if (-not (Test-Path $daemonExe)) {{ return }}
    Start-Sleep -Milliseconds 1500
    $launchArgs = @('--launch-ui')
    if (-not $wasUiVisible) {{ $launchArgs += '--tray' }}
    Write-Log "Relaunching UI via $daemonExe $($launchArgs -join ' ')"
    & $daemonExe @launchArgs 2>&1 | ForEach-Object {{ Write-Log "launch-ui: $_" }}
}}

try {{
    if ($Kind -eq 'installer') {{
        Write-Log "Running silent NSIS installer: $PkgPath /S"
        $proc = Start-Process -FilePath $PkgPath -ArgumentList '/S' -Wait -PassThru -WindowStyle Hidden
        Write-Log "Silent installer exited with code $($proc.ExitCode)"
        Remove-Item -LiteralPath $PkgPath -Force -ErrorAction SilentlyContinue
        Relaunch-UiIfNeeded
        exit 0
    }}

    if (Test-Path $StageDir) {{
        Remove-Item -LiteralPath $StageDir -Recurse -Force -ErrorAction SilentlyContinue
    }}
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [System.IO.Compression.ZipFile]::ExtractToDirectory($PkgPath, $StageDir)

    $stagedDaemon = Join-Path $StageDir 'freedesk-daemon.exe'
    if (-not (Test-Path $stagedDaemon)) {{
        throw "Patch zip is missing freedesk-daemon.exe"
    }}

    Write-Log "Stopping FreeDeskService..."
    Stop-Service -Name 'FreeDeskService' -Force -ErrorAction SilentlyContinue
    for ($i = 0; $i -lt 30; $i++) {{
        $svc = Get-Service -Name 'FreeDeskService' -ErrorAction SilentlyContinue
        if (-not $svc -or $svc.Status -eq 'Stopped') {{ break }}
        Start-Sleep -Milliseconds 500
    }}

    Get-Process -Name 'SteedDesk','DeskKite','freedesk-daemon' -ErrorAction SilentlyContinue | ForEach-Object {{
        try {{
            $p = $_.Path
            if (-not $p -or $p.StartsWith($InstallDir, [System.StringComparison]::OrdinalIgnoreCase)) {{
                Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue
            }}
        }} catch {{
            Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue
        }}
    }}
    Start-Sleep -Milliseconds 700

    $backedUp = @()
    $files = Get-ChildItem -Path $StageDir -Recurse -File
    try {{
        foreach ($f in $files) {{
            $rel = $f.FullName.Substring($StageDir.Length).TrimStart('\')
            $dest = Join-Path $InstallDir $rel
            $destParent = Split-Path -Parent $dest
            if (-not (Test-Path $destParent)) {{
                New-Item -ItemType Directory -Path $destParent -Force | Out-Null
            }}
            $bak = "$dest.bak"
            if (Test-Path $bak) {{
                Remove-Item -LiteralPath $bak -Force -ErrorAction SilentlyContinue
            }}
            if (Test-Path $dest) {{
                $moved = $false
                for ($attempt = 0; $attempt -lt 8; $attempt++) {{
                    try {{
                        Move-Item -LiteralPath $dest -Destination $bak -Force
                        $moved = $true
                        break
                    }} catch {{
                        Start-Sleep -Milliseconds 500
                    }}
                }}
                if (-not $moved) {{ throw "Could not move locked target file $dest" }}
                $backedUp += [PSCustomObject]@{{ Dest = $dest; Bak = $bak }}
            }}
            Copy-Item -LiteralPath $f.FullName -Destination $dest -Force
            Write-Log "Patched $rel"
        }}
    }} catch {{
        Write-Log "ERROR during patch apply: $($_.Exception.Message). Rolling back..."
        foreach ($item in $backedUp) {{
            try {{
                if (Test-Path $item.Bak) {{
                    Move-Item -LiteralPath $item.Bak -Destination $item.Dest -Force
                }}
            }} catch {{}}
        }}
        Start-Service -Name 'FreeDeskService' -ErrorAction SilentlyContinue
        throw
    }}

    foreach ($item in $backedUp) {{
        Remove-Item -LiteralPath $item.Bak -Force -ErrorAction SilentlyContinue
    }}
    Remove-Item -LiteralPath $StageDir -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $PkgPath -Force -ErrorAction SilentlyContinue

    Write-Log "Starting FreeDeskService..."
    Start-Service -Name 'FreeDeskService'
    Relaunch-UiIfNeeded
    Write-Log "=== Silent update to v$Version build $Build succeeded ==="
}} catch {{
    Write-Log "FATAL update error: $($_.Exception.Message)"
    try {{ Start-Service -Name 'FreeDeskService' -ErrorAction SilentlyContinue }} catch {{}}
    exit 1
}}
"#,
        build = release.build
    )
}

fn spawn_silent_applier(pkg_path: &Path, release: &AppReleaseInfo) -> Result<(), String> {
    let exe_path = std::env::current_exe()
        .map_err(|e| format!("failed to resolve current exe path: {e}"))?;
    let install_dir = exe_path
        .parent()
        .ok_or_else(|| "current exe has no parent directory".to_string())?;

    let dir = updates_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("failed to create updates dir: {e}"))?;
    let script_path = dir.join("apply_update.ps1");
    let script = build_apply_script(install_dir, pkg_path, release);
    std::fs::write(&script_path, script)
        .map_err(|e| format!("failed to write apply script: {e}"))?;

    std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-File",
        ])
        .arg(&script_path)
        .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP)
        .spawn()
        .map_err(|e| format!("failed to launch updater PowerShell script: {e}"))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_and_build_numbers_correctly() {
        assert!(is_newer_release("0.2.0", 1, "0.2.1", 1));
        assert!(is_newer_release("0.2.1", 100, "0.2.1", 101));
        assert!(is_newer_release("0.2.9", 999, "0.10.0", 1));
        assert!(!is_newer_release("0.2.1", 100, "0.2.1", 100));
        assert!(!is_newer_release("0.2.1", 100, "0.2.1", 99));
        assert!(!is_newer_release("0.3.0", 1, "0.2.9", 9999));
    }

    #[test]
    fn builds_secure_ws_push_url() {
        let url = build_ws_url(
            "https://freedesk-api.xiaojiu.men/",
            "JIU PC/01",
            "0.2.1",
            2612141100,
        );
        assert_eq!(
            url,
            format!("wss://freedesk-api.xiaojiu.men/api/updates/ws?platform={PLATFORM}&arch={ARCH}&version=0.2.1&build=2612141100&hostname=JIUPC01")
        );
    }

    #[test]
    fn verifies_sha256_of_temp_file() {
        let tmp = std::env::temp_dir().join(format!("steeddesk_sha_test_{}.bin", std::process::id()));
        std::fs::write(&tmp, b"hello steeddesk auto-updater").unwrap();
        let expected = hex::encode(Sha256::digest(b"hello steeddesk auto-updater"));
        assert!(verify_file_sha256(&tmp, &expected).unwrap());
        assert!(!verify_file_sha256(&tmp, &"0".repeat(64)).unwrap());
        let _ = std::fs::remove_file(&tmp);
    }
}
