use std::sync::Arc;
use std::time::Instant;

use freedesk_core::ipc::DisplayReport;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::RwLock;
use tracing::{info, warn};

use crate::credentials::{
    default_embedded_sunshine_auth_path, default_sunshine_auth_path, load_sunshine_auth,
};
use crate::display::probe_active_displays;
use crate::embedded_sunshine::{
    EMBEDDED_SUNSHINE_HTTPS_PORT, EMBEDDED_SUNSHINE_HTTP_PORT, EMBEDDED_SUNSHINE_WEBUI_PORT,
};
use crate::ipc_server::DaemonState;
use crate::sunshine::{self, EXTERNAL_SUNSHINE_HTTP_PORT, EXTERNAL_SUNSHINE_WEBUI_PORT};

pub const DEFAULT_GATEWAY_PORT: u16 = 48190;
const MAX_BURST_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostCapabilities {
    pub allow_remote: bool,
    pub hostname: String,
    pub sunshine_online: bool,
    #[serde(default = "default_external_http_port")]
    pub sunshine_http_port: u16,
    pub sunshine_https_port: u16,
    pub recommended_app: String,
    pub used_virtual_display: bool,
    pub display: Option<DisplayReport>,
}

fn default_external_http_port() -> u16 {
    EXTERNAL_SUNSHINE_HTTP_PORT
}

