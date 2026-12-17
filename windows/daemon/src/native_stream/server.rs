use std::collections::HashMap;
use std::os::windows::io::AsRawSocket;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use freedesk_core::protocol::abr::{bitrate_ceiling, clamp_bitrate};
use freedesk_core::protocol::audio::AudioServerMsg;
use freedesk_core::protocol::control::{clamp_fps, parse_query_params};
use freedesk_core::protocol::scale::{
    bgra_to_nv12_scaled, clamp_max_height, clamp_max_width, resolve_target_dimensions,
};
use freedesk_core::protocol::terminal::TerminalServerMsg;
use freedesk_core::protocol::{
    AbrController, ControlCommand, HelloPayload, ServerMessage, StreamOptions, VideoPacket,
    DEFAULT_STREAM_PORT,
};
use freedesk_windows_clipboard::sync_engine::{
    run_clipboard_sync, ClipboardCommand, ClipboardSyncConfig,
};
use freedesk_windows_clipboard::{default_host_staging_dir, local_machine_fingerprint};
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Notify};
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::Message;
use tracing::{info, warn};
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::Networking::WinSock::{setsockopt, SOCKET, SOL_SOCKET, SO_RCVBUF, SO_SNDBUF};

use crate::host_gateway::gateway_port;
use crate::native_stream::audio::run_audio_session;
use crate::native_stream::capture::{CaptureRect, DesktopCapturer};
use crate::native_stream::encoder::H264Encoder;
use crate::native_stream::input::InputDispatcher;
use crate::native_stream::privacy::{PrivacyCurtainHandle, PrivacyStateEvent};
use crate::native_stream::terminal::run_terminal_session;

struct HighResTimerGuard;

impl HighResTimerGuard {
    fn new() -> Self {
        unsafe {
            let _ = timeBeginPeriod(1);
        }
        Self
    }
}

impl Drop for HighResTimerGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = timeEndPeriod(1);
        }
    }
}

fn tune_stream_socket(stream: &TcpStream) {
    let _ = stream.set_nodelay(true);
    let sock = SOCKET(stream.as_raw_socket() as usize);
    let snd_buf: i32 = 4 * 1024 * 1024;
    let rcv_buf: i32 = 2 * 1024 * 1024;
    unsafe {
        let _ = setsockopt(
            sock,
            SOL_SOCKET,
            SO_SNDBUF,
            Some(&snd_buf.to_ne_bytes()),
        );
        let _ = setsockopt(
            sock,
            SOL_SOCKET,
            SO_RCVBUF,
            Some(&rcv_buf.to_ne_bytes()),
        );
    }
}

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

