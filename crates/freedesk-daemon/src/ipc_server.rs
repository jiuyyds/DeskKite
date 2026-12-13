use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::Arc;

use freedesk_core::api::{ApiClient, AuthSessionResponse, PatchDeviceRequest, RegisterDeviceRequest};
use freedesk_core::ipc::{
    DaemonStatus, IpcRequest, IpcResponse, MeshPeerStatus, RuntimeStatus,
};
use freedesk_core::NAMED_PIPE_PATH;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::sync::{Mutex, RwLock};
use tracing::{error, info, warn};
use windows_sys::Win32::Foundation::{LocalFree, HLOCAL};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};

use crate::controller::StreamManager;
use crate::credentials::{
    clear_session, default_embedded_sunshine_auth_path, default_session_path,
    default_sunshine_auth_path, load_sunshine_auth, save_session, save_sunshine_auth,
    StoredSession, SunshineAuth,
};
use crate::display::probe_active_displays;
use crate::easytier::{derive_deterministic_ipv4, EasyTierManager};
use crate::embedded_sunshine::EMBEDDED_SUNSHINE_HTTP_PORT;
use crate::power::set_keep_awake;
use crate::runtime_paths::RuntimePaths;
use crate::sunshine::{self, EXTERNAL_SUNSHINE_HTTP_PORT};

const DEFAULT_PUBLIC_NODES: &[&str] = &[
    "tcp://183.230.36.171:11010",
    "tcp://easytier.weiai.org.cn:11010",
    "tcp://et-cn-02.kivotos.online:11010",
    "tcp://et1.fuis.top:11010",
    "wss://et.chinokou.cn",
    "tcp://et.sumnight.top:11010",
];

#[derive(Debug)]
pub struct DaemonState {
    pub api: ApiClient,
    pub session: Option<StoredSession>,
    pub access_token: Option<String>,
    pub virtual_ip: Option<String>,
    pub active_controlled_by: Option<String>,
    pub mesh_peers: Vec<MeshPeerStatus>,
    pub active_mesh_secret: Option<String>,
    pub easytier_error: Option<String>,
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

#[derive(Clone)]
pub struct DaemonContext {
    pub state: Arc<RwLock<DaemonState>>,
    pub easy: Arc<Mutex<EasyTierManager>>,
    pub stream: Arc<Mutex<StreamManager>>,
    pub paths: RuntimePaths,
    pub is_service_mode: bool,
}

pub async fn start_account_mesh_if_possible(ctx: &DaemonContext) {
    let (api, token, mesh, dev_id, dev_name) = {
        let guard = ctx.state.read().await;
        (
            guard.api.clone(),
            guard.access_token.clone(),
            guard.session.as_ref().map(|s| s.mesh.clone()),
            guard.session.as_ref().map(|s| s.device_id.clone()),
            guard
                .session
                .as_ref()
                .map(|s| s.device_name.clone())
                .unwrap_or_else(|| {
                    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "WINDOWS-PC".into())
                }),
        )
    };

    let Some(mesh) = mesh else {
        return;
    };

    let mut peer_uris: Vec<String> = if let Some(ref t) = token {
        match api.network_bootstrap(t).await {
            Ok(b) => b.public_nodes.into_iter().map(|n| n.uri).collect(),
            Err(_) => Vec::new(),
        }
    } else {
        Vec::new()
    };
    if peer_uris.is_empty() {
        peer_uris = DEFAULT_PUBLIC_NODES.iter().map(|s| (*s).to_string()).collect();
    }

    let seed = dev_id.clone().unwrap_or_else(|| dev_name.clone());
    let ipv4_cidr = derive_deterministic_ipv4(&seed);

    let (start_res, assigned_ip) = {
        let mut easy = ctx.easy.lock().await;
        let res = easy
            .start(
                mesh.network_name,
                mesh.network_secret.clone(),
                dev_name,
                peer_uris,
                Some(ipv4_cidr),
            )
            .await;
        let ip = easy.assigned_ipv4();
        (res, ip)
    };

