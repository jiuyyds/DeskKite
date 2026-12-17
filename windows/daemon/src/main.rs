mod capture_agent_supervisor;
mod credentials;
mod display;
mod easytier;
mod host_gateway;
mod ipc_server;
mod lan_discovery;
mod lan_network;
mod native_stream;
mod power;
mod runtime_paths;
mod service_install;
mod updater;

use std::ffi::OsString;
use std::sync::Arc;
use std::time::Duration;

use freedesk_core::api::{ApiClient, ApiError};
use freedesk_core::lan::LanConsentManager;
use tokio::sync::{mpsc, Mutex, Notify, RwLock};
use tracing::{error, info, warn};
use windows_service::service::{
    ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::{define_windows_service, service_dispatcher};

use crate::capture_agent_supervisor::CaptureAgentSupervisor;
use crate::credentials::{clear_session, default_session_path, load_session, save_session};
use crate::display::probe_active_displays;
use crate::easytier::EasyTierManager;
use crate::host_gateway::{disconnect_capture_agent, probe_capture_health, run_host_gateway};
use crate::ipc_server::{
    force_local_logout, refresh_daemon_access_token, run_named_pipe_server,
    start_account_mesh_if_possible, DaemonContext, DaemonState,
};
use crate::lan_discovery::run_lan_discovery;
use crate::lan_network::{collect_lan_ip_strings, load_or_create_machine_id};
use crate::native_stream::server::run_capture_agent;
use crate::power::set_keep_awake;
use crate::runtime_paths::RuntimePaths;

const SERVICE_NAME: &str = "FreeDeskService";

define_windows_service!(ffi_service_main, windows_service_main);

fn main() {
    let args: Vec<String> = std::env::args().collect();

    if args.iter().any(|a| a == "--check-display") {
        match probe_active_displays() {
            Ok(report) => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".to_string())
                );
                std::process::exit(0);
            }
            Err(err) => {
                eprintln!("DISPLAY_PROBE_ERROR: {err}");
                std::process::exit(1);
            }
        }
    }

    if args.iter().any(|a| a == "--install-service") {
        match service_install::install_service() {
            Ok(()) => {
                println!("FreeDeskService installed and started.");
                std::process::exit(0);
            }
            Err(err) => {
                eprintln!("INSTALL_SERVICE_ERROR: {err}");
                std::process::exit(1);
            }
        }
    }

    if args.iter().any(|a| a == "--uninstall-service") {
        match service_install::uninstall_service() {
            Ok(()) => {
                println!("FreeDeskService stopped and removed.");
                std::process::exit(0);
            }
            Err(err) => {
                eprintln!("UNINSTALL_SERVICE_ERROR: {err}");
                std::process::exit(1);
            }
        }
    }

    if args.iter().any(|a| a == "--launch-ui") {
        let start_in_tray = args.iter().any(|a| a == "--tray");
        let ui_exe = std::env::current_exe().ok().and_then(|p| {
            let dir = p.parent()?;
            let steed = dir.join("SteedDesk.exe");
            if steed.is_file() {
                Some(steed)
            } else {
                Some(dir.join("DeskKite.exe"))
            }
        });
        match ui_exe {
            Some(path) => match capture_agent_supervisor::launch_ui_in_active_session(&path, start_in_tray) {
                Ok(()) => std::process::exit(0),
                Err(err) => {
                    eprintln!("LAUNCH_UI_ERROR: {err}");
                    std::process::exit(1);
                }
            },
            None => {
                eprintln!("LAUNCH_UI_ERROR: could not resolve SteedDesk.exe path");
                std::process::exit(1);
            }
        }
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    if args.iter().any(|a| a == "--capture-agent") {
        crate::native_stream::capture::enable_per_monitor_dpi_awareness();
        info!("Starting FreeDesk native capture agent...");
        let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
        rt.block_on(async {
            if let Err(e) = run_capture_agent().await {
                error!("Capture agent stopped with error: {e}");
                std::process::exit(1);
            }
        });
        return;
    }

    if args.iter().any(|a| a == "--console") {
        crate::native_stream::capture::enable_per_monitor_dpi_awareness();
        info!("Starting FreeDesk Daemon in console mode...");
        let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
        rt.block_on(async {
            let (_tx, rx) = mpsc::channel(1);
            if let Err(e) = run_daemon_loop(rx, false).await {
                error!("Daemon stopped with error: {e}");
            }
        });
        return;
    }

    if let Err(e) = service_dispatcher::start(SERVICE_NAME, ffi_service_main) {
        eprintln!(
            "Failed to start Windows service dispatcher ({e}). Run with --console, --capture-agent, or --check-display."
        );
        std::process::exit(1);
    }
}

