use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Notify};
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::Message;
use tracing::{info, warn};

use crate::host_gateway::gateway_port;
use crate::native_stream::capture::{
    bgra_to_nv12_scaled, compute_scaled_dimensions, DesktopCapturer,
};
use crate::native_stream::encoder::H264Encoder;
use crate::native_stream::input::handle_input_packet;

pub const DEFAULT_STREAM_PORT: u16 = 48191;
pub const STREAM_CONTROL_PORT: u16 = 48192;

pub fn stream_port() -> u16 {
    std::env::var("FREEDESK_STREAM_PORT")
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(DEFAULT_STREAM_PORT)
}

pub fn stream_control_port() -> u16 {
    std::env::var("FREEDESK_STREAM_CONTROL_PORT")
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(STREAM_CONTROL_PORT)
}

#[derive(Debug, Clone, Deserialize)]
struct ControlCommand {
    #[serde(rename = "type")]
    kind: String,
    bitrate_kbps: Option<u32>,
    fps: Option<u32>,
    max_width: Option<u32>,
    max_height: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
struct HelloPayload {
    #[serde(rename = "type")]
    kind: &'static str,
    width: u32,
    height: u32,
    src_width: u32,
    src_height: u32,
    fps: u32,
    bitrate_kbps: u32,
    encoder: String,
    codec: String,
}

enum OutboundMsg {
    Text(String),
    Binary(Vec<u8>),
}

struct SharedStreamConfig {
    bitrate_kbps: AtomicU32,
    fps: AtomicU32,
    max_width: AtomicU32,
    max_height: AtomicU32,
    force_idr: AtomicBool,
    reinit_needed: AtomicBool,
}

struct ActiveSessionHandle {
    stop_flag: Arc<AtomicBool>,
    stop_notify: Arc<Notify>,
}

pub async fn run_capture_agent() -> Result<(), String> {
    let ws_port = stream_port();
    let ctrl_port = stream_control_port();

    let active_session: Arc<StdMutex<Option<ActiveSessionHandle>>> =
        Arc::new(StdMutex::new(None));
    let encoder_label: Arc<StdMutex<String>> =
        Arc::new(StdMutex::new(probe_encoder_label_once()));
    info!(
        "Capture agent preferred H.264 encoder: {}",
        encoder_label.lock().map(|g| g.clone()).unwrap_or_default()
    );

    let ctrl_active = Arc::clone(&active_session);
    let ctrl_enc = Arc::clone(&encoder_label);
    tokio::spawn(async move {
        if let Err(e) = run_control_server(ctrl_port, ctrl_active, ctrl_enc).await {
            warn!("Capture control server stopped: {e}");
        }
    });

    let listener = TcpListener::bind(format!("0.0.0.0:{ws_port}"))
        .await
        .map_err(|e| format!("failed to bind native stream port {ws_port}: {e}"))?;
    info!("Native FreeDesk capture stream listening on ws://0.0.0.0:{ws_port}");

    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(v) => v,
            Err(e) => {
                warn!("stream accept error: {e}");
                continue;
            }
        };
        let _ = stream.set_nodelay(true);

        let active_ref = Arc::clone(&active_session);
        let enc_ref = Arc::clone(&encoder_label);
        tokio::spawn(async move {
            if let Err(e) = handle_stream_client(stream, active_ref, enc_ref).await {
                warn!("stream client ({peer}) ended: {e}");
            }
        });
    }
}

fn probe_encoder_label_once() -> String {
    H264Encoder::probe_preferred_name()
}

