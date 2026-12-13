mod credentials;
mod display;
mod easytier;
mod ipc_server;
mod power;

use std::ffi::OsString;
use std::sync::Arc;
use std::time::Duration;

use freedesk_core::api::ApiClient;
use tokio::sync::{mpsc, RwLock};
use tracing::{error, info, warn};
use windows_service::service::{
    ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::{define_windows_service, service_dispatcher};

use crate::credentials::{default_session_path, load_session, save_session};
use crate::display::probe_active_displays;
use crate::ipc_server::{run_named_pipe_server, DaemonState};
use crate::power::set_keep_awake;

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

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    if args.iter().any(|a| a == "--console") {
        info!("Starting FreeDesk Daemon in console mode...");
        let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
        rt.block_on(async {
            let (_tx, rx) = mpsc::channel(1);
            if let Err(e) = run_daemon_loop(rx).await {
                error!("Daemon stopped with error: {e}");
            }
        });
        return;
    }

    if let Err(e) = service_dispatcher::start(SERVICE_NAME, ffi_service_main) {
        eprintln!(
            "Failed to start Windows service dispatcher ({e}). Run with --console or --check-display for interactive mode."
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
    let result = rt.block_on(run_daemon_loop(shutdown_rx));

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

async fn run_daemon_loop(mut shutdown_rx: mpsc::Receiver<()>) -> Result<(), String> {
    let api_url = std::env::var("FREEDESK_API_URL")
        .unwrap_or_else(|_| freedesk_core::DEFAULT_API_BASE_URL.to_string());
    let api = ApiClient::new(api_url);

    let mut session = load_session(&default_session_path()).unwrap_or(None);
    let mut access_token = None;

    if let Some(ref mut stored) = session {
        set_keep_awake(stored.keep_awake);
        match api.refresh(&stored.refresh_token).await {
            Ok(refreshed) => {
                info!("Restored session for {}", refreshed.user.email);
                stored.refresh_token = refreshed.refresh_token;
                stored.mesh = refreshed.mesh;
                let _ = save_session(&default_session_path(), stored);
                access_token = Some(refreshed.access_token);
            }
            Err(e) => {
                warn!("Saved refresh token could not be refreshed on startup: {e}");
            }
        }
    }

    let state = Arc::new(RwLock::new(DaemonState {
        api,
        session,
        access_token,
        virtual_ip: None,
        active_controlled_by: None,
        mesh_peers: Vec::new(),
    }));

    let pipe_state = Arc::clone(&state);
    let pipe_handle = tokio::spawn(async move {
        if let Err(e) = run_named_pipe_server(pipe_state).await {
            error!("Named pipe server exited: {e}");
        }
    });

    // Periodic heartbeat when logged in
    let hb_state = Arc::clone(&state);
    let hb_handle = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(30));
        loop {
            interval.tick().await;
            let (api, token, dev_id, vip) = {
                let guard = hb_state.read().await;
                (
                    guard.api.clone(),
                    guard.access_token.clone(),
                    guard.session.as_ref().map(|s| s.device_id.clone()),
                    guard.virtual_ip.clone(),
                )
            };
            if let (Some(token), Some(dev_id)) = (token, dev_id) {
                if let Err(e) = api.heartbeat(&token, &dev_id, vip.as_deref()).await {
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

    pipe_handle.abort();
    hb_handle.abort();
    set_keep_awake(false);
    Ok(())
}
