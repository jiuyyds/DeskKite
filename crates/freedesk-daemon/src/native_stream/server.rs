use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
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
    bgra_to_nv12_scaled, compute_scaled_dimensions, CaptureRect, DesktopCapturer,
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
    auto_abr: Option<bool>,
    user_res_locked: Option<bool>,
    ts_ms: Option<u64>,
    decode_queue: Option<u32>,
    #[allow(dead_code)]
    recv_fps: Option<u32>,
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
    codec_family: String,
}

enum OutboundMsg {
    Text(String),
    Binary(Vec<u8>),
}

struct SharedCaptureRect {
    left: AtomicI32,
    top: AtomicI32,
    width: AtomicI32,
    height: AtomicI32,
}

impl SharedCaptureRect {
    fn new() -> Self {
        Self {
            left: AtomicI32::new(0),
            top: AtomicI32::new(0),
            width: AtomicI32::new(0),
            height: AtomicI32::new(0),
        }
    }

    fn store(&self, rect: CaptureRect) {
        self.left.store(rect.left, Ordering::Relaxed);
        self.top.store(rect.top, Ordering::Relaxed);
        self.width.store(rect.width, Ordering::Relaxed);
        self.height.store(rect.height, Ordering::Relaxed);
    }

    fn load(&self) -> CaptureRect {
        CaptureRect {
            left: self.left.load(Ordering::Relaxed),
            top: self.top.load(Ordering::Relaxed),
            width: self.width.load(Ordering::Relaxed),
            height: self.height.load(Ordering::Relaxed),
        }
    }
}

struct SendMetrics {
    in_flight_frames: AtomicU32,
    last_send_ms: AtomicU32,
    bytes_sent_window: AtomicU64,
    client_decode_queue: AtomicU32,
    live_rtt_ms: AtomicU32,
}

impl SendMetrics {
    fn new() -> Self {
        Self {
            in_flight_frames: AtomicU32::new(0),
            last_send_ms: AtomicU32::new(0),
            bytes_sent_window: AtomicU64::new(0),
            client_decode_queue: AtomicU32::new(0),
            live_rtt_ms: AtomicU32::new(0),
        }
    }

    fn dec_in_flight(&self) {
        let _ = self
            .in_flight_frames
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                Some(v.saturating_sub(1))
            });
    }
}

struct SharedStreamConfig {
    bitrate_kbps: AtomicU32,
    max_bitrate_kbps: AtomicU32,
    fps: AtomicU32,
    max_width: AtomicU32,
    max_height: AtomicU32,
    prefer_hevc: AtomicBool,
    auto_abr: AtomicBool,
    user_res_locked: AtomicBool,
    force_idr: AtomicBool,
    reinit_needed: AtomicBool,
    abr_reset_needed: AtomicBool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AbrStepOutcome {
    pub next_bitrate_kbps: Option<u32>,
    pub next_res_cap: Option<(u32, u32)>,
}

/// Real-time AIMD bitrate & resolution controller driven by WebSocket send latency,
/// in-flight backpressure, and client decode queue depth.
pub struct AbrController {
    min_kbps: u32,
    max_kbps: u32,
    current_kbps: u32,
    low_bw_streak: u32,
    clean_streak: u32,
    auto_downscaled: bool,
}

impl AbrController {
    pub fn new(initial_kbps: u32, max_kbps: u32) -> Self {
        let max_c = max_kbps.clamp(400, 50_000);
        let cur = initial_kbps.clamp(400, max_c);
        Self {
            min_kbps: 400,
            max_kbps: max_c,
            current_kbps: cur,
            low_bw_streak: 0,
            clean_streak: 0,
            auto_downscaled: false,
        }
    }

    pub fn current_kbps(&self) -> u32 {
        self.current_kbps
    }