async fn run_control_server(
    ctrl_port: u16,
    active_session: Arc<StdMutex<Option<ActiveSessionHandle>>>,
    encoder_label: Arc<StdMutex<String>>,
) -> Result<(), String> {
    let listener = TcpListener::bind(format!("127.0.0.1:{ctrl_port}"))
        .await
        .map_err(|e| format!("failed to bind control port {ctrl_port}: {e}"))?;

    loop {
        let Ok((mut sock, _)) = listener.accept().await else {
            continue;
        };
        let active = Arc::clone(&active_session);
        let enc = Arc::clone(&encoder_label);
        tokio::spawn(async move {
            let mut buf = [0u8; 2048];
            let Ok(n) = sock.read(&mut buf).await else {
                return;
            };
            let head = String::from_utf8_lossy(&buf[..n]);
            let first = head.lines().next().unwrap_or("");
            let mut parts = first.split_whitespace();
            let method = parts.next().unwrap_or("");
            let path = parts.next().unwrap_or("");

            if method == "GET" && path == "/internal/health" {
                let label = enc.lock().map(|g| g.clone()).unwrap_or_default();
                let active_flag = active.lock().map(|g| g.is_some()).unwrap_or(false);
                let body = serde_json::json!({
                    "ok": true,
                    "encoder": label,
                    "streaming": active_flag,
                })
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            } else if method == "POST" && path == "/internal/disconnect" {
                cancel_current_session(&active);
                let body = r#"{"ok":true}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });
    }
}

fn cancel_current_session(active_session: &Arc<StdMutex<Option<ActiveSessionHandle>>>) {
    if let Ok(mut guard) = active_session.lock() {
        if let Some(prev) = guard.take() {
            prev.stop_flag.store(true, Ordering::SeqCst);
            prev.stop_notify.notify_waiters();
        }
    }
}

async fn verify_secret_with_gateway(secret: &str, controller_name: &str) -> Result<(), String> {
    if let Ok(dev) = std::env::var("FREEDESK_DEV_MESH_SECRET") {
        if !dev.is_empty() && dev == secret {
            return Ok(());
        }
    }

    let gw = gateway_port();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(3))
        .build()
        .map_err(|e| e.to_string())?;
    let res = client
        .post(format!("http://127.0.0.1:{gw}/internal/verify-secret"))
        .json(&serde_json::json!({
            "secret": secret,
            "controller_name": controller_name,
        }))
        .send()
        .await
        .map_err(|e| format!("verify-secret request failed: {e}"))?;

    if !res.status().is_success() {
        let status = res.status().as_u16();
        let txt = res.text().await.unwrap_or_default();
        let friendly = match status {
            409 => "对方正在远程控制其他电脑，控制他人期间不能被控制".to_string(),
            423 => "对方已关闭「允许本机被远程控制」".to_string(),
            403 => "安全密钥校验失败，请重新登录或重新配对".to_string(),
            _ => format!("authorization rejected ({status}): {txt}"),
        };
        return Err(friendly);
    }
    Ok(())
}

async fn notify_session_ended() {
    let gw = gateway_port();
    if let Ok(client) = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
    {
        let _ = client
            .post(format!("http://127.0.0.1:{gw}/internal/session-ended"))
            .send()
            .await;
    }
}

fn parse_query_params(query: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(k.to_string(), percent_decode(v));
        }
    }
    map
}

