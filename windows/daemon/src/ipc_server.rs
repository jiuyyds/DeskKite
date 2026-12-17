use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::Arc;
use std::time::{Duration, Instant};

use freedesk_core::api::{
    derive_stable_device_id, ApiClient, ApiError, AuthSessionResponse, PatchDeviceRequest,
    RegisterDeviceRequest,
};
use freedesk_core::lan::{LanConsentManager, LanPeer};
use freedesk_core::mesh::derive_deterministic_ipv4;
use freedesk_core::model::MeshPeerStatus;
use freedesk_windows_ipc::{DaemonStatus, IpcRequest, IpcResponse, RuntimeStatus, NAMED_PIPE_PATH};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::sync::{Mutex, Notify, RwLock};
use tracing::{error, info, warn};
use windows_sys::Win32::Foundation::{LocalFree, HLOCAL};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};

use crate::credentials::{
    clear_session, default_session_path, save_session, StoredSession,
};
use crate::display::probe_active_displays;
use crate::easytier::EasyTierManager;
use crate::host_gateway::{disconnect_capture_agent, probe_capture_health};
use crate::lan_discovery::now_epoch_ms;
use crate::lan_network::collect_lan_ip_strings;
use crate::native_stream::server::stream_port;
use crate::power::set_keep_awake;
use crate::runtime_paths::RuntimePaths;
use crate::updater::UpdaterController;

const DEFAULT_PUBLIC_NODES: &[&str] = &[
    "tcp://183.230.36.171:11010",
    "tcp://easytier.weiai.org.cn:11010",
    "tcp://et-cn-02.kivotos.online:11010",
    "tcp://et1.fuis.top:11010",
    "wss://et.chinokou.cn",
    "tcp://et.sumnight.top:11010",
];

fn parse_peer_uri_host_port(uri: &str) -> Option<(String, u16)> {
    let trimmed = uri.trim();
    let (scheme, rest) = trimmed.split_once("://")?;
    let authority = rest.split('/').next()?.trim();
    if authority.is_empty() {
        return None;
    }
    if let Some((host, port_str)) = authority.rsplit_once(':') {
        if let Ok(port) = port_str.parse::<u16>() {
            return Some((host.trim_matches(['[', ']']).to_string(), port));
        }
    }
    let default_port = match scheme.to_ascii_lowercase().as_str() {
        "wss" | "https" => 443,
        "ws" | "http" => 80,
        _ => 11010,
    };
    Some((authority.trim_matches(['[', ']']).to_string(), default_port))
}

async fn select_fastest_peer_uris(uris: Vec<String>, max_keep: usize) -> Vec<String> {
    if uris.len() <= max_keep || max_keep == 0 {
        return uris;
    }
    let mut set = tokio::task::JoinSet::new();
    for (idx, uri) in uris.iter().cloned().enumerate() {
        set.spawn(async move {
            let Some((host, port)) = parse_peer_uri_host_port(&uri) else {
                return (idx, uri, None);
            };
            let t0 = Instant::now();
            let ok = tokio::time::timeout(
                Duration::from_millis(1200),
                tokio::net::TcpStream::connect((host.as_str(), port)),
            )
            .await
            .is_ok_and(|r| r.is_ok());
            let rtt = ok.then(|| t0.elapsed());
            (idx, uri, rtt)
        });
    }

    let mut reachable: Vec<(Duration, usize, String)> = Vec::new();
    while let Some(res) = set.join_next().await {
        if let Ok((idx, uri, Some(rtt))) = res {
            reachable.push((rtt, idx, uri));
        }
    }
    if reachable.len() < 2 {
        return uris;
    }
    reachable.sort_by_key(|(rtt, idx, _)| (*rtt, *idx));
    let selected: Vec<String> = reachable
        .into_iter()
        .take(max_keep)
        .map(|(_, _, uri)| uri)
        .collect();
    info!("Selected fastest EasyTier public nodes: {:?}", selected);
    selected
}

#[derive(Debug, Clone)]
pub struct PendingAuthLogin {
    pub auth: AuthSessionResponse,
    pub device_id: String,
    pub device_name: String,
    pub hostname: String,
    pub created_at: Instant,
}