    match start_res {
        Ok(()) => {
            {
                let mut guard = ctx.state.write().await;
                guard.active_mesh_secret = Some(mesh.network_secret);
                guard.easytier_error = None;
                if assigned_ip.is_some() {
                    guard.virtual_ip = assigned_ip.clone();
                }
            }
            if let (Some(t), Some(id), Some(ip)) = (token, dev_id, assigned_ip) {
                let _ = api.heartbeat(&t, &id, Some(&ip)).await;
            }
        }
        Err(e) => {
            warn!("EasyTier start skipped/failed: {e}");
            let mut guard = ctx.state.write().await;
            guard.easytier_error = Some(e);
        }
    }
}

/// Grants LocalSystem + Administrators full access and Authenticated Users read/write access
/// so interactive desktop UI processes can talk to `FreeDeskService` (Session 0 LocalSystem).
const PIPE_SDDL: &str = "D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;AU)";

fn create_pipe_server(first_instance: bool) -> Result<NamedPipeServer, String> {
    let mut sddl_wide: Vec<u16> = PIPE_SDDL.encode_utf16().chain(std::iter::once(0)).collect();
    let mut sd: PSECURITY_DESCRIPTOR = null_mut();

    let converted = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl_wide.as_mut_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            null_mut(),
        )
    };

    if converted == 0 || sd.is_null() {
        return Err("failed to build Named Pipe security descriptor".to_string());
    }

    let mut sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd,
        bInheritHandle: 0,
    };

    let mut opts = ServerOptions::new();
    if first_instance {
        opts.first_pipe_instance(true);
    }

    let created = unsafe {
        opts.create_with_security_attributes_raw(NAMED_PIPE_PATH, &mut sa as *mut _ as *mut c_void)
    };
    unsafe {
        LocalFree(sd as HLOCAL);
    }
    created.map_err(|e| format!("failed to create named pipe {NAMED_PIPE_PATH}: {e}"))
}