fn percent_decode(input: &str) -> String {
    let mut bytes = Vec::with_capacity(input.len());
    let raw = input.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'+' {
            bytes.push(b' ');
            i += 1;
        } else if raw[i] == b'%' && i + 2 < raw.len() {
            if let Ok(hex_str) = std::str::from_utf8(&raw[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    bytes.push(val);
                    i += 3;
                    continue;
                }
            }
            bytes.push(raw[i]);
            i += 1;
        } else {
            bytes.push(raw[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&bytes).to_string()
}

fn clamp_max_width(raw: u32) -> u32 {
    if raw == 0 {
        0
    } else {
        raw.clamp(640, 7680)
    }
}

fn clamp_max_height(raw: u32) -> u32 {
    if raw == 0 {
        0
    } else {
        raw.clamp(360, 4320)
    }
}

fn resolve_target_dimensions(src_w: u32, src_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if max_w == 0 || max_h == 0 {
        compute_scaled_dimensions(src_w, src_h, src_w, src_h)
    } else {
        compute_scaled_dimensions(src_w, src_h, max_w, max_h)
    }
}

async fn handle_stream_client(
    stream: TcpStream,
    active_session: Arc<StdMutex<Option<ActiveSessionHandle>>>,
    encoder_label: Arc<StdMutex<String>>,
) -> Result<(), String> {
    let mut query_map: HashMap<String, String> = HashMap::new();

    let ws_stream = tokio_tungstenite::accept_hdr_async(
        stream,
        |req: &Request, resp: Response| -> Result<Response, tokio_tungstenite::tungstenite::http::Response<Option<String>>> {
            if let Some(q) = req.uri().query() {
                query_map = parse_query_params(q);
            }
            let secret = query_map.get("secret").map(String::as_str).unwrap_or("");
            if secret.trim().is_empty() {
                let err = tokio_tungstenite::tungstenite::http::Response::builder()
                    .status(StatusCode::FORBIDDEN)
                    .body(Some("missing secret".to_string()))
                    .unwrap();
                return Err(err);
            }
            Ok(resp)
        },
    )
    .await
    .map_err(|e| format!("websocket handshake failed: {e}"))?;

    let secret = query_map.get("secret").cloned().unwrap_or_default();
    let controller = query_map
        .get("controller")
        .cloned()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "远程控制端".to_string());

    if let Err(e) = verify_secret_with_gateway(&secret, &controller).await {
        let mut ws_stream = ws_stream;
        let err_msg = serde_json::json!({ "type": "error", "message": e }).to_string();
        let _ = ws_stream.send(Message::Text(err_msg.into())).await;
        let _ = ws_stream.close(None).await;
        return Err(e);
    }

    let init_w = clamp_max_width(
        query_map
            .get("width")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0),
    );
    let init_h = clamp_max_height(
        query_map
            .get("height")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0),
    );
    let init_fps = query_map
        .get("fps")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(60)
        .clamp(10, 120);
    let init_bitrate = query_map
        .get("bitrate")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(10_000)
        .clamp(500, 50_000);

    // Replace any previous active stream cleanly
    cancel_current_session(&active_session);
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_notify = Arc::new(Notify::new());
    if let Ok(mut guard) = active_session.lock() {
        *guard = Some(ActiveSessionHandle {
            stop_flag: Arc::clone(&stop_flag),
            stop_notify: Arc::clone(&stop_notify),
        });
    }

    let cfg = Arc::new(SharedStreamConfig {
        bitrate_kbps: AtomicU32::new(init_bitrate),
        fps: AtomicU32::new(init_fps),
        max_width: AtomicU32::new(init_w),
        max_height: AtomicU32::new(init_h),
        force_idr: AtomicBool::new(true),
        reinit_needed: AtomicBool::new(false),
    });

    let (tx, mut rx) = mpsc::channel::<OutboundMsg>(4);
    let worker_stop = Arc::clone(&stop_flag);
    let worker_cfg = Arc::clone(&cfg);
    let worker_enc = Arc::clone(&encoder_label);

    let capture_thread = std::thread::spawn(move || {
        run_capture_encode_loop(tx, worker_stop, worker_cfg, worker_enc);
    });

    let (mut ws_sink, mut ws_source) = ws_stream.split();

    let send_task = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            let ws_msg = match msg {
                OutboundMsg::Text(t) => Message::Text(t.into()),
                OutboundMsg::Binary(b) => Message::Binary(b.into()),
            };
            if ws_sink.send(ws_msg).await.is_err() {
                break;
            }
        }
        let _ = ws_sink.close().await;
    });

    loop {
        tokio::select! {
            _ = stop_notify.notified() => {
                break;
            }
            incoming = ws_source.next() => {
                match incoming {
                    Some(Ok(Message::Binary(data))) => {
                        handle_input_packet(&data);
                    }
                    Some(Ok(Message::Text(txt))) => {
                        if let Ok(cmd) = serde_json::from_str::<ControlCommand>(&txt) {
                            match cmd.kind.as_str() {
                                "request_keyframe" => {
                                    cfg.force_idr.store(true, Ordering::SeqCst);
                                }
                                "config" => {
                                    if let Some(br) = cmd.bitrate_kbps {
                                        cfg.bitrate_kbps.store(br.clamp(500, 50_000), Ordering::SeqCst);
                                    }
                                    if let Some(f) = cmd.fps {
                                        let prev = cfg.fps.swap(f.clamp(10, 120), Ordering::SeqCst);
                                        if prev != f.clamp(10, 120) {
                                            cfg.reinit_needed.store(true, Ordering::SeqCst);
                                        }
                                    }
                                    if let (Some(w), Some(h)) = (cmd.max_width, cmd.max_height) {
                                        let cw = clamp_max_width(w);
                                        let ch = clamp_max_height(h);
                                        let pw = cfg.max_width.swap(cw, Ordering::SeqCst);
                                        let ph = cfg.max_height.swap(ch, Ordering::SeqCst);
                                        if pw != cw || ph != ch {
                                            cfg.reinit_needed.store(true, Ordering::SeqCst);
                                        }
                                    }
                                    cfg.force_idr.store(true, Ordering::SeqCst);
                                }
                                _ => {}
                            }
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(_)) => break,
                    _ => {}
                }
            }
        }
    }

    stop_flag.store(true, Ordering::SeqCst);
    let _ = capture_thread.join();
    send_task.abort();

    if let Ok(mut guard) = active_session.lock() {
        if guard
            .as_ref()
            .is_some_and(|h| Arc::ptr_eq(&h.stop_flag, &stop_flag))
        {
            guard.take();
        }
    }
    notify_session_ended().await;
    Ok(())
}

