use std::sync::Arc;

use freedesk_core::api::{ApiClient, AuthSessionResponse, PatchDeviceRequest, RegisterDeviceRequest};
use freedesk_core::ipc::{DaemonStatus, IpcRequest, IpcResponse, MeshPeerStatus};
use freedesk_core::NAMED_PIPE_PATH;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::ServerOptions;
use tokio::sync::RwLock;
use tracing::{error, info, warn};

use crate::credentials::{clear_session, default_session_path, save_session, StoredSession};
use crate::display::probe_active_displays;
use crate::power::set_keep_awake;

#[derive(Debug)]
pub struct DaemonState {
    pub api: ApiClient,
    pub session: Option<StoredSession>,
    pub access_token: Option<String>,
    pub virtual_ip: Option<String>,
    pub active_controlled_by: Option<String>,
    pub mesh_peers: Vec<MeshPeerStatus>,
}

impl DaemonState {
    pub fn to_status(&self) -> DaemonStatus {
        let (logged_in, user, device_id, allow_remote, keep_awake, prefer_virtual_display) =
            match &self.session {
                Some(s) => (
                    true,
                    Some(freedesk_core::api::UserInfo {
                        id: s.user_id.clone(),
                        email: s.email.clone(),
                        created_at: 0,
                    }),
                    Some(s.device_id.clone()),
                    s.allow_remote,
                    s.keep_awake,
                    s.prefer_virtual_display,
                ),
                None => (false, None, None, true, true, false),
            };

        DaemonStatus {
            logged_in,
            user,
            device_id,
            virtual_ip: self.virtual_ip.clone(),
            allow_remote,
            keep_awake,
            prefer_virtual_display,
            active_controlled_by: self.active_controlled_by.clone(),
            mesh_peers: self.mesh_peers.clone(),
        }
    }
}

pub async fn run_named_pipe_server(state: Arc<RwLock<DaemonState>>) -> Result<(), String> {
    let mut server = ServerOptions::new()
        .first_pipe_instance(true)
        .create(NAMED_PIPE_PATH)
        .map_err(|e| format!("failed to create named pipe {NAMED_PIPE_PATH}: {e}"))?;

    info!("Named pipe IPC listening on {}", NAMED_PIPE_PATH);

    loop {
        if let Err(e) = server.connect().await {
            error!("named pipe connect error: {e}");
            continue;
        }
        let connected = server;
        server = ServerOptions::new()
            .create(NAMED_PIPE_PATH)
            .map_err(|e| format!("failed to recreate named pipe instance: {e}"))?;

        let st = Arc::clone(&state);
        tokio::spawn(async move {
            let (reader, mut writer) = tokio::io::split(connected);
            let mut lines = BufReader::new(reader).lines();

            while let Ok(Some(line)) = lines.next_line().await {
                if line.trim().is_empty() {
                    continue;
                }
                let resp = match serde_json::from_str::<IpcRequest>(&line) {
                    Ok(req) => handle_request(&st, req).await,
                    Err(e) => IpcResponse::Error {
                        code: "BAD_REQUEST".to_string(),
                        message: e.to_string(),
                    },
                };
                if let Ok(mut payload) = serde_json::to_string(&resp) {
                    payload.push('\n');
                    if writer.write_all(payload.as_bytes()).await.is_err() {
                        break;
                    }
                }
            }
        });
    }
}

async fn complete_auth_session(
    state: &Arc<RwLock<DaemonState>>,
    api: ApiClient,
    auth: AuthSessionResponse,
    device_id: String,
    device_name: String,
    hostname: String,
) -> IpcResponse {
    if let Err(e) = api
        .register_device(
            &auth.access_token,
            &RegisterDeviceRequest {
                id: Some(device_id.clone()),
                device_name: device_name.clone(),
                hostname,
                os: "windows".to_string(),
                device_pubkey: None,
                virtual_ip: None,
                allow_remote: true,
                prefer_virtual_display: false,
            },
        )
        .await
    {
        return IpcResponse::Error {
            code: "DEVICE_REGISTER_FAILED".to_string(),
            message: e.to_string(),
        };
    }

    let stored = StoredSession {
        email: auth.user.email.clone(),
        user_id: auth.user.id.clone(),
        device_id,
        device_name,
        refresh_token: auth.refresh_token,
        mesh: auth.mesh,
        allow_remote: true,
        keep_awake: true,
        prefer_virtual_display: false,
    };

    if let Err(e) = save_session(&default_session_path(), &stored) {
        warn!("failed to persist DPAPI session: {e}");
    }
    set_keep_awake(true);

    let mut guard = state.write().await;
    guard.access_token = Some(auth.access_token);
    guard.session = Some(stored);
    IpcResponse::Status {
        status: guard.to_status(),
    }
}

