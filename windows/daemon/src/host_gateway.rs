use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub use freedesk_core::connection::gateway_port;
use freedesk_core::connection::HostCapabilities;
use freedesk_core::lan::{
    compute_pairing_tag, constant_time_eq_bytes, is_valid_lan_ipv4, LanConsentStatus,
    SubmitRequestError,
};
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::RwLock;
use tracing::{info, warn};

use crate::capture_agent_supervisor::launch_ui_in_active_session;
use crate::display::probe_active_displays;
use crate::ipc_server::DaemonState;
use crate::lan_discovery::now_epoch_ms;
use crate::native_stream::server::{stream_control_port, stream_port};

const MAX_BURST_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Deserialize)]
struct SessionStartBody {
    controller_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct VerifySecretBody {
    secret: String,
    controller_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct LanRequestBody {
    controller_name: Option<String>,
    controller_device_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct LanRequestIdBody {
    request_id: String,
}

#[derive(Debug, Clone)]
pub struct CaptureHealth {
    pub online: bool,
    pub encoder: Option<String>,
    pub streaming: bool,
}

fn is_lan_peer_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || is_valid_lan_ipv4(v4),
        IpAddr::V6(v6) => v6.is_loopback(),
    }
}

pub async fn probe_capture_health() -> CaptureHealth {
    let port = stream_control_port();
    let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_millis(800))
        .build()
    else {
        return CaptureHealth {
            online: false,
            encoder: None,
            streaming: false,
        };
    };

    let Ok(res) = client
        .get(format!("http://127.0.0.1:{port}/internal/health"))
        .send()
        .await
    else {
        return CaptureHealth {
            online: false,
            encoder: None,
            streaming: false,
        };
    };

    if !res.status().is_success() {
        return CaptureHealth {
            online: false,
            encoder: None,
            streaming: false,
        };
    }

    let parsed = res.json::<serde_json::Value>().await.ok();
    let encoder = parsed
        .as_ref()
        .and_then(|v| v.get("encoder").and_then(|s| s.as_str()).map(ToString::to_string));
    let streaming = parsed
        .as_ref()
        .and_then(|v| v.get("streaming").and_then(|b| b.as_bool()))
        .unwrap_or(false);

    CaptureHealth {
        online: true,
        encoder,
        streaming,
    }
}

pub async fn disconnect_capture_agent() {
    let port = stream_control_port();
    if let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_millis(800))
        .build()
    {
        let _ = client
            .post(format!("http://127.0.0.1:{port}/internal/disconnect"))
            .send()
            .await;
    }
}

pub async fn is_authorized_secret(state: &Arc<RwLock<DaemonState>>, provided: Option<&str>) -> bool {
    let Some(secret) = provided.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    {
        let mut guard = state.write().await;
        if let Some(ref sess) = guard.session {
            if constant_time_eq_bytes(secret.as_bytes(), sess.mesh.network_secret.as_bytes()) {
                return true;
            }
        }
        if let Some(ref active) = guard.active_mesh_secret {
            if constant_time_eq_bytes(secret.as_bytes(), active.as_bytes()) {
                return true;
            }
        }
        if guard
            .lan_consent
            .is_grant_secret_valid(secret, now_epoch_ms())
        {
            return true;
        }
    }

    if let Ok(dev) = std::env::var("FREEDESK_DEV_MESH_SECRET") {
        if !dev.is_empty() && constant_time_eq_bytes(secret.as_bytes(), dev.as_bytes()) {
            return true;
        }
    }
    false
}

pub async fn run_host_gateway(
    state: Arc<RwLock<DaemonState>>,
    is_service_mode: bool,
) -> Result<(), String> {
    let port = gateway_port();
    let addr = format!("0.0.0.0:{port}");
    let listener = TcpListener::bind(&addr)
        .await
        .map_err(|e| format!("failed to bind host gateway {addr}: {e}"))?;
    info!("FreeDesk host gateway listening on {}", addr);

    loop {
        match listener.accept().await {
            Ok((stream, peer)) => {
                let st = Arc::clone(&state);
                tokio::spawn(async move {
                    if let Err(e) =
                        handle_connection(stream, peer.ip(), is_service_mode, st).await
                    {
                        warn!("gateway connection error: {e}");
                    }
                });
            }
            Err(e) => warn!("gateway accept error: {e}"),
        }
    }
}