    pub fn reset(&mut self, bitrate_kbps: u32, max_kbps: u32, clear_downscale: bool) {
        self.max_kbps = max_kbps.clamp(400, 50_000);
        self.current_kbps = bitrate_kbps.clamp(self.min_kbps, self.max_kbps);
        self.low_bw_streak = 0;
        self.clean_streak = 0;
        if clear_downscale {
            self.auto_downscaled = false;
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        skipped_frames: u32,
        encoded_frames: u32,
        in_flight: u32,
        last_send_ms: u32,
        client_decode_queue: u32,
        interval_ms: u32,
        enc_w: u32,
        src_w: u32,
        user_res_locked: bool,
    ) -> AbrStepOutcome {
        let mut out = AbrStepOutcome {
            next_bitrate_kbps: None,
            next_res_cap: None,
        };

        let send_congestion_ms = (interval_ms * 3 / 2).max(25);
        let send_clean_ms = (interval_ms / 2).max(8);

        let congested = skipped_frames > 0
            || in_flight >= 2
            || last_send_ms > send_congestion_ms
            || client_decode_queue >= 2;

        let clean = skipped_frames == 0
            && in_flight == 0
            && last_send_ms <= send_clean_ms
            && client_decode_queue <= 1
            && encoded_frames > 0;

        if congested {
            self.clean_streak = 0;
            let next = ((self.current_kbps * 72) / 100).max(self.min_kbps);
            if next != self.current_kbps {
                self.current_kbps = next;
                out.next_bitrate_kbps = Some(next);
            }
            self.low_bw_streak += 1;

            if !user_res_locked && self.low_bw_streak >= 5 {
                if enc_w > 1920 && self.current_kbps <= 1500 {
                    self.auto_downscaled = true;
                    self.low_bw_streak = 0;
                    out.next_res_cap = Some((1920, 1080));
                } else if enc_w > 1280 && self.current_kbps <= 750 {
                    self.auto_downscaled = true;
                    self.low_bw_streak = 0;
                    out.next_res_cap = Some((1280, 720));
                }
            }
            return out;
        }

        if clean {
            self.low_bw_streak = 0;
            self.clean_streak += 1;

            if self.clean_streak >= 4 {
                let next = ((self.current_kbps * 112) / 100 + 150).min(self.max_kbps);
                if next > self.current_kbps {
                    self.current_kbps = next;
                    out.next_bitrate_kbps = Some(next);
                }
            }

            if !user_res_locked && self.auto_downscaled && self.clean_streak >= 20 {
                if enc_w <= 1280 && src_w > 1920 && self.current_kbps >= 3500 {
                    self.clean_streak = 0;
                    out.next_res_cap = Some((1920, 1080));
                } else if enc_w <= 1280 && src_w > 1280 && src_w <= 1920 && self.current_kbps >= 3500 {
                    self.clean_streak = 0;
                    self.auto_downscaled = false;
                    out.next_res_cap = Some((0, 0));
                } else if enc_w <= 1920 && src_w > 1920 && self.current_kbps >= 7500 {
                    self.clean_streak = 0;
                    self.auto_downscaled = false;
                    out.next_res_cap = Some((0, 0));
                }
            }
            return out;
        }

        self.low_bw_streak = 0;
        self.clean_streak = 0;
        out
    }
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
        .no_proxy()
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
        .no_proxy()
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
        .clamp(400, 50_000);
    let prefer_hevc = query_map
        .get("codecs")
        .map(|s| s.split(',').any(|c| c.trim().eq_ignore_ascii_case("hevc")))
        .unwrap_or(false);
    let auto_abr = query_map
        .get("abr")
        .map(|s| s != "0" && !s.eq_ignore_ascii_case("false"))
        .unwrap_or(true);
    let user_res_locked = (init_w > 0 && init_h > 0) || !auto_abr;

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
        max_bitrate_kbps: AtomicU32::new(if auto_abr {
            init_bitrate.max(16_000)
        } else {
            init_bitrate
        }),
        fps: AtomicU32::new(init_fps),
        max_width: AtomicU32::new(init_w),
        max_height: AtomicU32::new(init_h),
        prefer_hevc: AtomicBool::new(prefer_hevc),
        auto_abr: AtomicBool::new(auto_abr),
        user_res_locked: AtomicBool::new(user_res_locked),
        force_idr: AtomicBool::new(true),
        reinit_needed: AtomicBool::new(false),
        abr_reset_needed: AtomicBool::new(false),
    });

    let metrics = Arc::new(SendMetrics::new());
    let capture_rect = Arc::new(SharedCaptureRect::new());
    let session_start = Instant::now();
    let (tx, mut rx) = mpsc::channel::<OutboundMsg>(8);
    let worker_stop = Arc::clone(&stop_flag);
    let worker_cfg = Arc::clone(&cfg);
    let worker_enc = Arc::clone(&encoder_label);
    let worker_metrics = Arc::clone(&metrics);
    let worker_rect = Arc::clone(&capture_rect);