pub async fn run_named_pipe_server(ctx: DaemonContext) -> Result<(), String> {
    let mut server = create_pipe_server(true)?;

    info!("Named pipe IPC listening on {}", NAMED_PIPE_PATH);

    loop {
        if let Err(e) = server.connect().await {
            error!("named pipe connect error: {e}");
            continue;
        }
        let connected = server;
        server = create_pipe_server(false)?;

        let c = ctx.clone();
        tokio::spawn(async move {
            let (reader, mut writer) = tokio::io::split(connected);
            let mut lines = BufReader::new(reader).lines();

            while let Ok(Some(line)) = lines.next_line().await {
                if line.trim().is_empty() {
                    continue;
                }
                let resp = match serde_json::from_str::<IpcRequest>(&line) {
                    Ok(req) => handle_request(&c, req).await,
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
    ctx: &DaemonContext,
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

    let status = {
        let mut guard = ctx.state.write().await;
        guard.access_token = Some(auth.access_token);
        guard.session = Some(stored);
        guard.to_status()
    };

    start_account_mesh_if_possible(ctx).await;
    IpcResponse::Status { status }
}

async fn handle_request(ctx: &DaemonContext, req: IpcRequest) -> IpcResponse {
    match req {
        IpcRequest::Ping => IpcResponse::Pong,
        IpcRequest::GetStatus => {
            let guard = ctx.state.read().await;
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
        IpcRequest::GetRuntimeStatus => {
            let embedded_info = sunshine::probe_sunshine(EMBEDDED_SUNSHINE_HTTP_PORT)
                .await
                .ok();
            let sunshine_info = if embedded_info.is_some() {
                embedded_info
            } else {
                sunshine::probe_sunshine(EXTERNAL_SUNSHINE_HTTP_PORT)
                    .await
                    .ok()
            };
            let embedded_creds_saved =
                load_sunshine_auth(&default_embedded_sunshine_auth_path())
                    .ok()
                    .flatten()
                    .is_some();
            let external_creds_saved = load_sunshine_auth(&default_sunshine_auth_path())
                .ok()
                .flatten()
                .is_some();
            let sunshine_credentials_saved = embedded_creds_saved || external_creds_saved;

            let (active_stream_target, active_quality_tier, last_probe_mbps, last_probe_rtt_ms) = {
                let st = ctx.stream.lock().await;
                match &st.active {
                    Some(a) => (
                        Some(a.target_name.clone()),
                        Some(a.current_tier.clone()),
                        Some(a.last_probe_mbps),
                        Some(a.last_probe_rtt_ms),
                    ),
                    None => (None, None, None, None),
                }
            };

            let easytier_error = { ctx.state.read().await.easytier_error.clone() };
            IpcResponse::RuntimeStatus {
                runtime: RuntimeStatus {
                    easytier_ready: ctx.paths.easytier_ready(),
                    moonlight_ready: ctx.paths.moonlight_ready(),
                    sunshine_online: sunshine_info.is_some(),
                    sunshine_hostname: sunshine_info.map(|s| s.hostname),
                    sunshine_credentials_saved,
                    is_elevated_or_service: ctx.is_service_mode,
                    active_stream_target,
                    active_quality_tier,
                    last_probe_mbps,
                    last_probe_rtt_ms,
                    easytier_error,
                },
            }
        }
        IpcRequest::GetActiveMeshSecret => {
            let guard = ctx.state.read().await;
            let secret = guard
                .active_mesh_secret
                .clone()
                .or_else(|| guard.session.as_ref().map(|s| s.mesh.network_secret.clone()));
            IpcResponse::MeshSecret { secret }
        }
        IpcRequest::ConfigureSunshineAuth { username, password } => {
            if username.trim().is_empty() || password.is_empty() {
                return IpcResponse::Error {
                    code: "INVALID_INPUT".to_string(),
                    message: "Sunshine/Apollo 用户名和密码不能为空".to_string(),
                };
            }
            match save_sunshine_auth(
                &default_sunshine_auth_path(),
                &SunshineAuth {
                    username: username.trim().to_string(),
                    password,
                },
            ) {
                Ok(()) => IpcResponse::Ok,
                Err(message) => IpcResponse::Error {
                    code: "SAVE_FAILED".to_string(),
                    message,
                },
            }
        }
        IpcRequest::StartMesh {
            network_name,
            network_secret,
            peer_uris,
            hostname,
            ipv4,
        } => {
            let host = hostname
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| {
                    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "WINDOWS-PC".into())
                });
            let peers = if peer_uris.is_empty() {
                DEFAULT_PUBLIC_NODES.iter().map(|s| (*s).to_string()).collect()
            } else {
                peer_uris
            };
            let (res, assigned_ip) = {
                let mut easy = ctx.easy.lock().await;
                let res = easy
                    .start(network_name, network_secret.clone(), host, peers, ipv4)
                    .await;
                let ip = easy.assigned_ipv4();
                (res, ip)
            };
            match res {
                Ok(()) => {
                    let mut guard = ctx.state.write().await;
                    guard.active_mesh_secret = Some(network_secret);
                    guard.easytier_error = None;
                    if assigned_ip.is_some() {
                        guard.virtual_ip = assigned_ip;
                    }
                    IpcResponse::Ok
                }
                Err(message) => {
                    let mut guard = ctx.state.write().await;
                    guard.easytier_error = Some(message.clone());
                    IpcResponse::Error {
                        code: "MESH_START_FAILED".to_string(),
                        message,
                    }
                }
            }
        }
        IpcRequest::StopMesh => {
            {
                let mut easy = ctx.easy.lock().await;
                easy.stop().await;
            }
            {
                let mut guard = ctx.state.write().await;
                guard.virtual_ip = None;
                guard.mesh_peers.clear();
                guard.active_mesh_secret = None;
            }
            // If logged in, restore account mesh automatically
            start_account_mesh_if_possible(ctx).await;
            IpcResponse::Ok
        }
        IpcRequest::StartRemoteControl {
            target_ip,
            target_name,
            mesh_secret,
            quality_mode,
            force_virtual_display,
        } => {
            let peers = { ctx.state.read().await.mesh_peers.clone() };
            let mut stream = ctx.stream.lock().await;
            match stream
                .connect(
                    target_ip,
                    target_name,
                    mesh_secret,
                    quality_mode,
                    force_virtual_display,
                    &peers,
                )
                .await
            {
                Ok(result) => IpcResponse::StreamConnected { result },
                Err(message) => IpcResponse::Error {
                    code: "STREAM_CONNECT_FAILED".to_string(),
                    message,
                },
            }
        }
        IpcRequest::SwitchStreamQuality { quality_mode } => {
            let mut stream = ctx.stream.lock().await;
            match stream.switch_quality(quality_mode).await {
                Ok(tier) => IpcResponse::QualityRecommendation { tier },
                Err(message) => IpcResponse::Error {
                    code: "SWITCH_QUALITY_FAILED".to_string(),
                    message,
                },
            }
        }
        IpcRequest::SendEmailOtp { email } => {
            let api = { ctx.state.read().await.api.clone() };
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
            let api = { ctx.state.read().await.api.clone() };
            let hostname = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "WINDOWS-PC".into());
            let dev_name = device_name
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| hostname.clone());
            let device_id = uuid::Uuid::new_v4().to_string();

            match api.verify_email_otp(&email, &code, Some(&device_id)).await {
                Ok(auth) => complete_auth_session(ctx, api, auth, device_id, dev_name, hostname).await,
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
            let api = { ctx.state.read().await.api.clone() };
            let hostname = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "WINDOWS-PC".into());
            let dev_name = device_name
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| hostname.clone());
            let device_id = uuid::Uuid::new_v4().to_string();

            match api.register(&email, &password).await {
                Ok(auth) => complete_auth_session(ctx, api, auth, device_id, dev_name, hostname).await,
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
            let api = { ctx.state.read().await.api.clone() };
            let hostname = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "WINDOWS-PC".into());
            let dev_name = device_name
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| hostname.clone());
            let device_id = uuid::Uuid::new_v4().to_string();

            match api.login(&email, &password, Some(&device_id)).await {
                Ok(auth) => complete_auth_session(ctx, api, auth, device_id, dev_name, hostname).await,
                Err(e) => IpcResponse::Error {
                    code: "LOGIN_FAILED".to_string(),
                    message: e.to_string(),
                },
            }
        }
        IpcRequest::Logout => {
            {
                let mut stream = ctx.stream.lock().await;
                stream.disconnect().await;
            }
            {
                let mut easy = ctx.easy.lock().await;
                easy.stop().await;
            }
            let (api, rt) = {
                let guard = ctx.state.read().await;
                (
                    guard.api.clone(),
                    guard.session.as_ref().map(|s| s.refresh_token.clone()),
                )
            };
            if let Some(token) = rt {
                let _ = api.logout(&token).await;
            }
            let _ = clear_session(&default_session_path());
            let mut guard = ctx.state.write().await;
            guard.session = None;
            guard.access_token = None;
            guard.virtual_ip = None;
            guard.mesh_peers.clear();
            guard.active_mesh_secret = None;
            IpcResponse::Ok
        }
        IpcRequest::ListDevices => {
            let (api, token) = {
                let guard = ctx.state.read().await;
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
                let guard = ctx.state.read().await;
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
                let guard = ctx.state.read().await;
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
            let mut guard = ctx.state.write().await;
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
            let mut guard = ctx.state.write().await;
            if let Some(ref mut s) = guard.session {
                s.keep_awake = enabled;
                let _ = save_session(&default_session_path(), s);
            }
            IpcResponse::Ok
        }
        IpcRequest::SetPreferVirtualDisplay { prefer } => {
            let mut guard = ctx.state.write().await;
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
            {
                let mut stream = ctx.stream.lock().await;
                stream.disconnect().await;
            }
            let mut guard = ctx.state.write().await;
            guard.active_controlled_by = None;
            IpcResponse::Ok
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_pipe_security_descriptor_from_sddl() {
        let mut sddl_wide: Vec<u16> = PIPE_SDDL.encode_utf16().chain(std::iter::once(0)).collect();
        let mut sd: PSECURITY_DESCRIPTOR = null_mut();
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl_wide.as_mut_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                null_mut(),
            )
        };
        assert_ne!(ok, 0);
        assert!(!sd.is_null());
        unsafe {
            LocalFree(sd as HLOCAL);
        }
    }
}