#[derive(Debug, Deserialize)]
struct PairPinBody {
    pin: String,
    client_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SessionStartBody {
    controller_name: Option<String>,
}

pub fn gateway_port() -> u16 {
    std::env::var("FREEDESK_GATEWAY_PORT")
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(DEFAULT_GATEWAY_PORT)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub async fn is_authorized_secret(state: &Arc<RwLock<DaemonState>>, provided: Option<&str>) -> bool {
    let Some(secret) = provided.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let guard = state.read().await;
    if let Some(ref sess) = guard.session {
        if constant_time_eq(secret.as_bytes(), sess.mesh.network_secret.as_bytes()) {
            return true;
        }
    }
    if let Some(ref active) = guard.active_mesh_secret {
        if constant_time_eq(secret.as_bytes(), active.as_bytes()) {
            return true;
        }
    }
    drop(guard);

    if let Ok(dev) = std::env::var("FREEDESK_DEV_MESH_SECRET") {
        if !dev.is_empty() && constant_time_eq(secret.as_bytes(), dev.as_bytes()) {
            return true;
        }
    }
    false
}

pub async fn run_host_gateway(state: Arc<RwLock<DaemonState>>) -> Result<(), String> {
    let port = gateway_port();
    let addr = format!("0.0.0.0:{port}");
    let listener = TcpListener::bind(&addr)
        .await
        .map_err(|e| format!("failed to bind host gateway {addr}: {e}"))?;
    info!("FreeDesk host gateway listening on {}", addr);

    loop {
        match listener.accept().await {
            Ok((stream, _peer)) => {
                let st = Arc::clone(&state);
                tokio::spawn(async move {
                    if let Err(e) = handle_connection(stream, st).await {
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

async fn handle_connection(
    mut stream: TcpStream,
    state: Arc<RwLock<DaemonState>>,
) -> Result<(), String> {
    let started = Instant::now();
    let mut buf = Vec::with_capacity(8192);
    let mut temp = [0u8; 4096];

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

    if method == "POST" && path == "/probe/burst" {
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        let elapsed_sec = (elapsed_ms / 1000.0).max(0.001);
        let throughput_mbps = ((body.len() as f64) * 8.0 / elapsed_sec / 1_000_000.0 * 100.0).round() / 100.0;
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
        let (allow_remote, prefer_virtual) = {
            let guard = state.read().await;
            match &guard.session {
                Some(s) => (s.allow_remote, s.prefer_virtual_display),
                None => (true, false),
            }
        };

        let display = probe_active_displays().ok();
        let embedded_info = sunshine::probe_sunshine(EMBEDDED_SUNSHINE_HTTP_PORT).await.ok();
        let external_info = if embedded_info.is_none() {
            sunshine::probe_sunshine(EXTERNAL_SUNSHINE_HTTP_PORT).await.ok()
        } else {
            None
        };
        let (sunshine_http_port, active_info) = if embedded_info.is_some() {
            (EMBEDDED_SUNSHINE_HTTP_PORT, embedded_info)
        } else {
            (EXTERNAL_SUNSHINE_HTTP_PORT, external_info)
        };
        let should_virtual = prefer_virtual
            || display
                .as_ref()
                .map(|d| d.should_use_virtual_display)
                .unwrap_or(false);

        let caps = HostCapabilities {
            allow_remote,
            hostname: std::env::var("COMPUTERNAME").unwrap_or_else(|_| "WINDOWS-PC".to_string()),
            sunshine_online: active_info.is_some(),
            sunshine_http_port,
            sunshine_https_port: active_info
                .as_ref()
                .map(|s| s.https_port)
                .unwrap_or(if sunshine_http_port == EMBEDDED_SUNSHINE_HTTP_PORT {
                    EMBEDDED_SUNSHINE_HTTPS_PORT
                } else {
                    47984
                }),
            recommended_app: if should_virtual {
                "Desktop-Virtual".to_string()
            } else {
                "Desktop".to_string()
            },
            used_virtual_display: should_virtual,
            display,
        };
        return write_http_json(
            &mut stream,
            200,
            "OK",
            &serde_json::to_value(caps).unwrap_or_default(),
        )
        .await;
    }

    if method == "POST" && path == "/host/pair-pin" {
        let parsed: PairPinBody = match serde_json::from_slice(&body) {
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

        let use_embedded = sunshine::probe_sunshine(EMBEDDED_SUNSHINE_HTTP_PORT).await.is_ok();
        let (webui_port, auth_result) = if use_embedded {
            (
                EMBEDDED_SUNSHINE_WEBUI_PORT,
                load_sunshine_auth(&default_embedded_sunshine_auth_path()),
            )
        } else {
            (
                EXTERNAL_SUNSHINE_WEBUI_PORT,
                load_sunshine_auth(&default_sunshine_auth_path()),
            )
        };

        let auth = match auth_result {
            Ok(Some(a)) => a,
            Ok(None) => {
                return write_http_json(
                    &mut stream,
                    412,
                    "Precondition Failed",
                    &serde_json::json!({
                        "ok": false,
                        "error": if use_embedded {
                            "Embedded Sunshine credentials are still initializing"
                        } else {
                            "Host has not configured local Sunshine/Apollo credentials in Settings"
                        }
                    }),
                )
                .await;
            }
            Err(e) => {
                return write_http_json(
                    &mut stream,
                    500,
                    "Internal Server Error",
                    &serde_json::json!({ "ok": false, "error": e }),
                )
                .await;
            }
        };

        let client_name = parsed
            .client_name
            .unwrap_or_else(|| "FreeDesk Client".to_string());
        return match sunshine::submit_pin(webui_port, &auth, &parsed.pin, &client_name).await {
            Ok(()) => {
                let auth_clone = auth.clone();
                let name_clone = client_name.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
                    sunshine::grant_apollo_client_permissions(webui_port, &auth_clone, &name_clone).await;
                });
                write_http_json(&mut stream, 200, "OK", &serde_json::json!({ "ok": true })).await
            }
            Err(e) => {
                write_http_json(
                    &mut stream,
                    502,
                    "Bad Gateway",
                    &serde_json::json!({ "ok": false, "error": e }),
                )
                .await
            }
        };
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
        }
        return write_http_json(&mut stream, 200, "OK", &serde_json::json!({ "ok": true })).await;
    }

    if method == "POST" && path == "/host/disconnect" {
        {
            let mut guard = state.write().await;
            guard.active_controlled_by = None;
        }
        if let Ok(Some(auth)) = load_sunshine_auth(&default_embedded_sunshine_auth_path()) {
            let _ = sunshine::close_active_app(EMBEDDED_SUNSHINE_WEBUI_PORT, &auth).await;
        }
        if let Ok(Some(auth)) = load_sunshine_auth(&default_sunshine_auth_path()) {
            let _ = sunshine::close_active_app(EXTERNAL_SUNSHINE_WEBUI_PORT, &auth).await;
        }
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

    #[tokio::test]
    async fn secret_authorization_matches_dev_and_active_mesh() {
        let state = Arc::new(RwLock::new(DaemonState {
            api: ApiClient::default(),
            session: None,
            access_token: None,
            virtual_ip: None,
            active_controlled_by: None,
            mesh_peers: Vec::new(),
            active_mesh_secret: Some("mesh-secret-xyz".to_string()),
            easytier_error: None,
        }));

        assert!(is_authorized_secret(&state, Some("mesh-secret-xyz")).await);
        assert!(!is_authorized_secret(&state, Some("wrong-secret")).await);
        assert!(!is_authorized_secret(&state, None).await);
    }
}