fn windows_service_main(_arguments: Vec<OsString>) {
    if let Err(e) = run_windows_service() {
        error!("Windows service error: {e}");
    }
}

fn run_windows_service() -> Result<(), Box<dyn std::error::Error>> {
    let (shutdown_tx, shutdown_rx) = mpsc::channel::<()>(1);

    let event_handler = move |control_event| -> ServiceControlHandlerResult {
        match control_event {
            ServiceControl::Stop | ServiceControl::Shutdown => {
                let _ = shutdown_tx.try_send(());
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        }
    };

    let status_handle = service_control_handler::register(SERVICE_NAME, event_handler)?;

    status_handle.set_service_status(ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: ServiceState::Running,
        controls_accepted: ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
        exit_code: ServiceExitCode::Win32(0),
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    })?;

    let rt = tokio::runtime::Runtime::new()?;
    let result = rt.block_on(run_daemon_loop(shutdown_rx, true));

    let exit_code = if result.is_ok() {
        ServiceExitCode::Win32(0)
    } else {
        ServiceExitCode::ServiceSpecific(1)
    };

    status_handle.set_service_status(ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: ServiceState::Stopped,
        controls_accepted: ServiceControlAccept::empty(),
        exit_code,
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    })?;

    Ok(())
}

async fn run_daemon_loop(
    mut shutdown_rx: mpsc::Receiver<()>,
    is_service_mode: bool,
) -> Result<(), String> {
    let api_url = std::env::var("FREEDESK_API_URL")
        .unwrap_or_else(|_| freedesk_core::DEFAULT_API_BASE_URL.to_string());
    let api = ApiClient::new(api_url);
    let paths = RuntimePaths::discover();

    let mut session = load_session(&default_session_path()).unwrap_or(None);
    let mut access_token = None;

    if let Some(ref mut stored) = session {
        set_keep_awake(stored.keep_awake);
        match api.refresh(&stored.refresh_token).await {
            Ok(refreshed) => {
                info!("Restored session for {}", refreshed.user.email);
                stored.refresh_token = refreshed.refresh_token;
                stored.mesh = refreshed.mesh;
                stored.has_password = refreshed.user.has_password;
                let _ = save_session(&default_session_path(), stored);
                access_token = Some(refreshed.access_token);
            }
            Err(ApiError::Remote { status: 401, message, .. }) => {
                warn!("Saved session rejected on startup (401: {message}); clearing local session");
                let _ = clear_session(&default_session_path());
                session = None;
                set_keep_awake(false);
            }
            Err(e) => {
                warn!("Saved refresh token could not be refreshed on startup: {e}");
            }
        }
    }

    let api_for_updater = api.clone();
    let initial_discoverable = session.as_ref().map(|s| s.lan_discoverable).unwrap_or(true);
    let initial_lan_ips = collect_lan_ip_strings();
    let local_machine_id = load_or_create_machine_id();
    let state = Arc::new(RwLock::new(DaemonState {
        api,
        session,
        access_token,
        virtual_ip: None,
        local_machine_id,
        lan_ips: initial_lan_ips,
        lan_peers: Vec::new(),
        lan_discoverable: initial_discoverable,
        active_pairing_code: None,
        lan_consent: LanConsentManager::new(),
        last_ui_poll: None,
        lan_scan_notify: Arc::new(Notify::new()),
        active_controlled_by: None,
        controlled_since: None,
        active_controlling: None,
        mesh_peers: Vec::new(),
        active_mesh_secret: None,
        easytier_error: None,
        pending_auth: None,
    }));

    let (kick_tx, mut kick_rx) = mpsc::unbounded_channel::<String>();
    let (updater, updater_handles) =
        updater::spawn_updater(api_for_updater, Arc::clone(&state), is_service_mode, kick_tx);

    let easy = Arc::new(Mutex::new(EasyTierManager::new(
        paths.easytier_core.clone(),
        paths.easytier_cli.clone(),
    )));

    let capture_supervisor = Arc::new(Mutex::new(CaptureAgentSupervisor::new()));
    let mut in_process_capture: Option<tokio::task::JoinHandle<()>> = None;

    if is_service_mode {
        let mut sup = capture_supervisor.lock().await;
        if let Err(e) = sup.ensure_running() {
            warn!("Capture agent startup deferred/failed: {e}");
        }
    } else {
        in_process_capture = Some(tokio::spawn(async {
            if let Err(e) = run_capture_agent().await {
                error!("In-process capture agent exited: {e}");
            }
        }));
    }

    let ctx = DaemonContext {
        state: Arc::clone(&state),
        easy: Arc::clone(&easy),
        refresh_lock: Arc::new(Mutex::new(())),
        paths,
        is_service_mode,
        updater: updater.clone(),
    };

    start_account_mesh_if_possible(&ctx).await;

    let pipe_ctx = ctx.clone();
    let pipe_handle = tokio::spawn(async move {
        if let Err(e) = run_named_pipe_server(pipe_ctx).await {
            error!("Named pipe server exited: {e}");
        }
    });

    let gw_state = Arc::clone(&state);
    let gw_handle = tokio::spawn(async move {
        if let Err(e) = run_host_gateway(gw_state, is_service_mode).await {
            error!("Host gateway exited: {e}");
        }
    });

    let lan_ctx = ctx.clone();
    let lan_handle = tokio::spawn(async move {
        run_lan_discovery(lan_ctx).await;
    });

    // Periodic EasyTier peer telemetry + capture agent session watchdog
    let mesh_ctx = ctx.clone();
    let mesh_sup = Arc::clone(&capture_supervisor);
    let mesh_handle = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(3));
        let mut revive_ticks: u32 = 0;
        loop {
            interval.tick().await;
            if is_service_mode {
                let mut sup = mesh_sup.lock().await;
                if let Err(e) = sup.ensure_running() {
                    warn!("Capture agent watchdog failed: {e}");
                }
            }

            // Reconcile stale active_controlled_by if the capture agent is no longer streaming
            // (e.g., abrupt disconnect or capture-agent restart without /internal/session-ended).
            let should_check_controlled = {
                let guard = mesh_ctx.state.read().await;
                guard.active_controlled_by.is_some()
                    && guard
                        .controlled_since
                        .map(|t| t.elapsed() >= Duration::from_secs(5))
                        .unwrap_or(true)
            };
            if should_check_controlled {
                let health = probe_capture_health().await;
                if !health.online || !health.streaming {
                    let mut guard = mesh_ctx.state.write().await;
                    if guard
                        .controlled_since
                        .map(|t| t.elapsed() >= Duration::from_secs(5))
                        .unwrap_or(true)
                    {
                        guard.active_controlled_by = None;
                        guard.controlled_since = None;
                    }
                }
            }

            let (is_active, vip, peers) = {
                let mut easy = mesh_ctx.easy.lock().await;
                if !easy.is_active() {
                    (false, None, Vec::new())
                } else {
                    let queried = easy.query_local_ipv4().await.unwrap_or(None);
                    let vip = queried.or_else(|| easy.assigned_ipv4());
                    let peers = easy.query_peers().await.unwrap_or_default();
                    (true, vip, peers)
                }
            };

            if is_active {
                revive_ticks = 0;
                let changed_vip = {
                    let mut guard = mesh_ctx.state.write().await;
                    let changed = vip.is_some() && guard.virtual_ip != vip;
                    if vip.is_some() {
                        guard.virtual_ip = vip.clone();
                    }
                    guard.mesh_peers = peers.clone();
                    if changed {
                        Some((
                            guard.api.clone(),
                            guard.access_token.clone(),
                            guard.session.as_ref().map(|s| s.device_id.clone()),
                            guard.virtual_ip.clone(),
                            guard.lan_ips.clone(),
                        ))
                    } else {
                        None
                    }
                };

                if let Some((api, Some(token), Some(dev_id), Some(new_ip), lan_ips)) = changed_vip {
                    let _ = api
                        .heartbeat_with_lan(&token, &dev_id, Some(&new_ip), &lan_ips)
                        .await;
                }
            } else {
                {
                    let mut guard = mesh_ctx.state.write().await;
                    guard.virtual_ip = None;
                    guard.mesh_peers.clear();
                }
                revive_ticks += 1;
                if revive_ticks >= 3 {
                    revive_ticks = 0;
                    let should_revive = {
                        let guard = mesh_ctx.state.read().await;
                        guard.session.is_some()
                            && guard
                                .easytier_error
                                .as_deref()
                                .is_none_or(|e| !e.contains("not found"))
                    };
                    if should_revive {
                        start_account_mesh_if_possible(&mesh_ctx).await;
                    }
                }
            }
        }
    });

    // Real-time kick listener: when this device is deleted on the server, immediately log out.
    let kick_ctx = ctx.clone();
    let kick_handle = tokio::spawn(async move {
        while let Some(reason) = kick_rx.recv().await {
            warn!("Executing immediate forced logout due to server kick ({reason})");
            force_local_logout(&kick_ctx, false).await;
        }
    });

    // Periodic cloud heartbeat when logged in (immediate sync on startup, then every 2 minutes)
    let hb_ctx = ctx.clone();
    let hb_updater = updater.clone();
    let hb_handle = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(120));
        loop {
            interval.tick().await;
            let (api, token, dev_id, vip, lan_ips) = {
                let guard = hb_ctx.state.read().await;
                (
                    guard.api.clone(),
                    guard.access_token.clone(),
                    guard.session.as_ref().map(|s| s.device_id.clone()),
                    guard.virtual_ip.clone(),
                    guard.lan_ips.clone(),
                )
            };
            let Some(dev_id) = dev_id else {
                continue;
            };
            let token = match token {
                Some(t) => t,
                None => match refresh_daemon_access_token(&hb_ctx).await {
                    Ok(fresh) => fresh,
                    Err(_) => continue,
                },
            };

            let mut res = api
                .heartbeat_with_lan(&token, &dev_id, vip.as_deref(), &lan_ips)
                .await;
            if matches!(res, Err(ApiError::Remote { status: 401, .. })) {
                if let Ok(fresh) = refresh_daemon_access_token(&hb_ctx).await {
                    res = api
                        .heartbeat_with_lan(&fresh, &dev_id, vip.as_deref(), &lan_ips)
                        .await;
                }
            }
            match res {
                Ok(resp) => {
                    if let Some(rel) = resp.latest_release {
                        hb_updater.notify_release(rel);
                    }
                }
                Err(ApiError::Remote { status: 404, message, .. }) => {
                    warn!("Device removed on cloud server (404: {message}); forcing local logout");
                    force_local_logout(&hb_ctx, false).await;
                }
                Err(e) => {
                    warn!("heartbeat failed: {e}");
                }
            }
        }
    });

    tokio::select! {
        _ = shutdown_rx.recv() => {
            info!("Shutdown signal received.");
        }
        _ = tokio::signal::ctrl_c() => {
            info!("Ctrl-C received.");
        }
    }

    // Notify cloud server that this device is going offline on graceful shutdown
    {
        let (api, token, dev_id) = {
            let guard = state.read().await;
            (
                guard.api.clone(),
                guard.access_token.clone(),
                guard.session.as_ref().map(|s| s.device_id.clone()),
            )
        };
        if let (Some(tok), Some(id)) = (token, dev_id) {
            let _ = tokio::time::timeout(
                Duration::from_secs(2),
                api.device_offline(&tok, &id),
            )
            .await;
        }
    }

    pipe_handle.abort();
    gw_handle.abort();
    lan_handle.abort();
    mesh_handle.abort();
    kick_handle.abort();
    hb_handle.abort();
    for h in updater_handles {
        h.abort();
    }
    if let Some(h) = in_process_capture {
        h.abort();
    }
    disconnect_capture_agent().await;
    {
        let mut sup = capture_supervisor.lock().await;
        sup.stop();
    }
    {
        let mut ez = easy.lock().await;
        ez.stop().await;
    }
    set_keep_awake(false);
    Ok(())
}