enum OutboundMsg {
    Text(ServerMessage),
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

struct ActiveSessionHandle {
    stop_flag: Arc<AtomicBool>,
    stop_notify: Arc<Notify>,
}

pub async fn run_capture_agent() -> Result<(), String> {
    let ws_port = stream_port();
    let ctrl_port = stream_control_port();

    let active_session: Arc<StdMutex<Option<ActiveSessionHandle>>> =
        Arc::new(StdMutex::new(None));
    let active_audio: Arc<StdMutex<Option<Arc<AtomicBool>>>> = Arc::new(StdMutex::new(None));
    let active_clipboard: Arc<StdMutex<Option<mpsc::UnboundedSender<ClipboardCommand>>>> =
        Arc::new(StdMutex::new(None));
    let encoder_label: Arc<StdMutex<String>> =
        Arc::new(StdMutex::new(probe_encoder_label_once()));
    info!(
        "Capture agent preferred H.264 encoder: {}",
        encoder_label.lock().map(|g| g.clone()).unwrap_or_default()
    );

    let ctrl_active = Arc::clone(&active_session);
    let ctrl_audio = Arc::clone(&active_audio);
    let ctrl_clip = Arc::clone(&active_clipboard);
    let ctrl_enc = Arc::clone(&encoder_label);
    tokio::spawn(async move {
        if let Err(e) =
            run_control_server(ctrl_port, ctrl_active, ctrl_audio, ctrl_clip, ctrl_enc).await
        {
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
        tune_stream_socket(&stream);

        let active_ref = Arc::clone(&active_session);
        let audio_ref = Arc::clone(&active_audio);
        let clip_ref = Arc::clone(&active_clipboard);
        let enc_ref = Arc::clone(&encoder_label);
        tokio::spawn(async move {
            if let Err(e) =
                handle_stream_client(stream, active_ref, audio_ref, clip_ref, enc_ref).await
            {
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
    active_audio: Arc<StdMutex<Option<Arc<AtomicBool>>>>,
    active_clipboard: Arc<StdMutex<Option<mpsc::UnboundedSender<ClipboardCommand>>>>,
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
        let audio = Arc::clone(&active_audio);
        let clip = Arc::clone(&active_clipboard);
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
                stop_active_audio(&audio);
                stop_active_clipboard(&clip);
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

fn stop_active_audio(active_audio: &Arc<StdMutex<Option<Arc<AtomicBool>>>>) {
    if let Ok(mut guard) = active_audio.lock() {
        if let Some(prev) = guard.take() {
            prev.store(true, Ordering::SeqCst);
        }
    }
}

fn stop_active_clipboard(
    active_clipboard: &Arc<StdMutex<Option<mpsc::UnboundedSender<ClipboardCommand>>>>,
) {
    if let Ok(mut guard) = active_clipboard.lock() {
        if let Some(prev) = guard.take() {
            let _ = prev.send(ClipboardCommand::Stop);
        }
    }
}

async fn verify_clipboard_secret_with_gateway(secret: &str) -> Result<(), String> {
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
        .post(format!("http://127.0.0.1:{gw}/internal/verify-clipboard-secret"))
        .json(&serde_json::json!({ "secret": secret }))
        .send()
        .await
        .map_err(|e| format!("verify-clipboard-secret failed: {e}"))?;
    if !res.status().is_success() {
        return Err(format!("clipboard auth rejected ({})", res.status().as_u16()));
    }
    Ok(())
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

async fn handle_stream_client(
    stream: TcpStream,
    active_session: Arc<StdMutex<Option<ActiveSessionHandle>>>,
    active_audio: Arc<StdMutex<Option<Arc<AtomicBool>>>>,
    active_clipboard: Arc<StdMutex<Option<mpsc::UnboundedSender<ClipboardCommand>>>>,
    encoder_label: Arc<StdMutex<String>>,
) -> Result<(), String> {
    let mut query_map: HashMap<String, String> = HashMap::new();
    let mut req_path = String::new();

    let (stream, config) = freedesk_windows_clipboard::transport::prepare_socket(stream)
        .await
        .map_err(|e| format!("websocket request failed: {e}"))?;
    let ws_stream = tokio_tungstenite::accept_hdr_async_with_config(
        stream,
        |req: &Request, resp: Response| -> Result<Response, tokio_tungstenite::tungstenite::http::Response<Option<String>>> {
            req_path = req.uri().path().to_string();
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
        config,
    )
    .await
    .map_err(|e| format!("websocket handshake failed: {e}"))?;

    let secret = query_map.get("secret").cloned().unwrap_or_default();

    // Dedicated independent WebSocket channel for bidirectional shared clipboard (text + image + files)
    if req_path == "/clipboard" {
        if let Err(e) = verify_clipboard_secret_with_gateway(&secret).await {
            let mut ws_stream = ws_stream;
            let _ = ws_stream.close(None).await;
            return Err(e);
        }
        stop_active_clipboard(&active_clipboard);
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        if let Ok(mut guard) = active_clipboard.lock() {
            *guard = Some(cmd_tx);
        }
        return run_clipboard_sync(
            ws_stream,
            ClipboardSyncConfig {
                role: "host".to_string(),
                machine_id: local_machine_fingerprint(),
                staging_root: default_host_staging_dir(),
                initial_enabled: true,
            },
            None,
            cmd_rx,
        )
        .await;
    }

    // Dedicated independent WebSocket channel for interactive PowerShell remote terminal
    if req_path == "/terminal" {
        if let Err(e) = verify_clipboard_secret_with_gateway(&secret).await {
            let mut ws_stream = ws_stream;
            if let Ok(err_msg) = serde_json::to_string(&TerminalServerMsg::Error {
                message: e.clone(),
            }) {
                let _ = ws_stream.send(Message::Text(err_msg.into())).await;
            }
            let _ = ws_stream.close(None).await;
            return Err(e);
        }
        return run_terminal_session(ws_stream).await;
    }

    // Dedicated independent WebSocket channel for low-latency WASAPI audio & automatic host muting
    if req_path == "/audio" {
        if let Err(e) = verify_clipboard_secret_with_gateway(&secret).await {
            let mut ws_stream = ws_stream;
            if let Ok(err_msg) = serde_json::to_string(&AudioServerMsg::Error {
                message: e.clone(),
            }) {
                let _ = ws_stream.send(Message::Text(err_msg.into())).await;
            }
            let _ = ws_stream.close(None).await;
            return Err(e);
        }
        stop_active_audio(&active_audio);
        let audio_stop = Arc::new(AtomicBool::new(false));
        if let Ok(mut guard) = active_audio.lock() {
            *guard = Some(Arc::clone(&audio_stop));
        }
        let res = run_audio_session(ws_stream, &query_map, Arc::clone(&audio_stop)).await;
        if let Ok(mut guard) = active_audio.lock() {
            if guard
                .as_ref()
                .is_some_and(|f| Arc::ptr_eq(f, &audio_stop))
            {
                guard.take();
            }
        }
        return res;
    }
    let controller = query_map
        .get("controller")
        .cloned()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "远程控制端".to_string());

    if let Err(e) = verify_secret_with_gateway(&secret, &controller).await {
        let mut ws_stream = ws_stream;
        if let Ok(text) = serde_json::to_string(&ServerMessage::Error { message: e.clone() }) {
            let _ = ws_stream.send(Message::Text(text.into())).await;
        }
        let _ = ws_stream.close(None).await;
        return Err(e);
    }

    let options = StreamOptions::from_query(&query_map);
    let view_only = options.view_only;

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
        bitrate_kbps: AtomicU32::new(options.bitrate_kbps),
        max_bitrate_kbps: AtomicU32::new(options.max_bitrate_kbps()),
        fps: AtomicU32::new(options.fps),
        max_width: AtomicU32::new(options.max_width),
        max_height: AtomicU32::new(options.max_height),
        prefer_hevc: AtomicBool::new(options.prefer_hevc),
        auto_abr: AtomicBool::new(options.auto_abr),
        user_res_locked: AtomicBool::new(options.user_res_locked()),
        force_idr: AtomicBool::new(true),
        reinit_needed: AtomicBool::new(false),
        abr_reset_needed: AtomicBool::new(false),
    });

    let metrics = Arc::new(SendMetrics::new());
    let capture_rect = Arc::new(SharedCaptureRect::new());
    let session_start = Instant::now();
    let (tx, mut rx) = mpsc::channel::<OutboundMsg>(16);
    let ctrl_out_tx = tx.clone();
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
                OutboundMsg::Text(message) => {
                    let Ok(text) = serde_json::to_string(&message) else {
                        break;
                    };
                    if ws_sink.send(Message::Text(text.into())).await.is_err() {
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

    let mut privacy_curtain: Option<PrivacyCurtainHandle> = None;
    let (priv_state_tx, mut priv_state_rx) = mpsc::unbounded_channel::<PrivacyStateEvent>();
    let input_dispatcher = if view_only {
        None
    } else {
        Some(InputDispatcher::start())
    };

    loop {
        tokio::select! {
            _ = stop_notify.notified() => {
                break;
            }
            Some(ev) = priv_state_rx.recv() => {
                if !ev.active {
                    privacy_curtain = None;
                }
                let _ = ctrl_out_tx.try_send(OutboundMsg::Text(ServerMessage::PrivacyScreenState {
                    active: ev.active,
                    reason: ev.reason.to_string(),
                    message: None,
                }));
            }
            incoming = ws_source.next() => {
                match incoming {
                    Some(Ok(Message::Binary(data))) => {
                        if let Some(ref dispatcher) = input_dispatcher {
                            dispatcher.dispatch(&data, capture_rect.load());
                        }
                    }
                    Some(Ok(Message::Text(txt))) => {
                        if let Ok(cmd) = serde_json::from_str::<ControlCommand>(&txt) {
                            match cmd {
                                ControlCommand::RequestKeyframe => {
                                    cfg.force_idr.store(true, Ordering::SeqCst);
                                }
                                ControlCommand::FallbackH264 => {
                                    if cfg.prefer_hevc.swap(false, Ordering::SeqCst) {
                                        cfg.reinit_needed.store(true, Ordering::SeqCst);
                                    }
                                }
                                ControlCommand::SetPrivacyScreen { enabled } => {
                                    if view_only {
                                        continue;
                                    }
                                    if enabled {
                                        if privacy_curtain.is_none() {
                                            match PrivacyCurtainHandle::start(
                                                Arc::clone(&stop_flag),
                                                priv_state_tx.clone(),
                                            ) {
                                                Ok(handle) => {
                                                    privacy_curtain = Some(handle);
                                                }
                                                Err(err_msg) => {
                                                    let _ = ctrl_out_tx.try_send(OutboundMsg::Text(
                                                        ServerMessage::PrivacyScreenState {
                                                            active: false,
                                                            reason: "error".to_string(),
                                                            message: Some(err_msg),
                                                        },
                                                    ));
                                                }
                                            }
                                        }
                                    } else if let Some(mut handle) = privacy_curtain.take() {
                                        handle.stop();
                                    } else {
                                        let _ = ctrl_out_tx.try_send(OutboundMsg::Text(
                                            ServerMessage::PrivacyScreenState {
                                                active: false,
                                                reason: "remote_off".to_string(),
                                                message: None,
                                            },
                                        ));
                                    }
                                }
                                ControlCommand::Pong { ts_ms } => {
                                    let now_ms = session_start.elapsed().as_millis() as u64;
                                    let rtt = now_ms.saturating_sub(ts_ms).min(9999) as u32;
                                    metrics.live_rtt_ms.store(rtt, Ordering::Relaxed);
                                }
                                ControlCommand::ClientStats { decode_queue, .. } => {
                                    metrics.client_decode_queue.store(decode_queue, Ordering::Relaxed);
                                }
                                ControlCommand::Config(cmd) => {
                                    if let Some(abr) = cmd.auto_abr {
                                        cfg.auto_abr.store(abr, Ordering::SeqCst);
                                    }
                                    if let Some(locked) = cmd.user_res_locked {
                                        cfg.user_res_locked.store(locked, Ordering::SeqCst);
                                    }
                                    if let Some(br) = cmd.bitrate_kbps {
                                        let clamped = clamp_bitrate(br);
                                        cfg.bitrate_kbps.store(clamped, Ordering::SeqCst);
                                        let ceiling = bitrate_ceiling(clamped, cfg.auto_abr.load(Ordering::SeqCst));
                                        cfg.max_bitrate_kbps.store(ceiling, Ordering::SeqCst);
                                        cfg.abr_reset_needed.store(true, Ordering::SeqCst);
                                    }
                                    if let Some(f) = cmd.fps {
                                        let clamped_fps = clamp_fps(f);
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
    stop_active_audio(&active_audio);
    drop(privacy_curtain);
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
    let hello = ServerMessage::Hello(HelloPayload {
        width: enc_w,
        height: enc_h,
        src_width: src_w,
        src_height: src_h,
        fps,
        bitrate_kbps,
        encoder: encoder.encoder_name().to_string(),
        codec: encoder.codec_string().to_string(),
        codec_family: encoder.codec(),
        supports_text_input: true,
    });
    if blocking {
        tx.blocking_send(OutboundMsg::Text(hello)).is_ok()
    } else {
        !matches!(
            tx.try_send(OutboundMsg::Text(hello)),
            Err(mpsc::error::TrySendError::Closed(_))
        )
    }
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
    let _timer_guard = HighResTimerGuard::new();
    let mut capturer = DesktopCapturer::new();
    capture_rect.store(capturer.desktop_rect());
    let (mut src_w, mut src_h) = capturer.dimensions();
    let mut bound_dev_gen = capturer.device_generation();
    let mut max_w = cfg.max_width.load(Ordering::SeqCst);
    let mut max_h = cfg.max_height.load(Ordering::SeqCst);
    let mut fps = cfg.fps.load(Ordering::SeqCst);
    let mut bitrate_kbps = cfg.bitrate_kbps.load(Ordering::SeqCst);
    let mut prefer_hevc = cfg.prefer_hevc.load(Ordering::SeqCst);
    let (mut enc_w, mut enc_h) = resolve_target_dimensions(src_w, src_h, max_w, max_h);

    let mut encoder = match H264Encoder::new_with_device(
        prefer_hevc,
        src_w,
        src_h,
        enc_w,
        enc_h,
        fps,
        bitrate_kbps,
        capturer.d3d11_device(),
    ) {
        Ok(e) => e,
        Err(err) => {
            let err_msg = ServerMessage::Error { message: err };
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

    let initial_auto_downscaled =
        !cfg.user_res_locked.load(Ordering::SeqCst) && enc_w < src_w;
    let mut abr = AbrController::with_downscaled(
        bitrate_kbps,
        cfg.max_bitrate_kbps.load(Ordering::SeqCst),
        initial_auto_downscaled,
    );
    let mut nv12 = Vec::new();
    if !encoder.is_gpu_zero_copy() {
        nv12.reserve((enc_w * enc_h * 3 / 2) as usize);
    }
    let mut frame_index: u64 = 0;

    let mut last_abr_tick = Instant::now();
    let mut last_telemetry_tick = Instant::now();
    let mut skipped_frames_window: u32 = 0;
    let mut encoded_frames_window: u32 = 0;
    let mut encoded_frames_1s: u32 = 0;
    let mut next_frame_deadline = Instant::now();

    while !stop_flag.load(Ordering::SeqCst) {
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

        if cfg.reinit_needed.swap(false, Ordering::SeqCst)
            || capturer.device_generation() != bound_dev_gen
        {
            bound_dev_gen = capturer.device_generation();
            max_w = cfg.max_width.load(Ordering::SeqCst);
            max_h = cfg.max_height.load(Ordering::SeqCst);
            fps = cfg.fps.load(Ordering::SeqCst);
            prefer_hevc = cfg.prefer_hevc.load(Ordering::SeqCst);
            let (nw, nh) = resolve_target_dimensions(src_w, src_h, max_w, max_h);
            enc_w = nw;
            enc_h = nh;
            if let Ok(new_enc) = H264Encoder::new_with_device(
                prefer_hevc,
                src_w,
                src_h,
                enc_w,
                enc_h,
                fps,
                bitrate_kbps,
                capturer.d3d11_device(),
            ) {
                encoder = new_enc;
                if let Ok(mut guard) = encoder_label.lock() {
                    *guard = encoder.encoder_name().to_string();
                }
                if !encoder.is_gpu_zero_copy() {
                    nv12.reserve(((enc_w * enc_h * 3 / 2) as usize).saturating_sub(nv12.capacity()));
                }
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
        let target_frame_dur = Duration::from_micros(1_000_000 / (fps.max(10) as u64));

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
            let telemetry = ServerMessage::Telemetry {
                target_kbps: bitrate_kbps,
                actual_kbps,
                rtt_ms: metrics.live_rtt_ms.load(Ordering::Relaxed),
                codec: encoder.codec(),
                encoder: encoder.encoder_name().to_string(),
                fps: encoded_frames_1s,
            };
            encoded_frames_1s = 0;
            let _ = tx.try_send(OutboundMsg::Text(ServerMessage::Ping { ts_ms }));
            let _ = tx.try_send(OutboundMsg::Text(telemetry));
        }

        // Pre-encode backpressure pacing: skip encoding BEFORE feeding the encoder so the
        // H.264/HEVC P-frame reference chain is never broken on the wire.
        let is_lan_stream = cfg.max_bitrate_kbps.load(Ordering::Relaxed) >= 25_000;
        let max_in_flight = if is_lan_stream { 4 } else { 3 };
        let max_client_q = if is_lan_stream { 5 } else { 4 };
        let force_idr_pending = cfg.force_idr.load(Ordering::SeqCst);
        let in_flight = metrics.in_flight_frames.load(Ordering::Relaxed);
        let client_q = metrics.client_decode_queue.load(Ordering::Relaxed);
        if frame_index >= 3
            && !force_idr_pending
            && (in_flight >= max_in_flight || client_q >= max_client_q)
        {
            skipped_frames_window += 1;
            std::thread::sleep(Duration::from_millis(2));
            continue;
        }

        let captured = match capturer.capture_frame_ex(interval_ms, encoder.is_gpu_zero_copy()) {
            Ok(Some(dims)) => {
                capture_rect.store(capturer.desktop_rect());
                Some(dims)
            }
            Ok(None) => None,
            Err(e) => {
                warn!("capture_frame error: {e}");
                None
            }
        };

        // Re-bind encoder if DXGI recreated the D3D11 device (e.g. UAC/lockscreen/display reset)
        if capturer.device_generation() != bound_dev_gen {
            bound_dev_gen = capturer.device_generation();
            if let Ok(new_enc) = H264Encoder::new_with_device(
                prefer_hevc,
                src_w,
                src_h,
                enc_w,
                enc_h,
                fps,
                bitrate_kbps,
                capturer.d3d11_device(),
            ) {
                encoder = new_enc;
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
                    if let Ok(new_enc) = H264Encoder::new_with_device(
                        prefer_hevc,
                        src_w,
                        src_h,
                        enc_w,
                        enc_h,
                        fps,
                        bitrate_kbps,
                        capturer.d3d11_device(),
                    ) {
                        encoder = new_enc;
                        if !encoder.is_gpu_zero_copy() {
                            nv12.reserve(
                                ((enc_w * enc_h * 3 / 2) as usize).saturating_sub(nv12.capacity()),
                            );
                        }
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
            let force_idr = cfg.force_idr.swap(false, Ordering::SeqCst) || frame_index == 0;
            let ts_us = session_start.elapsed().as_micros() as u64;
            let ts_100ns = (ts_us * 10) as i64;
            let dur_100ns = (10_000_000i64) / (fps.max(10) as i64);

            let encode_result = if encoder.is_gpu_zero_copy() {
                if let Some((gpu_tex, gw, gh)) = capturer.last_gpu_texture() {
                    match encoder.encode_d3d11_bgra(gpu_tex, gw, gh, ts_100ns, dur_100ns, force_idr)
                    {
                        Ok(pkts) => Some(Ok(pkts)),
                        Err(gpu_err) => {
                            warn!("GPU zero-copy encode failed ({gpu_err}); falling back to CPU NV12");
                            encoder.disable_gpu_zero_copy();
                            capturer.ensure_cpu_frame_from_gpu().map(|frame| {
                                bgra_to_nv12_scaled(
                                    frame.bgra,
                                    frame.width,
                                    frame.height,
                                    enc_w,
                                    enc_h,
                                    &mut nv12,
                                );
                                encoder.encode(&nv12, ts_100ns, dur_100ns, true)
                            })
                        }
                    }
                } else {
                    capturer.last_frame().map(|frame| {
                        bgra_to_nv12_scaled(
                            frame.bgra,
                            frame.width,
                            frame.height,
                            enc_w,
                            enc_h,
                            &mut nv12,
                        );
                        encoder.encode(&nv12, ts_100ns, dur_100ns, force_idr)
                    })
                }
            } else {
                capturer.last_frame().map(|frame| {
                    bgra_to_nv12_scaled(
                        frame.bgra,
                        frame.width,
                        frame.height,
                        enc_w,
                        enc_h,
                        &mut nv12,
                    );
                    encoder.encode(&nv12, ts_100ns, dur_100ns, force_idr)
                })
            };

            if let Some(res) = encode_result {
                match res {
                    Ok(pkts) => {
                        let mut channel_closed = false;
                        for pkt in pkts {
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

                            let packet = VideoPacket {
                                is_keyframe: pkt.is_keyframe,
                                width: enc_w as u16,
                                height: enc_h as u16,
                                ts_us,
                                payload: &pkt.data,
                            }
                            .encode();

                            metrics.in_flight_frames.fetch_add(1, Ordering::Relaxed);
                            if tx.blocking_send(OutboundMsg::Binary(packet)).is_err() {
                                metrics.dec_in_flight();
                                channel_closed = true;
                                break;
                            }
                            frame_index += 1;
                            encoded_frames_window += 1;
                            encoded_frames_1s += 1;
                        }
                        if channel_closed {
                            break;
                        }
                    }
                    Err(e) => {
                        warn!("encode frame error: {e}");
                    }
                }
            }

            // Pace strictly to target FPS only after encoding a frame (never sleep extra after idle timeouts).
            let now = Instant::now();
            next_frame_deadline = if next_frame_deadline + target_frame_dur > now {
                next_frame_deadline + target_frame_dur
            } else {
                now + target_frame_dur
            };
            if let Some(remaining) = next_frame_deadline.checked_duration_since(Instant::now()) {
                if remaining > Duration::from_millis(1) {
                    std::thread::sleep(remaining - Duration::from_millis(1));
                }
            }
        } else {
            next_frame_deadline = Instant::now();
        }
    }
}