#[derive(Debug)]
pub struct DaemonState {
    pub api: ApiClient,
    pub session: Option<StoredSession>,
    pub access_token: Option<String>,
    pub virtual_ip: Option<String>,
    pub local_machine_id: String,
    pub lan_ips: Vec<String>,
    pub lan_peers: Vec<LanPeer>,
    pub lan_discoverable: bool,
    pub active_pairing_code: Option<String>,
    pub lan_consent: LanConsentManager,
    pub last_ui_poll: Option<Instant>,
    pub lan_scan_notify: Arc<Notify>,
    pub active_controlled_by: Option<String>,
    pub controlled_since: Option<Instant>,
    pub active_controlling: Option<String>,
    pub mesh_peers: Vec<MeshPeerStatus>,
    pub active_mesh_secret: Option<String>,
    pub easytier_error: Option<String>,
    pub pending_auth: Option<PendingAuthLogin>,
}

impl DaemonState {
    pub fn to_status(&mut self) -> DaemonStatus {
        let pending_lan_request = self.lan_consent.pending_request(now_epoch_ms());
        let (logged_in, user, device_id, allow_remote, keep_awake, prefer_virtual_display) =
            match &self.session {
                Some(s) => (
                    true,
                    Some(freedesk_core::api::UserInfo {
                        id: s.user_id.clone(),
                        email: s.email.clone(),
                        has_password: s.has_password,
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
            lan_ips: self.lan_ips.clone(),
            allow_remote,
            keep_awake,
            prefer_virtual_display,
            lan_discoverable: self.lan_discoverable,
            active_controlled_by: self.active_controlled_by.clone(),
            active_controlling: self.active_controlling.clone(),
            mesh_peers: self.mesh_peers.clone(),
            lan_peers: self.lan_peers.clone(),
            pending_lan_request,
        }
    }

    pub fn effective_device_id(&self) -> String {
        self.session
            .as_ref()
            .map(|s| s.device_id.clone())
            .unwrap_or_else(|| self.local_machine_id.clone())
    }

    pub fn effective_device_name(&self) -> String {
        self.session
            .as_ref()
            .map(|s| s.device_name.clone())
            .unwrap_or_else(|| {
                std::env::var("COMPUTERNAME").unwrap_or_else(|_| "WINDOWS-PC".into())
            })
    }
}

#[derive(Clone)]
pub struct DaemonContext {
    pub state: Arc<RwLock<DaemonState>>,
    pub easy: Arc<Mutex<EasyTierManager>>,
    pub refresh_lock: Arc<Mutex<()>>,
    pub paths: RuntimePaths,
    pub is_service_mode: bool,
    pub updater: UpdaterController,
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
    let peer_uris = select_fastest_peer_uris(peer_uris, 3).await;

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
            let lan_ips = collect_lan_ip_strings();
            {
                let mut guard = ctx.state.write().await;
                guard.active_mesh_secret = Some(mesh.network_secret);
                guard.easytier_error = None;
                guard.lan_ips = lan_ips.clone();
                if assigned_ip.is_some() {
                    guard.virtual_ip = assigned_ip.clone();
                }
            }
            if let (Some(t), Some(id), Some(ip)) = (token, dev_id, assigned_ip) {
                let _ = api.heartbeat_with_lan(&t, &id, Some(&ip), &lan_ips).await;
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

pub async fn force_local_logout(ctx: &DaemonContext, notify_server_offline: bool) {
    disconnect_capture_agent().await;
    {
        let mut easy = ctx.easy.lock().await;
        easy.stop().await;
    }
    let (api, access_token, rt, dev_id) = {
        let guard = ctx.state.read().await;
        (
            guard.api.clone(),
            guard.access_token.clone(),
            guard.session.as_ref().map(|s| s.refresh_token.clone()),
            guard.session.as_ref().map(|s| s.device_id.clone()),
        )
    };
    if notify_server_offline {
        if let (Some(tok), Some(id)) = (access_token.as_deref(), dev_id.as_deref()) {
            let _ = tokio::time::timeout(
                std::time::Duration::from_secs(2),
                api.device_offline(tok, id),
            )
            .await;
        }
        if let Some(token) = rt.as_deref() {
            let _ = tokio::time::timeout(
                std::time::Duration::from_secs(2),
                api.logout_device(token, dev_id.as_deref()),
            )
            .await;
        }
    }
    let _ = clear_session(&default_session_path());
    {
        let mut guard = ctx.state.write().await;
        guard.session = None;
        guard.access_token = None;
        guard.virtual_ip = None;
        guard.mesh_peers.clear();
        guard.active_mesh_secret = None;
        guard.active_pairing_code = None;
        guard.lan_consent.revoke_active_grant();
        guard.active_controlled_by = None;
        guard.controlled_since = None;
        guard.active_controlling = None;
    }
    set_keep_awake(false);
    ctx.updater.reconnect_push();
}

pub async fn refresh_daemon_access_token(ctx: &DaemonContext) -> Result<String, String> {
    let stale_access = {
        let guard = ctx.state.read().await;
        guard.access_token.clone()
    };
    let _refresh_guard = ctx.refresh_lock.lock().await;
    let (api, rt, current_access) = {
        let guard = ctx.state.read().await;
        (
            guard.api.clone(),
            guard.session.as_ref().map(|s| s.refresh_token.clone()),
            guard.access_token.clone(),
        )
    };
    if let Some(fresh) = current_access {
        if stale_access.as_deref() != Some(fresh.as_str()) {
            return Ok(fresh);
        }
    }
    let Some(rt) = rt else {
        return Err("Not logged in".to_string());
    };
    match api.refresh(&rt).await {
        Ok(refreshed) => {
            let new_access = refreshed.access_token.clone();
            let mut guard = ctx.state.write().await;
            guard.access_token = Some(new_access.clone());
            if let Some(ref mut s) = guard.session {
                s.refresh_token = refreshed.refresh_token;
                s.mesh = refreshed.mesh;
                s.has_password = refreshed.user.has_password;
                let _ = save_session(&default_session_path(), s);
            }
            Ok(new_access)
        }
        Err(ApiError::Remote { status: 401, message, .. }) => {
            warn!("Refresh token rejected (401); forcing local logout: {message}");
            force_local_logout(ctx, false).await;
            Err(message)
        }
        Err(e) => Err(e.to_string()),
    }
}

async fn complete_auth_session(
    ctx: &DaemonContext,
    api: ApiClient,
    auth: AuthSessionResponse,
    device_id: String,
    device_name: String,
    hostname: String,
    evict_device_id: Option<String>,
) -> IpcResponse {
    let lan_ips = collect_lan_ip_strings();
    let machine_id = { ctx.state.read().await.local_machine_id.clone() };
    let registered = match api
        .register_device(
            &auth.access_token,
            &RegisterDeviceRequest {
                id: Some(device_id.clone()),
                device_name: device_name.clone(),
                hostname: hostname.clone(),
                os: freedesk_core::api::PLATFORM.into(),
                device_pubkey: None,
                machine_id: Some(machine_id),
                virtual_ip: None,
                lan_ips: lan_ips.clone(),
                allow_remote: true,
                prefer_virtual_display: false,
                evict_device_id,
            },
        )
        .await
    {
        Ok(dev) => dev,
        Err(ApiError::DeviceLimitReached {
            max_devices,
            message,
            devices,
        }) => {
            let mut guard = ctx.state.write().await;
            guard.pending_auth = Some(PendingAuthLogin {
                auth,
                device_id,
                device_name,
                hostname,
                created_at: Instant::now(),
            });
            return IpcResponse::DeviceLimitReached {
                max_devices,
                message,
                devices,
            };
        }
        Err(e) => {
            return IpcResponse::Error {
                code: "DEVICE_REGISTER_FAILED".to_string(),
                message: e.to_string(),
            };
        }
    };

    let final_device_id = registered.id;
    let lan_discoverable = ctx.state.read().await.lan_discoverable;
    let stored = StoredSession {
        email: auth.user.email.clone(),
        user_id: auth.user.id.clone(),
        device_id: final_device_id.clone(),
        device_name,
        refresh_token: auth.refresh_token,
        mesh: auth.mesh,
        allow_remote: true,
        keep_awake: true,
        prefer_virtual_display: false,
        lan_discoverable,
        has_password: auth.user.has_password,
    };

    if let Err(e) = save_session(&default_session_path(), &stored) {
        warn!("failed to persist DPAPI session: {e}");
    }
    set_keep_awake(true);

    let access_tok = auth.access_token.clone();
    let status = {
        let mut guard = ctx.state.write().await;
        guard.pending_auth = None;
        guard.access_token = Some(auth.access_token);
        guard.session = Some(stored);
        guard.lan_ips = lan_ips.clone();
        guard.to_status()
    };

    // Immediately sync online state to cloud & bind UpdateHub WebSocket to our device_id.
    ctx.updater.reconnect_push();
    let _ = api
        .heartbeat_with_lan(&access_tok, &final_device_id, None, &lan_ips)
        .await;
    start_account_mesh_if_possible(ctx).await;
    IpcResponse::Status { status }
}

async fn handle_request(ctx: &DaemonContext, req: IpcRequest) -> IpcResponse {
    match req {
        IpcRequest::Ping => IpcResponse::Pong,
        IpcRequest::GetStatus => {
            let mut guard = ctx.state.write().await;
            guard.last_ui_poll = Some(Instant::now());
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
            let health = probe_capture_health().await;
            let (easytier_error, active_stream_target) = {
                let guard = ctx.state.read().await;
                (guard.easytier_error.clone(), guard.active_controlling.clone())
            };
            IpcResponse::RuntimeStatus {
                runtime: RuntimeStatus {
                    easytier_ready: ctx.paths.easytier_ready(),
                    capture_ready: health.online,
                    encoder_name: health.encoder,
                    is_elevated_or_service: ctx.is_service_mode,
                    active_stream_target,
                    active_quality_tier: None,
                    last_probe_mbps: None,
                    last_probe_rtt_ms: None,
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
        IpcRequest::StartMesh {
            network_name,
            network_secret,
            peer_uris,
            hostname,
            ipv4,
            pairing_code,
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
            let peers = select_fastest_peer_uris(peers, 3).await;
            let (res, assigned_ip) = {
                let mut easy = ctx.easy.lock().await;
                let res = easy
                    .start(network_name, network_secret.clone(), host, peers, ipv4)
                    .await;
                let ip = easy.assigned_ipv4();
                (res, ip)
            };
            let normalized_pairing = pairing_code
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            match res {
                Ok(()) => {
                    let mut guard = ctx.state.write().await;
                    guard.active_mesh_secret = Some(network_secret);
                    guard.active_pairing_code = normalized_pairing;
                    guard.easytier_error = None;
                    if assigned_ip.is_some() {
                        guard.virtual_ip = assigned_ip;
                    }
                    IpcResponse::Ok
                }
                Err(message) => {
                    let mut guard = ctx.state.write().await;
                    // Keep active_pairing_code + secret in case controller/host uses LAN direct without EasyTier.
                    if normalized_pairing.is_some() {
                        guard.active_mesh_secret = Some(network_secret);
                        guard.active_pairing_code = normalized_pairing;
                    }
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
                guard.active_pairing_code = None;
                guard.lan_consent.revoke_active_grant();
            }
            // If logged in, restore account mesh automatically
            start_account_mesh_if_possible(ctx).await;
            IpcResponse::Ok
        }
        IpcRequest::WaitP2pReady {
            target_ip,
            timeout_ms,
        } => {
            let target = target_ip.trim().to_string();
            let max_wait = Duration::from_millis(timeout_ms.clamp(500, 6_000));
            let deadline = Instant::now() + max_wait;

            let query_now = || async {
                let mut easy = ctx.easy.lock().await;
                if !easy.is_active() {
                    return Vec::new();
                }
                easy.query_peers().await.unwrap_or_default()
            };

            let mut peers = query_now().await;
            let mut is_p2p = peers.iter().any(|p| p.ipv4 == target && p.is_p2p);

            if !is_p2p && !target.is_empty() && target != "127.0.0.1" {
                // Send a lightweight ping to wake EasyTier's route & trigger NAT hole punching.
                let ping_ip = target.clone();
                let gw_port = crate::host_gateway::gateway_port();
                tokio::spawn(async move {
                    if let Ok(client) = reqwest::Client::builder()
                        .no_proxy()
                        .timeout(Duration::from_millis(1200))
                        .build()
                    {
                        let _ = client
                            .get(format!("http://{ping_ip}:{gw_port}/probe/ping"))
                            .send()
                            .await;
                    }
                });

                while Instant::now() < deadline {
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    peers = query_now().await;
                    if peers.iter().any(|p| p.ipv4 == target && p.is_p2p) {
                        is_p2p = true;
                        break;
                    }
                }
            }

            if !peers.is_empty() {
                let mut guard = ctx.state.write().await;
                guard.mesh_peers = peers.clone();
            }
            IpcResponse::P2pReady { peers, is_p2p }
        }
        IpcRequest::StartRemoteControl { .. } | IpcRequest::SwitchStreamQuality { .. } => {
            IpcResponse::Error {
                code: "CLIENT_MANAGED".to_string(),
                message: "原生远程桌面流由桌面客户端发起并调节".to_string(),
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
            let (api, machine_id) = {
                let guard = ctx.state.read().await;
                (guard.api.clone(), guard.local_machine_id.clone())
            };
            let hostname = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "WINDOWS-PC".into());
            let dev_name = device_name
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| hostname.clone());
            let device_id = derive_stable_device_id(&machine_id, &email);

            match api.verify_email_otp(&email, &code, Some(&device_id)).await {
                Ok(auth) => complete_auth_session(ctx, api, auth, device_id, dev_name, hostname, None).await,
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
            let (api, machine_id) = {
                let guard = ctx.state.read().await;
                (guard.api.clone(), guard.local_machine_id.clone())
            };
            let hostname = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "WINDOWS-PC".into());
            let dev_name = device_name
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| hostname.clone());
            let device_id = derive_stable_device_id(&machine_id, &email);

            match api.register(&email, &password).await {
                Ok(auth) => complete_auth_session(ctx, api, auth, device_id, dev_name, hostname, None).await,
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
            let (api, machine_id) = {
                let guard = ctx.state.read().await;
                (guard.api.clone(), guard.local_machine_id.clone())
            };
            let hostname = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "WINDOWS-PC".into());
            let dev_name = device_name
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| hostname.clone());
            let device_id = derive_stable_device_id(&machine_id, &email);

            match api.login(&email, &password, Some(&device_id)).await {
                Ok(auth) => complete_auth_session(ctx, api, auth, device_id, dev_name, hostname, None).await,
                Err(e) => IpcResponse::Error {
                    code: "LOGIN_FAILED".to_string(),
                    message: e.to_string(),
                },
            }
        }
        IpcRequest::CompletePendingLoginWithEviction {
            evict_device_id,
            device_name,
        } => {
            let (api, pending) = {
                let mut guard = ctx.state.write().await;
                (guard.api.clone(), guard.pending_auth.take())
            };
            let Some(pending) = pending else {
                return IpcResponse::Error {
                    code: "NO_PENDING_LOGIN".to_string(),
                    message: "登录会话已过期，请重新登录".to_string(),
                };
            };
            if pending.created_at.elapsed() > Duration::from_secs(300) {
                return IpcResponse::Error {
                    code: "PENDING_LOGIN_EXPIRED".to_string(),
                    message: "登录会话已过期，请重新登录".to_string(),
                };
            }
            let dev_name = device_name
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(pending.device_name);
            complete_auth_session(
                ctx,
                api,
                pending.auth,
                pending.device_id,
                dev_name,
                pending.hostname,
                Some(evict_device_id),
            )
            .await
        }
        IpcRequest::CancelPendingLogin => {
            let (api, pending) = {
                let mut guard = ctx.state.write().await;
                (guard.api.clone(), guard.pending_auth.take())
            };
            if let Some(p) = pending {
                let _ = tokio::time::timeout(
                    Duration::from_secs(2),
                    api.logout_device(&p.auth.refresh_token, None),
                )
                .await;
            }
            IpcResponse::Ok
        }
        IpcRequest::SetPasswordWithOtp { code, new_password } => {
            let (api, token) = {
                let guard = ctx.state.read().await;
                (guard.api.clone(), guard.access_token.clone())
            };
            let Some(mut token) = token else {
                return IpcResponse::Error {
                    code: "UNAUTHORIZED".to_string(),
                    message: "Not logged in".to_string(),
                };
            };
            let mut res = api.set_password_with_otp(&token, &code, &new_password).await;
            if matches!(res, Err(ApiError::Remote { status: 401, .. })) {
                if let Ok(fresh) = refresh_daemon_access_token(ctx).await {
                    token = fresh;
                    res = api.set_password_with_otp(&token, &code, &new_password).await;
                }
            }
            match res {
                Ok(user) => {
                    let status = {
                        let mut guard = ctx.state.write().await;
                        if let Some(ref mut s) = guard.session {
                            s.has_password = user.has_password;
                            let _ = save_session(&default_session_path(), s);
                        }
                        guard.to_status()
                    };
                    IpcResponse::Status { status }
                }
                Err(e) => IpcResponse::Error {
                    code: "SET_PASSWORD_FAILED".to_string(),
                    message: e.to_string(),
                },
            }
        }
        IpcRequest::ChangePassword {
            old_password,
            new_password,
        } => {
            let (api, token) = {
                let guard = ctx.state.read().await;
                (guard.api.clone(), guard.access_token.clone())
            };
            let Some(mut token) = token else {
                return IpcResponse::Error {
                    code: "UNAUTHORIZED".to_string(),
                    message: "Not logged in".to_string(),
                };
            };
            let mut res = api
                .change_password(&token, &old_password, &new_password)
                .await;
            if matches!(res, Err(ApiError::Remote { status: 401, ref code, .. }) if code == "UNAUTHORIZED")
            {
                if let Ok(fresh) = refresh_daemon_access_token(ctx).await {
                    token = fresh;
                    res = api
                        .change_password(&token, &old_password, &new_password)
                        .await;
                }
            }
            match res {
                Ok(user) => {
                    let status = {
                        let mut guard = ctx.state.write().await;
                        if let Some(ref mut s) = guard.session {
                            s.has_password = user.has_password;
                            let _ = save_session(&default_session_path(), s);
                        }
                        guard.to_status()
                    };
                    IpcResponse::Status { status }
                }
                Err(e) => IpcResponse::Error {
                    code: "CHANGE_PASSWORD_FAILED".to_string(),
                    message: e.to_string(),
                },
            }
        }
        IpcRequest::ResetPasswordWithOtp {
            email,
            code,
            new_password,
        } => {
            let api = { ctx.state.read().await.api.clone() };
            match api
                .reset_password_with_otp(&email, &code, &new_password)
                .await
            {
                Ok(()) => {
                    let mut guard = ctx.state.write().await;
                    if let Some(ref mut s) = guard.session {
                        if s.email.eq_ignore_ascii_case(email.trim()) {
                            s.has_password = true;
                            let _ = save_session(&default_session_path(), s);
                        }
                    }
                    IpcResponse::Ok
                }
                Err(e) => IpcResponse::Error {
                    code: "RESET_PASSWORD_FAILED".to_string(),
                    message: e.to_string(),
                },
            }
        }
        IpcRequest::Logout => {
            force_local_logout(ctx, true).await;
            IpcResponse::Ok
        }
        IpcRequest::ListDevices => {
            let (api, token) = {
                let guard = ctx.state.read().await;
                (guard.api.clone(), guard.access_token.clone())
            };
            let Some(mut token) = token else {
                return IpcResponse::Error {
                    code: "UNAUTHORIZED".to_string(),
                    message: "Not logged in".to_string(),
                };
            };
            let mut res = api.list_devices(&token).await;
            if matches!(res, Err(ApiError::Remote { status: 401, .. })) {
                if let Ok(fresh) = refresh_daemon_access_token(ctx).await {
                    token = fresh;
                    res = api.list_devices(&token).await;
                }
            }
            match res {
                Ok(devices) => IpcResponse::Devices { devices },
                Err(e) => IpcResponse::Error {
                    code: "LIST_DEVICES_FAILED".to_string(),
                    message: e.to_string(),
                },
            }
        }
        IpcRequest::ReorderDevices { device_ids } => {
            let (api, token) = {
                let guard = ctx.state.read().await;
                (guard.api.clone(), guard.access_token.clone())
            };
            let Some(mut token) = token else {
                return IpcResponse::Error {
                    code: "UNAUTHORIZED".to_string(),
                    message: "Not logged in".to_string(),
                };
            };
            let mut res = api.reorder_devices(&token, &device_ids).await;
            if matches!(res, Err(ApiError::Remote { status: 401, .. })) {
                if let Ok(fresh) = refresh_daemon_access_token(ctx).await {
                    token = fresh;
                    res = api.reorder_devices(&token, &device_ids).await;
                }
            }
            match res {
                Ok(devices) => IpcResponse::Devices { devices },
                Err(e) => IpcResponse::Error {
                    code: "REORDER_DEVICES_FAILED".to_string(),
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
            let Some(mut token) = token else {
                return IpcResponse::Error {
                    code: "UNAUTHORIZED".to_string(),
                    message: "Not logged in".to_string(),
                };
            };
            let req_body = PatchDeviceRequest {
                device_name: Some(device_name),
                ..Default::default()
            };
            let mut res = api.patch_device(&token, &device_id, &req_body).await;
            if matches!(res, Err(ApiError::Remote { status: 401, .. })) {
                if let Ok(fresh) = refresh_daemon_access_token(ctx).await {
                    token = fresh;
                    res = api.patch_device(&token, &device_id, &req_body).await;
                }
            }
            match res {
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
            let Some(mut token) = token else {
                return IpcResponse::Error {
                    code: "UNAUTHORIZED".to_string(),
                    message: "Not logged in".to_string(),
                };
            };
            let mut res = api.delete_device(&token, &device_id).await;
            if matches!(res, Err(ApiError::Remote { status: 401, .. })) {
                if let Ok(fresh) = refresh_daemon_access_token(ctx).await {
                    token = fresh;
                    res = api.delete_device(&token, &device_id).await;
                }
            }
            match res {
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
        IpcRequest::SetLanDiscoverable { enabled } => {
            let scan_notify = {
                let mut guard = ctx.state.write().await;
                guard.lan_discoverable = enabled;
                if let Some(ref mut s) = guard.session {
                    s.lan_discoverable = enabled;
                    let _ = save_session(&default_session_path(), s);
                }
                guard.lan_scan_notify.clone()
            };
            scan_notify.notify_one();
            IpcResponse::Ok
        }
        IpcRequest::RefreshLanPeers => {
            let scan_notify = { ctx.state.read().await.lan_scan_notify.clone() };
            scan_notify.notify_one();
            IpcResponse::Ok
        }
        IpcRequest::RespondLanRequest {
            request_id,
            approve,
        } => {
            let session_secret = if approve {
                let combined = format!(
                    "{}{}",
                    uuid::Uuid::new_v4().simple(),
                    uuid::Uuid::new_v4().simple()
                );
                Some(combined[..48].to_string())
            } else {
                None
            };
            let mut guard = ctx.state.write().await;
            let host_name = guard.effective_device_name();
            let device_id = guard.effective_device_id();
            match guard.lan_consent.respond(
                &request_id,
                approve,
                session_secret,
                stream_port(),
                host_name,
                device_id,
                now_epoch_ms(),
            ) {
                Ok(()) => IpcResponse::Ok,
                Err(message) => IpcResponse::Error {
                    code: "LAN_CONSENT_FAILED".to_string(),
                    message,
                },
            }
        }
        IpcRequest::DisconnectSession => {
            disconnect_capture_agent().await;
            let mut guard = ctx.state.write().await;
            guard.active_controlled_by = None;
            guard.controlled_since = None;
            guard.lan_consent.revoke_active_grant();
            IpcResponse::Ok
        }
        IpcRequest::SetControllingTarget { target } => {
            let next = target
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            if next.is_some() {
                let stale = {
                    let guard = ctx.state.read().await;
                    guard.active_controlled_by.is_some()
                };
                if stale {
                    let health = probe_capture_health().await;
                    if !health.online || !health.streaming {
                        let mut guard = ctx.state.write().await;
                        guard.active_controlled_by = None;
                        guard.controlled_since = None;
                    }
                }
            }
            let mut guard = ctx.state.write().await;
            guard.active_controlling = next;
            IpcResponse::Ok
        }
        IpcRequest::GetUpdateStatus => IpcResponse::UpdateStatus {
            update: ctx.updater.status().await,
        },
        IpcRequest::CheckUpdateNow => IpcResponse::UpdateStatus {
            update: ctx.updater.check_now().await,
        },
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