fn run_capture_encode_loop(
    tx: mpsc::Sender<OutboundMsg>,
    stop_flag: Arc<AtomicBool>,
    cfg: Arc<SharedStreamConfig>,
    encoder_label: Arc<StdMutex<String>>,
) {
    let mut capturer = DesktopCapturer::new();
    let (mut src_w, mut src_h) = capturer.dimensions();
    let mut max_w = cfg.max_width.load(Ordering::SeqCst);
    let mut max_h = cfg.max_height.load(Ordering::SeqCst);
    let mut fps = cfg.fps.load(Ordering::SeqCst);
    let mut bitrate_kbps = cfg.bitrate_kbps.load(Ordering::SeqCst);
    let (mut enc_w, mut enc_h) = resolve_target_dimensions(src_w, src_h, max_w, max_h);

    let mut encoder = match H264Encoder::new(enc_w, enc_h, fps, bitrate_kbps) {
        Ok(e) => e,
        Err(err) => {
            let err_msg = serde_json::json!({ "type": "error", "message": err }).to_string();
            let _ = tx.blocking_send(OutboundMsg::Text(err_msg));
            return;
        }
    };

    if let Ok(mut guard) = encoder_label.lock() {
        *guard = encoder.encoder_name().to_string();
    }

    let mut last_codec = encoder.codec_string().to_string();
    let hello = HelloPayload {
        kind: "hello",
        width: enc_w,
        height: enc_h,
        src_width: src_w,
        src_height: src_h,
        fps,
        bitrate_kbps,
        encoder: encoder.encoder_name().to_string(),
        codec: last_codec.clone(),
    };
    if let Ok(txt) = serde_json::to_string(&hello) {
        if tx.blocking_send(OutboundMsg::Text(txt)).is_err() {
            return;
        }
    }

    let mut nv12 = Vec::with_capacity((enc_w * enc_h * 3 / 2) as usize);
    let start_instant = Instant::now();
    let mut last_encode_at = Instant::now();
    let mut frame_index: u64 = 0;

    while !stop_flag.load(Ordering::SeqCst) {
        let frame_start = Instant::now();

        let next_bitrate = cfg.bitrate_kbps.load(Ordering::SeqCst);
        if next_bitrate != bitrate_kbps {
            bitrate_kbps = next_bitrate;
            encoder.set_bitrate_kbps(bitrate_kbps);
        }

        if cfg.reinit_needed.swap(false, Ordering::SeqCst) {
            max_w = cfg.max_width.load(Ordering::SeqCst);
            max_h = cfg.max_height.load(Ordering::SeqCst);
            fps = cfg.fps.load(Ordering::SeqCst);
            let (nw, nh) = resolve_target_dimensions(src_w, src_h, max_w, max_h);
            enc_w = nw;
            enc_h = nh;
            if let Ok(new_enc) = H264Encoder::new(enc_w, enc_h, fps, bitrate_kbps) {
                encoder = new_enc;
                nv12.reserve(((enc_w * enc_h * 3 / 2) as usize).saturating_sub(nv12.capacity()));
                cfg.force_idr.store(true, Ordering::SeqCst);
                last_codec = encoder.codec_string().to_string();
                let update_hello = HelloPayload {
                    kind: "hello",
                    width: enc_w,
                    height: enc_h,
                    src_width: src_w,
                    src_height: src_h,
                    fps,
                    bitrate_kbps,
                    encoder: encoder.encoder_name().to_string(),
                    codec: last_codec.clone(),
                };
                if let Ok(txt) = serde_json::to_string(&update_hello) {
                    let _ = tx.blocking_send(OutboundMsg::Text(txt));
                }
            }
        }

        let interval_ms = (1000 / fps.max(10)) as u32;
        let captured = match capturer.capture_frame(interval_ms) {
            Ok(Some(f)) => Some((f.width, f.height)),
            Ok(None) => None,
            Err(e) => {
                warn!("capture_frame error: {e}");
                None
            }
        };

        // Warm up async pipeline on initial frames and send periodic idle refreshes every 250ms
        let has_frame = if let Some((cw, ch)) = captured {
            if cw != src_w || ch != src_h {
                src_w = cw;
                src_h = ch;
                let (nw, nh) = resolve_target_dimensions(src_w, src_h, max_w, max_h);
                if nw != enc_w || nh != enc_h {
                    enc_w = nw;
                    enc_h = nh;
                    if let Ok(new_enc) = H264Encoder::new(enc_w, enc_h, fps, bitrate_kbps) {
                        encoder = new_enc;
                        cfg.force_idr.store(true, Ordering::SeqCst);
                    }
                }
            }
            true
        } else {
            frame_index < 3 || last_encode_at.elapsed() >= Duration::from_millis(250)
        };

        if has_frame {
            if let Some(frame) = capturer.last_frame() {
                bgra_to_nv12_scaled(frame.bgra, frame.width, frame.height, enc_w, enc_h, &mut nv12);

                let force_idr = cfg.force_idr.swap(false, Ordering::SeqCst) || frame_index == 0;
                let ts_us = start_instant.elapsed().as_micros() as u64;
                let ts_100ns = (ts_us * 10) as i64;
                let dur_100ns = (10_000_000i64) / (fps as i64);

                last_encode_at = Instant::now();
                match encoder.encode(&nv12, ts_100ns, dur_100ns, force_idr) {
                    Ok(Some(pkt)) => {
                        if pkt.codec_string != last_codec {
                            last_codec = pkt.codec_string.clone();
                            let update_hello = HelloPayload {
                                kind: "hello",
                                width: enc_w,
                                height: enc_h,
                                src_width: src_w,
                                src_height: src_h,
                                fps,
                                bitrate_kbps,
                                encoder: encoder.encoder_name().to_string(),
                                codec: last_codec.clone(),
                            };
                            let _ = tx.try_send(OutboundMsg::Text(
                                serde_json::to_string(&update_hello).unwrap_or_default(),
                            ));
                        }

                        // Binary header: [0x01][flags][width u16 le][height u16 le][ts_us u64 le][payload...]
                        let mut packet = Vec::with_capacity(14 + pkt.data.len());
                        packet.push(0x01);
                        packet.push(if pkt.is_keyframe { 0x01 } else { 0x00 });
                        packet.extend_from_slice(&(enc_w as u16).to_le_bytes());
                        packet.extend_from_slice(&(enc_h as u16).to_le_bytes());
                        packet.extend_from_slice(&ts_us.to_le_bytes());
                        packet.extend_from_slice(&pkt.data);

                        if pkt.is_keyframe {
                            if tx.blocking_send(OutboundMsg::Binary(packet)).is_err() {
                                break;
                            }
                        } else if let Err(mpsc::error::TrySendError::Closed(_)) =
                            tx.try_send(OutboundMsg::Binary(packet))
                        {
                            break;
                        }
                        frame_index += 1;
                    }
                    Ok(None) => {}
                    Err(e) => {
                        warn!("encode frame error: {e}");
                    }
                }
            }
        }

        let target_frame_dur = Duration::from_micros(1_000_000 / (fps as u64));
        let elapsed = frame_start.elapsed();
        if elapsed < target_frame_dur {
            std::thread::sleep(target_frame_dur - elapsed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::resolve_target_dimensions;

    #[test]
    fn resolves_native_and_capped_host_dimensions() {
        assert_eq!(resolve_target_dimensions(2560, 1440, 0, 0), (2560, 1440));
        assert_eq!(resolve_target_dimensions(1920, 1080, 0, 0), (1920, 1080));
        assert_eq!(resolve_target_dimensions(2560, 1440, 1920, 1080), (1920, 1080));
        assert_eq!(resolve_target_dimensions(1920, 1080, 2560, 1440), (1920, 1080));
    }
}