    let capture_thread = std::thread::spawn(move || {
        run_capture_encode_loop(
            tx,
            worker_stop,
            worker_cfg,
            worker_enc,
            worker_metrics,
            worker_rect,
            session_start,
        );
    });

    let (mut ws_sink, mut ws_source) = ws_stream.split();
    let send_metrics = Arc::clone(&metrics);

    let send_task = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            match msg {
                OutboundMsg::Text(t) => {
                    if ws_sink.send(Message::Text(t.into())).await.is_err() {
                        break;
                    }
                }
                OutboundMsg::Binary(b) => {
                    let len = b.len() as u64;
                    let t0 = Instant::now();
                    let res = ws_sink.send(Message::Binary(b.into())).await;
                    let send_ms = t0.elapsed().as_millis().min(u32::MAX as u128) as u32;
                    send_metrics.last_send_ms.store(send_ms, Ordering::Relaxed);
                    send_metrics.bytes_sent_window.fetch_add(len, Ordering::Relaxed);
                    send_metrics.dec_in_flight();
                    if res.is_err() {
                        break;
                    }
                }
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
                        handle_input_packet(&data, capture_rect.load());
                    }
                    Some(Ok(Message::Text(txt))) => {
                        if let Ok(cmd) = serde_json::from_str::<ControlCommand>(&txt) {
                            match cmd.kind.as_str() {
                                "request_keyframe" => {
                                    cfg.force_idr.store(true, Ordering::SeqCst);
                                }
                                "fallback_h264" => {
                                    if cfg.prefer_hevc.swap(false, Ordering::SeqCst) {
                                        cfg.reinit_needed.store(true, Ordering::SeqCst);
                                    }
                                }
                                "pong" => {
                                    if let Some(ts) = cmd.ts_ms {
                                        let now_ms = session_start.elapsed().as_millis() as u64;
                                        let rtt = now_ms.saturating_sub(ts).min(9999) as u32;
                                        metrics.live_rtt_ms.store(rtt, Ordering::Relaxed);
                                    }
                                }
                                "client_stats" => {
                                    if let Some(q) = cmd.decode_queue {
                                        metrics.client_decode_queue.store(q, Ordering::Relaxed);
                                    }
                                }
                                "config" => {
                                    if let Some(abr) = cmd.auto_abr {
                                        cfg.auto_abr.store(abr, Ordering::SeqCst);
                                    }
                                    if let Some(locked) = cmd.user_res_locked {
                                        cfg.user_res_locked.store(locked, Ordering::SeqCst);
                                    }
                                    if let Some(br) = cmd.bitrate_kbps {
                                        let clamped = br.clamp(400, 50_000);
                                        cfg.bitrate_kbps.store(clamped, Ordering::SeqCst);
                                        let ceiling = if cfg.auto_abr.load(Ordering::SeqCst) {
                                            clamped.max(16_000)
                                        } else {
                                            clamped
                                        };
                                        cfg.max_bitrate_kbps.store(ceiling, Ordering::SeqCst);
                                        cfg.abr_reset_needed.store(true, Ordering::SeqCst);
                                    }
                                    if let Some(f) = cmd.fps {
                                        let clamped_fps = f.clamp(10, 120);
                                        let prev = cfg.fps.swap(clamped_fps, Ordering::SeqCst);
                                        if prev != clamped_fps {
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
    // Abort send_task BEFORE joining capture_thread so dropping rx immediately unblocks any blocking_send.
    send_task.abort();
    let _ = capture_thread.join();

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

fn send_hello(
    tx: &mpsc::Sender<OutboundMsg>,
    enc_w: u32,
    enc_h: u32,
    src_w: u32,
    src_h: u32,
    fps: u32,
    bitrate_kbps: u32,
    encoder: &H264Encoder,
    blocking: bool,
) -> bool {
    let hello = HelloPayload {
        kind: "hello",
        width: enc_w,
        height: enc_h,
        src_width: src_w,
        src_height: src_h,
        fps,
        bitrate_kbps,
        encoder: encoder.encoder_name().to_string(),
        codec: encoder.codec_string().to_string(),
        codec_family: encoder.codec().as_str().to_string(),
    };
    if let Ok(txt) = serde_json::to_string(&hello) {
        if blocking {
            return tx.blocking_send(OutboundMsg::Text(txt)).is_ok();
        } else {
            return !matches!(
                tx.try_send(OutboundMsg::Text(txt)),
                Err(mpsc::error::TrySendError::Closed(_))
            );
        }
    }
    true
}

fn run_capture_encode_loop(
    tx: mpsc::Sender<OutboundMsg>,
    stop_flag: Arc<AtomicBool>,
    cfg: Arc<SharedStreamConfig>,
    encoder_label: Arc<StdMutex<String>>,
    metrics: Arc<SendMetrics>,
    capture_rect: Arc<SharedCaptureRect>,
    session_start: Instant,
) {
    let mut capturer = DesktopCapturer::new();
    capture_rect.store(capturer.desktop_rect());
    let (mut src_w, mut src_h) = capturer.dimensions();
    let mut max_w = cfg.max_width.load(Ordering::SeqCst);
    let mut max_h = cfg.max_height.load(Ordering::SeqCst);
    let mut fps = cfg.fps.load(Ordering::SeqCst);
    let mut bitrate_kbps = cfg.bitrate_kbps.load(Ordering::SeqCst);
    let mut prefer_hevc = cfg.prefer_hevc.load(Ordering::SeqCst);
    let (mut enc_w, mut enc_h) = resolve_target_dimensions(src_w, src_h, max_w, max_h);

    let mut encoder = match H264Encoder::new_with_preference(prefer_hevc, enc_w, enc_h, fps, bitrate_kbps) {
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
    if !send_hello(
        &tx,
        enc_w,
        enc_h,
        src_w,
        src_h,
        fps,
        bitrate_kbps,
        &encoder,
        true,
    ) {
        return;
    }

    let mut abr = AbrController::new(bitrate_kbps, cfg.max_bitrate_kbps.load(Ordering::SeqCst));
    let mut nv12 = Vec::with_capacity((enc_w * enc_h * 3 / 2) as usize);
    let mut frame_index: u64 = 0;

    let mut last_abr_tick = Instant::now();
    let mut last_telemetry_tick = Instant::now();
    let mut skipped_frames_window: u32 = 0;
    let mut encoded_frames_window: u32 = 0;
    let mut encoded_frames_1s: u32 = 0;

    while !stop_flag.load(Ordering::SeqCst) {
        let frame_start = Instant::now();

        if cfg.abr_reset_needed.swap(false, Ordering::SeqCst) {
            let next_br = cfg.bitrate_kbps.load(Ordering::SeqCst);
            let max_br = cfg.max_bitrate_kbps.load(Ordering::SeqCst);
            abr.reset(next_br, max_br, true);
            if next_br != bitrate_kbps {
                bitrate_kbps = next_br;
                encoder.set_bitrate_kbps(bitrate_kbps);
            }
        } else {
            let next_bitrate = cfg.bitrate_kbps.load(Ordering::SeqCst);
            if next_bitrate != bitrate_kbps {
                bitrate_kbps = next_bitrate;
                encoder.set_bitrate_kbps(bitrate_kbps);
            }
        }

        if cfg.reinit_needed.swap(false, Ordering::SeqCst) {
            max_w = cfg.max_width.load(Ordering::SeqCst);
            max_h = cfg.max_height.load(Ordering::SeqCst);
            fps = cfg.fps.load(Ordering::SeqCst);
            prefer_hevc = cfg.prefer_hevc.load(Ordering::SeqCst);
            let (nw, nh) = resolve_target_dimensions(src_w, src_h, max_w, max_h);
            enc_w = nw;
            enc_h = nh;
            if let Ok(new_enc) =
                H264Encoder::new_with_preference(prefer_hevc, enc_w, enc_h, fps, bitrate_kbps)
            {
                encoder = new_enc;
                if let Ok(mut guard) = encoder_label.lock() {
                    *guard = encoder.encoder_name().to_string();
                }
                nv12.reserve(((enc_w * enc_h * 3 / 2) as usize).saturating_sub(nv12.capacity()));
                cfg.force_idr.store(true, Ordering::SeqCst);
                last_codec = encoder.codec_string().to_string();
                send_hello(
                    &tx,
                    enc_w,
                    enc_h,
                    src_w,
                    src_h,
                    fps,
                    bitrate_kbps,
                    &encoder,
                    true,
                );
            }
        }

        let interval_ms = (1000 / fps.max(10)) as u32;

        // Closed-loop ABR evaluation every 500ms
        if last_abr_tick.elapsed() >= Duration::from_millis(500) {
            last_abr_tick = Instant::now();
            if cfg.auto_abr.load(Ordering::SeqCst) {
                let outcome = abr.step(
                    skipped_frames_window,
                    encoded_frames_window,
                    metrics.in_flight_frames.load(Ordering::Relaxed),
                    metrics.last_send_ms.load(Ordering::Relaxed),
                    metrics.client_decode_queue.load(Ordering::Relaxed),
                    interval_ms,
                    enc_w,
                    src_w,
                    cfg.user_res_locked.load(Ordering::SeqCst),
                );
                if let Some(next_kbps) = outcome.next_bitrate_kbps {
                    bitrate_kbps = next_kbps;
                    cfg.bitrate_kbps.store(next_kbps, Ordering::Relaxed);
                    encoder.set_bitrate_kbps(next_kbps);
                }
                if let Some((rw, rh)) = outcome.next_res_cap {
                    cfg.max_width.store(rw, Ordering::SeqCst);
                    cfg.max_height.store(rh, Ordering::SeqCst);
                    cfg.reinit_needed.store(true, Ordering::SeqCst);
                }
            }
            skipped_frames_window = 0;
            encoded_frames_window = 0;
        }

        // 1s ping + telemetry heartbeat
        if last_telemetry_tick.elapsed() >= Duration::from_secs(1) {
            let elapsed_s = last_telemetry_tick.elapsed().as_secs_f64().max(0.2);
            last_telemetry_tick = Instant::now();
            let bytes = metrics.bytes_sent_window.swap(0, Ordering::Relaxed);
            let actual_kbps = (((bytes as f64) * 8.0) / elapsed_s / 1000.0).round() as u32;
            let ts_ms = session_start.elapsed().as_millis() as u64;
            let ping_txt = serde_json::json!({ "type": "ping", "ts_ms": ts_ms }).to_string();
            let tele_txt = serde_json::json!({
                "type": "telemetry",
                "target_kbps": bitrate_kbps,
                "actual_kbps": actual_kbps,
                "rtt_ms": metrics.live_rtt_ms.load(Ordering::Relaxed),
                "codec": encoder.codec().as_str(),
                "encoder": encoder.encoder_name(),
                "fps": encoded_frames_1s,
            })
            .to_string();
            encoded_frames_1s = 0;
            let _ = tx.try_send(OutboundMsg::Text(ping_txt));
            let _ = tx.try_send(OutboundMsg::Text(tele_txt));
        }

        // Pre-encode backpressure pacing: skip encoding BEFORE feeding the encoder so the
        // H.264/HEVC P-frame reference chain is never broken on the wire.
        let force_idr_pending = cfg.force_idr.load(Ordering::SeqCst);
        let in_flight = metrics.in_flight_frames.load(Ordering::Relaxed);
        let client_q = metrics.client_decode_queue.load(Ordering::Relaxed);
        if frame_index >= 3 && !force_idr_pending && (in_flight >= 2 || client_q >= 3) {
            skipped_frames_window += 1;
            std::thread::sleep(Duration::from_millis(5));
            continue;
        }

        let captured = match capturer.capture_frame(interval_ms) {
            Ok(Some(f)) => {
                let dims = (f.width, f.height);
                capture_rect.store(capturer.desktop_rect());
                Some(dims)
            }
            Ok(None) => None,
            Err(e) => {
                warn!("capture_frame error: {e}");
                None
            }
        };

        // Zero idle waste: encode ONLY when a new desktop frame arrived, during initial warmup,
        // or when an explicit keyframe was requested.
        let has_frame = if let Some((cw, ch)) = captured {
            if cw != src_w || ch != src_h {
                src_w = cw;
                src_h = ch;
                let (nw, nh) = resolve_target_dimensions(src_w, src_h, max_w, max_h);
                if nw != enc_w || nh != enc_h {
                    enc_w = nw;
                    enc_h = nh;
                    if let Ok(new_enc) = H264Encoder::new_with_preference(
                        prefer_hevc,
                        enc_w,
                        enc_h,
                        fps,
                        bitrate_kbps,
                    ) {
                        encoder = new_enc;
                        nv12.reserve(((enc_w * enc_h * 3 / 2) as usize).saturating_sub(nv12.capacity()));
                        cfg.force_idr.store(true, Ordering::SeqCst);
                        last_codec = encoder.codec_string().to_string();
                        send_hello(
                            &tx,
                            enc_w,
                            enc_h,
                            src_w,
                            src_h,
                            fps,
                            bitrate_kbps,
                            &encoder,
                            false,
                        );
                    }
                }
            }
            true
        } else {
            frame_index < 3 || cfg.force_idr.load(Ordering::SeqCst)
        };

        if has_frame {
            if let Some(frame) = capturer.last_frame() {
                bgra_to_nv12_scaled(frame.bgra, frame.width, frame.height, enc_w, enc_h, &mut nv12);

                let force_idr = cfg.force_idr.swap(false, Ordering::SeqCst) || frame_index == 0;
                let ts_us = session_start.elapsed().as_micros() as u64;
                let ts_100ns = (ts_us * 10) as i64;
                let dur_100ns = (10_000_000i64) / (fps as i64);

                match encoder.encode(&nv12, ts_100ns, dur_100ns, force_idr) {
                    Ok(Some(pkt)) => {
                        if pkt.codec_string != last_codec {
                            last_codec = pkt.codec_string.clone();
                            send_hello(
                                &tx,
                                enc_w,
                                enc_h,
                                src_w,
                                src_h,
                                fps,
                                bitrate_kbps,
                                &encoder,
                                false,
                            );
                        }

                        // Binary header: [0x01][flags][width u16 le][height u16 le][ts_us u64 le][payload...]
                        let mut packet = Vec::with_capacity(14 + pkt.data.len());
                        packet.push(0x01);
                        packet.push(if pkt.is_keyframe { 0x01 } else { 0x00 });
                        packet.extend_from_slice(&(enc_w as u16).to_le_bytes());
                        packet.extend_from_slice(&(enc_h as u16).to_le_bytes());
                        packet.extend_from_slice(&ts_us.to_le_bytes());
                        packet.extend_from_slice(&pkt.data);

                        metrics.in_flight_frames.fetch_add(1, Ordering::Relaxed);
                        if tx.blocking_send(OutboundMsg::Binary(packet)).is_err() {
                            metrics.dec_in_flight();
                            break;
                        }
                        frame_index += 1;
                        encoded_frames_window += 1;
                        encoded_frames_1s += 1;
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
    use super::{resolve_target_dimensions, AbrController};

    #[test]
    fn resolves_native_and_capped_host_dimensions() {
        assert_eq!(resolve_target_dimensions(2560, 1440, 0, 0), (2560, 1440));
        assert_eq!(resolve_target_dimensions(1920, 1080, 0, 0), (1920, 1080));
        assert_eq!(resolve_target_dimensions(2560, 1440, 1920, 1080), (1920, 1080));
        assert_eq!(resolve_target_dimensions(1920, 1080, 2560, 1440), (1920, 1080));
    }

    #[test]
    fn abr_drops_fast_on_congestion_and_clamps_floor() {
        let mut abr = AbrController::new(6000, 16000);
        let out = abr.step(1, 10, 2, 35, 0, 16, 2560, 2560, false);
        assert_eq!(out.next_bitrate_kbps, Some(4320));
        assert_eq!(abr.current_kbps(), 4320);

        for _ in 0..20 {
            let _ = abr.step(2, 0, 2, 80, 2, 16, 2560, 2560, false);
        }
        assert_eq!(abr.current_kbps(), 400);
    }

    #[test]
    fn abr_downscales_after_sustained_congestion_and_upscales_when_clean() {
        let mut abr = AbrController::new(1800, 16000);
        let mut downscale = None;
        for _ in 0..6 {
            let o = abr.step(1, 5, 2, 40, 2, 16, 2560, 2560, false);
            if o.next_res_cap.is_some() {
                downscale = o.next_res_cap;
            }
        }
        assert_eq!(downscale, Some((1920, 1080)));
        assert!(abr.current_kbps() <= 1500);

        // Sustained clean windows gradually raise bitrate and eventually restore native 0x0
        let mut restored = None;
        for _ in 0..25 {
            let o = abr.step(0, 30, 0, 4, 0, 16, 1920, 2560, false);
            if o.next_res_cap.is_some() {
                restored = o.next_res_cap;
            }
        }
        assert!(abr.current_kbps() >= 7500);
        assert_eq!(restored, Some((0, 0)));
    }
}