async fn handle_request(state: &Arc<RwLock<DaemonState>>, req: IpcRequest) -> IpcResponse {
    match req {
        IpcRequest::Ping => IpcResponse::Pong,
        IpcRequest::GetStatus => {
            let guard = state.read().await;
            IpcResponse::Status {
                status: guard.to_status(),
            }
        }
        IpcRequest::GetDisplayStatus => match probe_active_displays() {
            Ok(report) => IpcResponse::DisplayStatus { report },
            Err(message) => IpcResponse::Error {
                code: "DISPLAY_PROBE_FAILED".to_string(),
                message,
            },
        },
        IpcRequest::SendEmailOtp { email } => {
            let api = { state.read().await.api.clone() };
            match api.send_email_otp(&email).await {
                Ok(resp) => IpcResponse::OtpSent {
                    expires_in: resp.expires_in,
                    retry_after: resp.retry_after,
                    dev_code: resp.dev_code,
                },
                Err(e) => IpcResponse::Error {
                    code: "OTP_SEND_FAILED".to_string(),
                    message: e.to_string(),
                },
            }
        }
        IpcRequest::LoginWithOtp {
            email,
            code,
            device_name,
        } => {
            let api = { state.read().await.api.clone() };
            let hostname = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "WINDOWS-PC".into());
            let dev_name = device_name
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| hostname.clone());
            let device_id = uuid::Uuid::new_v4().to_string();

            match api.verify_email_otp(&email, &code, Some(&device_id)).await {
                Ok(auth) => complete_auth_session(state, api, auth, device_id, dev_name, hostname).await,
                Err(e) => IpcResponse::Error {
                    code: "OTP_VERIFY_FAILED".to_string(),
                    message: e.to_string(),
                },
            }
        }
        IpcRequest::Register {
            email,
            password,
            device_name,
        } => {
            let api = { state.read().await.api.clone() };
            let hostname = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "WINDOWS-PC".into());
            let dev_name = device_name
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| hostname.clone());
            let device_id = uuid::Uuid::new_v4().to_string();

            match api.register(&email, &password).await {
                Ok(auth) => complete_auth_session(state, api, auth, device_id, dev_name, hostname).await,
                Err(e) => IpcResponse::Error {
                    code: "REGISTER_FAILED".to_string(),
                    message: e.to_string(),
                },
            }
        }
        IpcRequest::Login {
            email,
            password,
            device_name,
        } => {
            let api = { state.read().await.api.clone() };
            let hostname = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "WINDOWS-PC".into());
            let dev_name = device_name
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| hostname.clone());
            let device_id = uuid::Uuid::new_v4().to_string();

            match api.login(&email, &password, Some(&device_id)).await {
                Ok(auth) => complete_auth_session(state, api, auth, device_id, dev_name, hostname).await,
                Err(e) => IpcResponse::Error {
                    code: "LOGIN_FAILED".to_string(),
                    message: e.to_string(),
                },
            }
        }
        IpcRequest::Logout => {
            let (api, rt) = {
                let guard = state.read().await;
                (
                    guard.api.clone(),
                    guard.session.as_ref().map(|s| s.refresh_token.clone()),
                )
            };
            if let Some(token) = rt {
                let _ = api.logout(&token).await;
            }
            let _ = clear_session(&default_session_path());
            let mut guard = state.write().await;
            guard.session = None;
            guard.access_token = None;
            IpcResponse::Ok
        }
        IpcRequest::ListDevices => {
            let (api, token) = {
                let guard = state.read().await;
                (guard.api.clone(), guard.access_token.clone())
            };
            let Some(token) = token else {
                return IpcResponse::Error {
                    code: "UNAUTHORIZED".to_string(),
                    message: "Not logged in".to_string(),
                };
            };
            match api.list_devices(&token).await {
                Ok(devices) => IpcResponse::Devices { devices },
                Err(e) => IpcResponse::Error {
                    code: "LIST_DEVICES_FAILED".to_string(),
                    message: e.to_string(),
                },
            }
        }
        IpcRequest::RenameDevice {
            device_id,
            device_name,
        } => {
            let (api, token) = {
                let guard = state.read().await;
                (guard.api.clone(), guard.access_token.clone())
            };
            let Some(token) = token else {
                return IpcResponse::Error {
                    code: "UNAUTHORIZED".to_string(),
                    message: "Not logged in".to_string(),
                };
            };
            match api
                .patch_device(
                    &token,
                    &device_id,
                    &PatchDeviceRequest {
                        device_name: Some(device_name),
                        ..Default::default()
                    },
                )
                .await
            {
                Ok(_) => IpcResponse::Ok,
                Err(e) => IpcResponse::Error {
                    code: "RENAME_DEVICE_FAILED".to_string(),
                    message: e.to_string(),
                },
            }
        }
        IpcRequest::DeleteDevice { device_id } => {
            let (api, token) = {
                let guard = state.read().await;
                (guard.api.clone(), guard.access_token.clone())
            };
            let Some(token) = token else {
                return IpcResponse::Error {
                    code: "UNAUTHORIZED".to_string(),
                    message: "Not logged in".to_string(),
                };
            };
            match api.delete_device(&token, &device_id).await {
                Ok(_) => IpcResponse::Ok,
                Err(e) => IpcResponse::Error {
                    code: "DELETE_DEVICE_FAILED".to_string(),
                    message: e.to_string(),
                },
            }
        }
        IpcRequest::SetAllowRemote { allow } => {
            let mut guard = state.write().await;
            let dev_id = if let Some(ref mut s) = guard.session {
                s.allow_remote = allow;
                let _ = save_session(&default_session_path(), s);
                Some(s.device_id.clone())
            } else {
                None
            };
            if let Some(dev_id) = dev_id {
                let api = guard.api.clone();
                let token = guard.access_token.clone();
                drop(guard);
                if let Some(t) = token {
                    let _ = api
                        .patch_device(
                            &t,
                            &dev_id,
                            &PatchDeviceRequest {
                                allow_remote: Some(allow),
                                ..Default::default()
                            },
                        )
                        .await;
                }
                return IpcResponse::Ok;
            }
            IpcResponse::Error {
                code: "UNAUTHORIZED".to_string(),
                message: "Not logged in".to_string(),
            }
        }
        IpcRequest::SetKeepAwake { enabled } => {
            set_keep_awake(enabled);
            let mut guard = state.write().await;
            if let Some(ref mut s) = guard.session {
                s.keep_awake = enabled;
                let _ = save_session(&default_session_path(), s);
            }
            IpcResponse::Ok
        }
        IpcRequest::SetPreferVirtualDisplay { prefer } => {
            let mut guard = state.write().await;
            let dev_id = if let Some(ref mut s) = guard.session {
                s.prefer_virtual_display = prefer;
                let _ = save_session(&default_session_path(), s);
                Some(s.device_id.clone())
            } else {
                None
            };
            if let Some(dev_id) = dev_id {
                let api = guard.api.clone();
                let token = guard.access_token.clone();
                drop(guard);
                if let Some(t) = token {
                    let _ = api
                        .patch_device(
                            &t,
                            &dev_id,
                            &PatchDeviceRequest {
                                prefer_virtual_display: Some(prefer),
                                ..Default::default()
                            },
                        )
                        .await;
                }
                return IpcResponse::Ok;
            }
            IpcResponse::Error {
                code: "UNAUTHORIZED".to_string(),
                message: "Not logged in".to_string(),
            }
        }
        IpcRequest::DisconnectSession => {
            let mut guard = state.write().await;
            guard.active_controlled_by = None;
            IpcResponse::Ok
        }
    }
}