async fn write_http_json(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    body: &serde_json::Value,
) -> Result<(), String> {
    let payload = body.to_string();
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        payload.len()
    );
    stream
        .write_all(head.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    stream
        .write_all(payload.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn try_wake_tray_ui() {
    let ui_exe = std::env::current_exe().ok().and_then(|p| {
        let dir = p.parent()?;
        let steed = dir.join("SteedDesk.exe");
        if steed.is_file() {
            Some(steed)
        } else {
            Some(dir.join("DeskKite.exe"))
        }
    });
    if let Some(path) = ui_exe {
        std::thread::spawn(move || {
            if let Err(e) = launch_ui_in_active_session(&path, true) {
                warn!("failed to wake SteedDesk UI for LAN consent: {e}");
            }
        });
    }
}

async fn handle_connection(
    mut stream: TcpStream,
    peer_ip: IpAddr,
    is_service_mode: bool,
    state: Arc<RwLock<DaemonState>>,
) -> Result<(), String> {
    let is_loopback = peer_ip.is_loopback();
    let mut buf = Vec::with_capacity(64 * 1024);
    let mut temp = vec![0u8; 64 * 1024];

    let header_end = loop {
        if buf.len() > 64 * 1024 {
            return write_http_json(
                &mut stream,
                431,
                "Request Header Fields Too Large",
                &serde_json::json!({ "ok": false, "error": "headers too large" }),
            )
            .await;
        }
        let n = stream.read(&mut temp).await.map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&temp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
    };

    let body_started = Instant::now();

    let header_text = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = header_text.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_ascii_uppercase();
    let path = parts.next().unwrap_or("/");

    let mut content_length: usize = 0;
    let mut secret_header: Option<String> = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            if key == "content-length" {
                content_length = val.parse::<usize>().unwrap_or(0);
            } else if key == "x-freedesk-secret" {
                secret_header = Some(val.to_string());
            }
        }
    }

    if content_length > MAX_BURST_BYTES {
        return write_http_json(
            &mut stream,
            413,
            "Payload Too Large",
            &serde_json::json!({ "ok": false, "error": "payload exceeds 4MB limit" }),
        )
        .await;
    }

    let body_start = header_end + 4;
    let mut body = buf[body_start..].to_vec();
    while body.len() < content_length {
        let n = stream.read(&mut temp).await.map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        let remaining = content_length - body.len();
        body.extend_from_slice(&temp[..n.min(remaining)]);
    }
    body.truncate(content_length);

    if method == "GET" && path == "/probe/ping" {
        return write_http_json(&mut stream, 200, "OK", &serde_json::json!({ "ok": true })).await;
    }

    if method == "GET" && (path == "/probe/download" || path.starts_with("/probe/download?")) {
        let requested_bytes = path
            .split_once('?')
            .and_then(|(_, q)| {
                q.split('&').find_map(|pair| {
                    let (k, v) = pair.split_once('=')?;
                    (k == "bytes").then(|| v.parse::<usize>().ok()).flatten()
                })
            })
            .unwrap_or(2 * 1024 * 1024)
            .clamp(256 * 1024, MAX_BURST_BYTES);

        let _ = stream.set_nodelay(true);
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {requested_bytes}\r\nConnection: close\r\n\r\n"
        );
        stream
            .write_all(head.as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        const CHUNK: [u8; 65536] = [0x5Au8; 65536];
        let mut remaining = requested_bytes;
        while remaining > 0 {
            let to_send = remaining.min(CHUNK.len());
            stream
                .write_all(&CHUNK[..to_send])
                .await
                .map_err(|e| e.to_string())?;
            remaining -= to_send;
        }
        let _ = stream.flush().await;
        return Ok(());
    }

    if method == "POST" && path == "/probe/burst" {
        let elapsed_ms = body_started.elapsed().as_secs_f64() * 1000.0;
        let elapsed_sec = (elapsed_ms / 1000.0).max(0.001);
        let throughput_mbps =
            ((body.len() as f64) * 8.0 / elapsed_sec / 1_000_000.0 * 100.0).round() / 100.0;
        return write_http_json(
            &mut stream,
            200,
            "OK",
            &serde_json::json!({
                "ok": true,
                "bytes": body.len(),
                "elapsed_ms": (elapsed_ms * 100.0).round() / 100.0,
                "throughput_mbps": throughput_mbps,
            }),
        )
        .await;
    }

    // Cross-account LAN control request / approval polling (physical RFC1918 LAN or loopback only)
    if method == "POST" && path == "/lan/request" {
        if !is_lan_peer_ip(peer_ip) {
            return write_http_json(
                &mut stream,
                403,
                "Forbidden",
                &serde_json::json!({ "ok": false, "error": "仅允许同物理局域网设备发起请求" }),
            )
            .await;
        }
        let parsed: LanRequestBody = serde_json::from_slice(&body).unwrap_or(LanRequestBody {
            controller_name: None,
            controller_device_id: None,
        });
        let controller_name = parsed
            .controller_name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("局域网设备 ({peer_ip})"));

        let now_ms = now_epoch_ms();
        let req_id = uuid::Uuid::new_v4().to_string();
        let wake_ui: bool;
        let submit_res = {
            let mut guard = state.write().await;
            let allow_remote = guard.session.as_ref().map(|s| s.allow_remote).unwrap_or(true);
            if !allow_remote {
                return write_http_json(
                    &mut stream,
                    423,
                    "Locked",
                    &serde_json::json!({ "ok": false, "error": "对方已关闭「允许本机被远程控制」" }),
                )
                .await;
            }
            if !guard.lan_discoverable {
                return write_http_json(
                    &mut stream,
                    403,
                    "Forbidden",
                    &serde_json::json!({ "ok": false, "error": "对方已关闭「允许被局域网其他设备发现」" }),
                )
                .await;
            }
            if let Some(ref other) = guard.active_controlling {
                return write_http_json(
                    &mut stream,
                    409,
                    "Conflict",
                    &serde_json::json!({ "ok": false, "error": format!("对方正在远程控制「{other}」") }),
                )
                .await;
            }
            if let Some(ref ctrl) = guard.active_controlled_by {
                return write_http_json(
                    &mut stream,
                    409,
                    "Conflict",
                    &serde_json::json!({ "ok": false, "error": format!("对方正在被「{ctrl}」控制") }),
                )
                .await;
            }

            wake_ui = is_service_mode
                && guard
                    .last_ui_poll
                    .map(|t| t.elapsed() > Duration::from_secs(8))
                    .unwrap_or(true);

            guard.lan_consent.submit_request(
                req_id,
                controller_name,
                peer_ip.to_string(),
                parsed.controller_device_id,
                now_ms,
            )
        };

        return match submit_res {
            Ok(pending) => {
                if wake_ui {
                    try_wake_tray_ui();
                }
                write_http_json(
                    &mut stream,
                    200,
                    "OK",
                    &serde_json::json!({
                        "ok": true,
                        "request_id": pending.request_id,
                        "expires_in_ms": pending.expires_at_ms.saturating_sub(pending.created_at_ms),
                    }),
                )
                .await
            }
            Err(SubmitRequestError::BusyWithAnotherRequest) => {
                write_http_json(
                    &mut stream,
                    409,
                    "Conflict",
                    &serde_json::json!({ "ok": false, "error": "对方正在处理另一条局域网控制请求，请稍后再试" }),
                )
                .await
            }
            Err(SubmitRequestError::RejectCooldown { retry_after_ms }) => {
                let secs = (retry_after_ms / 1000).max(1);
                write_http_json(
                    &mut stream,
                    429,
                    "Too Many Requests",
                    &serde_json::json!({
                        "ok": false,
                        "error": format!("请求已被拒绝，请 {secs} 秒后再试"),
                        "retry_after_ms": retry_after_ms,
                    }),
                )
                .await
            }
        };
    }

    if method == "POST" && path == "/lan/request/status" {
        if !is_lan_peer_ip(peer_ip) {
            return write_http_json(
                &mut stream,
                403,
                "Forbidden",
                &serde_json::json!({ "ok": false, "error": "forbidden source ip" }),
            )
            .await;
        }
        let parsed: LanRequestIdBody = match serde_json::from_slice(&body) {
            Ok(p) => p,
            Err(e) => {
                return write_http_json(
                    &mut stream,
                    400,
                    "Bad Request",
                    &serde_json::json!({ "ok": false, "error": e.to_string() }),
                )
                .await;
            }
        };
        let poll_res = {
            let mut guard = state.write().await;
            guard
                .lan_consent
                .poll_status(&parsed.request_id, &peer_ip.to_string(), now_epoch_ms())
        };
        return match poll_res {
            Ok(status) => {
                let mut val = serde_json::to_value(status).unwrap_or_default();
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("ok".to_string(), serde_json::Value::Bool(true));
                }
                write_http_json(&mut stream, 200, "OK", &val).await
            }
            Err(_) => {
                write_http_json(
                    &mut stream,
                    403,
                    "Forbidden",
                    &serde_json::json!({ "ok": false, "error": "请求来源地址不匹配" }),
                )
                .await
            }
        };
    }

    if method == "POST" && path == "/lan/request/cancel" {
        if !is_lan_peer_ip(peer_ip) {
            return write_http_json(
                &mut stream,
                403,
                "Forbidden",
                &serde_json::json!({ "ok": false, "error": "forbidden source ip" }),
            )
            .await;
        }
        let parsed: LanRequestIdBody = match serde_json::from_slice(&body) {
            Ok(p) => p,
            Err(e) => {
                return write_http_json(
                    &mut stream,
                    400,
                    "Bad Request",
                    &serde_json::json!({ "ok": false, "error": e.to_string() }),
                )
                .await;
            }
        };
        let cancelled = {
            let mut guard = state.write().await;
            guard
                .lan_consent
                .cancel(&parsed.request_id, &peer_ip.to_string(), now_epoch_ms())
        };
        return write_http_json(
            &mut stream,
            200,
            "OK",
            &serde_json::json!({ "ok": true, "cancelled": cancelled }),
        )
        .await;
    }

    // Loopback-only internal coordination between FreeDeskService (Session 0) and --capture-agent (Console Session)
    if is_loopback && method == "POST" && path == "/internal/verify-secret" {
        let parsed: VerifySecretBody = match serde_json::from_slice(&body) {
            Ok(p) => p,
            Err(e) => {
                return write_http_json(
                    &mut stream,
                    400,
                    "Bad Request",
                    &serde_json::json!({ "ok": false, "error": e.to_string() }),
                )
                .await;
            }
        };
        let mut authorized = false;
        let mut grant_controller: Option<String> = None;
        {
            let mut guard = state.write().await;
            if let Some(ref sess) = guard.session {
                if constant_time_eq_bytes(
                    parsed.secret.trim().as_bytes(),
                    sess.mesh.network_secret.as_bytes(),
                ) {
                    authorized = true;
                }
            }
            if !authorized {
                if let Some(ref active) = guard.active_mesh_secret {
                    if constant_time_eq_bytes(parsed.secret.trim().as_bytes(), active.as_bytes()) {
                        authorized = true;
                    }
                }
            }
            if !authorized {
                if let Some(name) = guard
                    .lan_consent
                    .verify_grant_secret(parsed.secret.trim(), now_epoch_ms())
                {
                    authorized = true;
                    grant_controller = Some(name);
                }
            }
        }
        if !authorized {
            if let Ok(dev) = std::env::var("FREEDESK_DEV_MESH_SECRET") {
                if !dev.is_empty()
                    && constant_time_eq_bytes(parsed.secret.trim().as_bytes(), dev.as_bytes())
                {
                    authorized = true;
                }
            }
        }
        if !authorized {
            return write_http_json(
                &mut stream,
                403,
                "Forbidden",
                &serde_json::json!({ "ok": false, "error": "invalid secret" }),
            )
            .await;
        }
        let allow_remote = {
            let guard = state.read().await;
            guard.session.as_ref().map(|s| s.allow_remote).unwrap_or(true)
        };
        if !allow_remote {
            return write_http_json(
                &mut stream,
                423,
                "Locked",
                &serde_json::json!({ "ok": false, "error": "remote control paused by host" }),
            )
            .await;
        }
        let controlling = { state.read().await.active_controlling.clone() };
        if let Some(target) = controlling {
            return write_http_json(
                &mut stream,
                409,
                "Conflict",
                &serde_json::json!({ "ok": false, "error": "host is controlling another device", "target": target }),
            )
            .await;
        }
        let controller = parsed
            .controller_name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or(grant_controller)
            .unwrap_or_else(|| "远程控制端".to_string());
        {
            let mut guard = state.write().await;
            guard.active_controlled_by = Some(controller);
            guard.controlled_since = Some(Instant::now());
        }
        return write_http_json(&mut stream, 200, "OK", &serde_json::json!({ "ok": true })).await;
    }

    if is_loopback && method == "POST" && path == "/internal/verify-clipboard-secret" {
        let parsed: VerifySecretBody = match serde_json::from_slice(&body) {
            Ok(p) => p,
            Err(e) => {
                return write_http_json(
                    &mut stream,
                    400,
                    "Bad Request",
                    &serde_json::json!({ "ok": false, "error": e.to_string() }),
                )
                .await;
            }
        };
        if !is_authorized_secret(&state, Some(&parsed.secret)).await {
            return write_http_json(
                &mut stream,
                403,
                "Forbidden",
                &serde_json::json!({ "ok": false, "error": "invalid secret" }),
            )
            .await;
        }
        let allow_remote = {
            let guard = state.read().await;
            guard.session.as_ref().map(|s| s.allow_remote).unwrap_or(true)
        };
        if !allow_remote {
            return write_http_json(
                &mut stream,
                423,
                "Locked",
                &serde_json::json!({ "ok": false, "error": "remote control paused by host" }),
            )
            .await;
        }
        return write_http_json(&mut stream, 200, "OK", &serde_json::json!({ "ok": true })).await;
    }

    if is_loopback && method == "POST" && path == "/internal/session-ended" {
        let mut guard = state.write().await;
        guard.active_controlled_by = None;
        guard.controlled_since = None;
        guard.lan_consent.revoke_active_grant();
        return write_http_json(&mut stream, 200, "OK", &serde_json::json!({ "ok": true })).await;
    }

    if !is_authorized_secret(&state, secret_header.as_deref()).await {
        return write_http_json(
            &mut stream,
            403,
            "Forbidden",
            &serde_json::json!({ "ok": false, "error": "invalid or missing X-FreeDesk-Secret" }),
        )
        .await;
    }

    if method == "GET" && path == "/host/capabilities" {
        let (allow_remote, prefer_virtual, controlling_other, device_id, pairing_code_tag, hostname) = {
            let guard = state.read().await;
            let (a, p) = match &guard.session {
                Some(s) => (s.allow_remote, s.prefer_virtual_display),
                None => (true, false),
            };
            (
                a,
                p,
                guard.active_controlling.clone(),
                Some(guard.effective_device_id()),
                guard.active_pairing_code.as_deref().map(compute_pairing_tag),
                guard.effective_device_name(),
            )
        };

        let display = probe_active_displays().ok();
        let health = probe_capture_health().await;
        let should_virtual = prefer_virtual
            || display
                .as_ref()
                .map(|d| d.should_use_virtual_display)
                .unwrap_or(false);

        let caps = HostCapabilities {
            allow_remote,
            hostname,
            native_stream_online: health.online,
            stream_port: stream_port(),
            encoder_hint: health.encoder,
            recommended_app: if should_virtual {
                "Desktop-Virtual".to_string()
            } else {
                "Desktop".to_string()
            },
            used_virtual_display: should_virtual,
            display,
            controlling_other,
            device_id,
            pairing_code_tag,
        };
        return write_http_json(
            &mut stream,
            200,
            "OK",
            &serde_json::to_value(caps).unwrap_or_default(),
        )
        .await;
    }

    if method == "POST" && path == "/host/session-start" {
        let controller_name = serde_json::from_slice::<SessionStartBody>(&body)
            .ok()
            .and_then(|b| b.controller_name)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "远程控制端".to_string());
        {
            let mut guard = state.write().await;
            guard.active_controlled_by = Some(controller_name);
            guard.controlled_since = Some(Instant::now());
        }
        return write_http_json(&mut stream, 200, "OK", &serde_json::json!({ "ok": true })).await;
    }

    if method == "POST" && path == "/host/disconnect" {
        {
            let mut guard = state.write().await;
            guard.active_controlled_by = None;
            guard.controlled_since = None;
            guard.lan_consent.revoke_active_grant();
        }
        disconnect_capture_agent().await;
        return write_http_json(&mut stream, 200, "OK", &serde_json::json!({ "ok": true })).await;
    }

    write_http_json(
        &mut stream,
        404,
        "Not Found",
        &serde_json::json!({ "ok": false, "error": "Not found" }),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use freedesk_core::api::ApiClient;
    use freedesk_core::lan::LanConsentManager;
    use tokio::sync::Notify;

    fn test_state() -> Arc<RwLock<DaemonState>> {
        Arc::new(RwLock::new(DaemonState {
            api: ApiClient::default(),
            session: None,
            access_token: None,
            virtual_ip: None,
            local_machine_id: "lan-test-host".to_string(),
            lan_ips: vec!["192.168.1.10".to_string()],
            lan_peers: Vec::new(),
            lan_discoverable: true,
            active_pairing_code: None,
            lan_consent: LanConsentManager::new(),
            last_ui_poll: Some(Instant::now()),
            lan_scan_notify: Arc::new(Notify::new()),
            active_controlled_by: None,
            controlled_since: None,
            active_controlling: None,
            mesh_peers: Vec::new(),
            active_mesh_secret: Some("mesh-secret-xyz".to_string()),
            easytier_error: None,
        }))
    }

    #[tokio::test]
    async fn secret_authorization_matches_dev_and_active_mesh() {
        let state = test_state();
        assert!(is_authorized_secret(&state, Some("mesh-secret-xyz")).await);
        assert!(!is_authorized_secret(&state, Some("wrong-secret")).await);
        assert!(!is_authorized_secret(&state, None).await);
    }

    #[test]
    fn lan_peer_ip_guard_allows_rfc1918_and_loopback_only() {
        assert!(is_lan_peer_ip(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))));
        assert!(is_lan_peer_ip(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 55))));
        assert!(!is_lan_peer_ip(IpAddr::V4(Ipv4Addr::new(10, 144, 0, 2))));
        assert!(!is_lan_peer_ip(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1))));
    }

    #[tokio::test]
    async fn lan_consent_gateway_flow_grants_and_revokes_one_time_secret() {
        let state = test_state();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv_state = Arc::clone(&state);
        let server_task = tokio::spawn(async move {
            loop {
                let Ok((stream, peer)) = listener.accept().await else {
                    break;
                };
                let st = Arc::clone(&srv_state);
                tokio::spawn(async move {
                    let _ = handle_connection(stream, peer.ip(), false, st).await;
                });
            }
        });

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let base = format!("http://127.0.0.1:{port}");

        // 1. Submit LAN control request
        let req_res = client
            .post(format!("{base}/lan/request"))
            .json(&serde_json::json!({ "controller_name": "Guest-Laptop" }))
            .send()
            .await
            .unwrap();
        assert_eq!(req_res.status(), 200);
        let req_json: serde_json::Value = req_res.json().await.unwrap();
        let request_id = req_json["request_id"].as_str().unwrap().to_string();

        // 2. Poll shows pending
        let poll1: serde_json::Value = client
            .post(format!("{base}/lan/request/status"))
            .json(&serde_json::json!({ "request_id": request_id }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(poll1["status"], "pending");

        // 3. Approve in daemon state
        {
            let mut guard = state.write().await;
            guard
                .lan_consent
                .respond(
                    &request_id,
                    true,
                    Some("one-time-lan-secret-123".into()),
                    48191,
                    "Host-PC".into(),
                    "lan-test-host".into(),
                    now_epoch_ms(),
                )
                .unwrap();
        }

        // 4. Poll returns approved with one-time secret
        let poll2: LanConsentStatus = client
            .post(format!("{base}/lan/request/status"))
            .json(&serde_json::json!({ "request_id": request_id }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let LanConsentStatus::Approved { session_secret, .. } = poll2 else {
            panic!("expected approved status");
        };
        assert_eq!(session_secret, "one-time-lan-secret-123");

        // 5. Capabilities & /internal/verify-secret accept one-time secret
        let cap_res = client
            .get(format!("{base}/host/capabilities"))
            .header("X-FreeDesk-Secret", &session_secret)
            .send()
            .await
            .unwrap();
        assert_eq!(cap_res.status(), 200);

        let verify_res = client
            .post(format!("{base}/internal/verify-secret"))
            .json(&serde_json::json!({ "secret": &session_secret }))
            .send()
            .await
            .unwrap();
        assert_eq!(verify_res.status(), 200);

        // 6. Disconnect revokes one-time secret immediately
        let disc_res = client
            .post(format!("{base}/host/disconnect"))
            .header("X-FreeDesk-Secret", &session_secret)
            .send()
            .await
            .unwrap();
        assert_eq!(disc_res.status(), 200);

        let cap_after = client
            .get(format!("{base}/host/capabilities"))
            .header("X-FreeDesk-Secret", &session_secret)
            .send()
            .await
            .unwrap();
        assert_eq!(cap_after.status(), 403);

        server_task.abort();
    }
}
