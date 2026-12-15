use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;
use tracing::{debug, info, warn};

use crate::image_codec::png_to_dib;
use crate::{
    collect_files_for_paths, decode_file_chunk_binary, decode_image_binary,
    encode_file_chunk_binary, encode_image_binary, prune_old_staging_dirs, sanitize_rel_path,
    ClipFileEntry, ClipWireMessage, ClipboardUiEvent, CollectedFileBatch, LocalClipboardItem,
    AUTO_PULL_FILE_LIMIT_BYTES, AUTO_PULL_MAX_FILES, FILE_CHUNK_BYTES, MAX_IMAGE_PNG_BYTES,
    MAX_TEXT_BYTES,
};

#[cfg(windows)]
use crate::win32::{
    read_clipboard_snapshot, spawn_clipboard_watcher, write_files_to_clipboard,
    write_image_to_clipboard, write_text_to_clipboard, EchoSuppressor,
};

#[derive(Debug, Clone)]
pub struct ClipboardSyncConfig {
    pub role: String,
    pub machine_id: String,
    pub staging_root: PathBuf,
    pub initial_enabled: bool,
}

#[derive(Debug, Clone)]
pub enum ClipboardCommand {
    SetEnabled(bool),
    AcceptOffer(String),
    DismissOffer(String),
    Stop,
}

struct PendingImage {
    hash: String,
    width: u32,
    height: u32,
}

struct RemoteOffer {
    id: String,
    hash: String,
    total_bytes: u64,
    file_count: usize,
    top_level: Vec<String>,
    entries: Vec<ClipFileEntry>,
}

struct InboundFileTransfer {
    id: String,
    hash: String,
    dest_dir: PathBuf,
    top_level: Vec<String>,
    entries: Vec<ClipFileEntry>,
    total_bytes: u64,
    file_count: usize,
    received_bytes: u64,
    last_progress_emit: Instant,
    open_file: Option<(u32, tokio::fs::File)>,
}

enum OutboundFrame {
    Text(String),
    Binary(Vec<u8>),
}

fn format_bytes_label(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

fn emit_ui(tx: &Option<mpsc::UnboundedSender<ClipboardUiEvent>>, ev: ClipboardUiEvent) {
    if let Some(ref s) = tx {
        let _ = s.send(ev);
    }
}

/// Runs the full bidirectional shared-clipboard engine (text + PNG-compressed images + files/folders)
/// over an already-connected WebSocket stream. Identical engine powers both Host and Controller.
#[cfg(windows)]
pub async fn run_clipboard_sync<S>(
    ws: WebSocketStream<S>,
    cfg: ClipboardSyncConfig,
    ui_tx: Option<mpsc::UnboundedSender<ClipboardUiEvent>>,
    mut cmd_rx: mpsc::UnboundedReceiver<ClipboardCommand>,
) -> Result<(), String>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let incoming_root = cfg.staging_root.join("incoming");
    let _ = tokio::fs::create_dir_all(&incoming_root).await;
    prune_old_staging_dirs(&incoming_root, 3);

    let suppress = Arc::new(EchoSuppressor::new());
    let (_watcher_handle, mut seq_rx) = spawn_clipboard_watcher(Arc::clone(&suppress))?;

    let (mut ws_sink, mut ws_stream) = ws.split();
    let (out_tx, mut out_rx) = mpsc::channel::<OutboundFrame>(24);

    // Writer task drains outbound frames with backpressure (bounded 24 frames ≈ 6 MB max RAM)
    let writer_handle = tokio::spawn(async move {
        while let Some(frame) = out_rx.recv().await {
            let msg = match frame {
                OutboundFrame::Text(t) => Message::Text(t.into()),
                OutboundFrame::Binary(b) => Message::Binary(b.into()),
            };
            if ws_sink.send(msg).await.is_err() {
                break;
            }
        }
        let _ = ws_sink.close().await;
    });

    // Send Hello with our unique machine_id to detect localhost self-loopback
    let hello = serde_json::to_string(&ClipWireMessage::Hello {
        machine_id: cfg.machine_id.clone(),
        role: cfg.role.clone(),
    })
    .unwrap();
    let _ = out_tx.send(OutboundFrame::Text(hello)).await;

    let mut enabled = cfg.initial_enabled;
    let mut same_machine = false;
    let mut pending_images: HashMap<String, PendingImage> = HashMap::new();
    let mut remote_offers: HashMap<String, RemoteOffer> = HashMap::new();
    let mut inbound_transfers: HashMap<String, InboundFileTransfer> = HashMap::new();
    let mut local_batches: HashMap<String, CollectedFileBatch> = HashMap::new();
    let mut local_batch_order: VecDeque<String> = VecDeque::new();
    let mut last_sent_hash: Option<String> = None;

    // Debounce local clipboard changes by 45ms so multi-format apps (Chrome/WeChat/Excel) finish writing
    let (debounced_tx, mut debounced_rx) = mpsc::unbounded_channel::<LocalClipboardItem>();
    let debounce_staging = cfg.staging_root.clone();
    let debounce_suppress = Arc::clone(&suppress);
    let debounce_handle = tokio::spawn(async move {
        while let Some(mut latest_seq) = seq_rx.recv().await {
            tokio::time::sleep(Duration::from_millis(45)).await;
            while let Ok(s) = seq_rx.try_recv() {
                latest_seq = s;
            }
            if debounce_suppress.should_ignore_seq(latest_seq) {
                continue;
            }
            let st_root = debounce_staging.clone();
            let read_res =
                tokio::task::spawn_blocking(move || read_clipboard_snapshot(&st_root)).await;
            match read_res {
                Ok(Ok(Some(item))) => {
                    let hash = match &item {
                        LocalClipboardItem::Text { hash, .. }
                        | LocalClipboardItem::ImagePng { hash, .. }
                        | LocalClipboardItem::Files { hash, .. } => hash.as_str(),
                    };
                    if debounce_suppress.should_ignore_hash(hash) {
                        continue;
                    }
                    let _ = debounced_tx.send(item);
                }
                Ok(Ok(None)) => {}
                Ok(Err(e)) => debug!("clipboard snapshot skipped: {e}"),
                Err(e) => warn!("clipboard snapshot join error: {e}"),
            }
        }
    });

    info!(
        "Clipboard sync active (role={}, staging={})",
        cfg.role,
        cfg.staging_root.display()
    );

    let mut keepalive = tokio::time::interval(Duration::from_secs(25));
    keepalive.tick().await;

    loop {
        tokio::select! {
            _ = keepalive.tick() => {
                // Keepalive ping keeps NAT/EasyTier TCP alive even when clipboard is idle
                if out_tx.is_closed() {
                    break;
                }
            }
            Some(cmd) = cmd_rx.recv() => {
                match cmd {
                    ClipboardCommand::Stop => break,
                    ClipboardCommand::SetEnabled(v) => {
                        enabled = v;
                        info!("Clipboard sync toggled: enabled={enabled}");
                    }
                    ClipboardCommand::DismissOffer(id) => {
                        remote_offers.remove(&id);
                        local_batches.remove(&id);
                    }
                    ClipboardCommand::AcceptOffer(id) => {
                        if let Some(offer) = remote_offers.remove(&id) {
                            // User clicked "Receive to local clipboard" for a >50 MB inbound offer
                            if let Ok(xfer) = begin_inbound_transfer(&incoming_root, offer).await {
                                let pull = serde_json::to_string(&ClipWireMessage::FilesPull {
                                    id: xfer.id.clone(),
                                }).unwrap();
                                inbound_transfers.insert(xfer.id.clone(), xfer);
                                let _ = out_tx.send(OutboundFrame::Text(pull)).await;
                            }
                        } else if let Some(batch) = local_batches.get(&id) {
                            // User clicked "Send to remote clipboard" for a >50 MB local file copy
                            let offer_msg = ClipWireMessage::FilesOffer {
                                id: id.clone(),
                                hash: batch.hash.clone(),
                                total_bytes: batch.total_bytes,
                                file_count: batch.file_count,
                                top_level: batch.top_level.clone(),
                                entries: batch.entries.clone(),
                                auto_accept: true,
                            };
                            if let Ok(json) = serde_json::to_string(&offer_msg) {
                                let _ = out_tx.send(OutboundFrame::Text(json)).await;
                            }
                        }
                    }
                }
            }
            Some(local_item) = debounced_rx.recv() => {
                if !enabled || same_machine {
                    continue;
                }
                match local_item {
                    LocalClipboardItem::Text { hash, text } => {
                        if last_sent_hash.as_deref() == Some(hash.as_str()) {
                            continue;
                        }
                        last_sent_hash = Some(hash.clone());
                        let bytes_len = text.len() as u64;
                        let msg = ClipWireMessage::Text { hash, text };
                        if let Ok(json) = serde_json::to_string(&msg) {
                            let _ = out_tx.send(OutboundFrame::Text(json)).await;
                            emit_ui(&ui_tx, ClipboardUiEvent {
                                kind: "synced_text".to_string(),
                                direction: "outbound".to_string(),
                                offer_id: None,
                                file_count: 0,
                                total_bytes: bytes_len,
                                transferred_bytes: bytes_len,
                                label: format_bytes_label(bytes_len),
                            });
                        }
                    }
                    LocalClipboardItem::ImagePng { hash, png_bytes, width, height } => {
                        if last_sent_hash.as_deref() == Some(hash.as_str()) {
                            continue;
                        }
                        last_sent_hash = Some(hash.clone());
                        let id = uuid::Uuid::new_v4().to_string();
                        let sz = png_bytes.len();
                        let meta = ClipWireMessage::ImageMeta {
                            id: id.clone(),
                            hash,
                            width,
                            height,
                            size: sz,
                        };
                        if let Ok(json) = serde_json::to_string(&meta) {
                            let bin = encode_image_binary(&id, &png_bytes);
                            let _ = out_tx.send(OutboundFrame::Text(json)).await;
                            let _ = out_tx.send(OutboundFrame::Binary(bin)).await;
                            emit_ui(&ui_tx, ClipboardUiEvent {
                                kind: "synced_image".to_string(),
                                direction: "outbound".to_string(),
                                offer_id: None,
                                file_count: 0,
                                total_bytes: sz as u64,
                                transferred_bytes: sz as u64,
                                label: format!("{width}×{height} ({})", format_bytes_label(sz as u64)),
                            });
                        }
                    }
                    LocalClipboardItem::Files { paths, .. } => {
                        let collect_res = tokio::task::spawn_blocking(move || collect_files_for_paths(&paths)).await;
                        let batch = match collect_res {
                            Ok(Ok(b)) => b,
                            Ok(Err(e)) => {
                                warn!("clipboard file collect skipped: {e}");
                                continue;
                            }
                            Err(_) => continue,
                        };
                        if last_sent_hash.as_deref() == Some(batch.hash.as_str())
                            || suppress.should_ignore_hash(&batch.hash)
                        {
                            continue;
                        }
                        last_sent_hash = Some(batch.hash.clone());

                        let id = uuid::Uuid::new_v4().to_string();
                        let is_small = batch.total_bytes <= AUTO_PULL_FILE_LIMIT_BYTES
                            && batch.entries.len() <= AUTO_PULL_MAX_FILES;

                        let offer_msg = ClipWireMessage::FilesOffer {
                            id: id.clone(),
                            hash: batch.hash.clone(),
                            total_bytes: batch.total_bytes,
                            file_count: batch.file_count,
                            top_level: batch.top_level.clone(),
                            entries: batch.entries.clone(),
                            auto_accept: is_small,
                        };
                        let label = batch.top_level.first().cloned().unwrap_or_default();
                        let total_bytes = batch.total_bytes;
                        let file_count = batch.file_count;

                        local_batches.insert(id.clone(), batch);
                        local_batch_order.push_back(id.clone());
                        while local_batch_order.len() > 3 {
                            if let Some(old_id) = local_batch_order.pop_front() {
                                local_batches.remove(&old_id);
                            }
                        }

                        if is_small {
                            if let Ok(json) = serde_json::to_string(&offer_msg) {
                                let _ = out_tx.send(OutboundFrame::Text(json)).await;
                            }
                        } else {
                            // Large batch (>50 MB): do NOT auto-saturate WAN; prompt controller UI
                            if cfg.role == "controller" {
                                emit_ui(&ui_tx, ClipboardUiEvent {
                                    kind: "offer_pending".to_string(),
                                    direction: "outbound".to_string(),
                                    offer_id: Some(id),
                                    file_count,
                                    total_bytes,
                                    transferred_bytes: 0,
                                    label,
                                });
                            } else {
                                // Host sends lightweight metadata offer (auto_accept=false) so controller can display Receive button
                                if let Ok(json) = serde_json::to_string(&offer_msg) {
                                    let _ = out_tx.send(OutboundFrame::Text(json)).await;
                                }
                            }
                        }
                    }
                }
            }
            incoming = ws_stream.next() => {
                let msg = match incoming {
                    Some(Ok(m)) => m,
                    Some(Err(e)) => {
                        debug!("clipboard ws ended with error: {e}");
                        break;
                    }
                    None => break,
                };
                match msg {
                    Message::Close(_) => break,
                    Message::Text(text) => {
                        let Ok(wire) = serde_json::from_str::<ClipWireMessage>(text.as_ref()) else {
                            continue;
                        };
                        match wire {
                            ClipWireMessage::Hello { machine_id, .. } => {
                                if machine_id == cfg.machine_id {
                                    same_machine = true;
                                    info!("Clipboard peer is same machine ({machine_id}); skipping loopback sync");
                                    emit_ui(&ui_tx, ClipboardUiEvent {
                                        kind: "loopback_skipped".to_string(),
                                        direction: "system".to_string(),
                                        offer_id: None,
                                        file_count: 0,
                                        total_bytes: 0,
                                        transferred_bytes: 0,
                                        label: String::new(),
                                    });
                                }
                            }
                            ClipWireMessage::Text { hash, text } => {
                                if !enabled || same_machine || text.len() > MAX_TEXT_BYTES {
                                    continue;
                                }
                                let len = text.len() as u64;
                                let h_clone = hash.clone();
                                let sup = Arc::clone(&suppress);
                                let res = tokio::task::spawn_blocking(move || {
                                    let seq = write_text_to_clipboard(&text)?;
                                    sup.record_local_write(seq, h_clone);
                                    Ok::<(), String>(())
                                }).await;
                                if let Ok(Ok(())) = res {
                                    last_sent_hash = Some(hash);
                                    emit_ui(&ui_tx, ClipboardUiEvent {
                                        kind: "synced_text".to_string(),
                                        direction: "inbound".to_string(),
                                        offer_id: None,
                                        file_count: 0,
                                        total_bytes: len,
                                        transferred_bytes: len,
                                        label: format_bytes_label(len),
                                    });
                                }
                            }
                            ClipWireMessage::ImageMeta { id, hash, width, height, size } => {
                                if !enabled || same_machine || size > MAX_IMAGE_PNG_BYTES {
                                    continue;
                                }
                                if pending_images.len() > 8 {
                                    pending_images.clear();
                                }
                                pending_images.insert(id, PendingImage { hash, width, height });
                            }
                            ClipWireMessage::FilesOffer {
                                id,
                                hash,
                                total_bytes,
                                file_count,
                                top_level,
                                entries,
                                auto_accept,
                            } => {
                                if !enabled || same_machine {
                                    continue;
                                }
                                let should_auto_pull = auto_accept
                                    || (total_bytes <= AUTO_PULL_FILE_LIMIT_BYTES
                                        && entries.len() <= AUTO_PULL_MAX_FILES);

                                let label = top_level.first().cloned().unwrap_or_default();
                                let offer = RemoteOffer {
                                    id: id.clone(),
                                    hash,
                                    total_bytes,
                                    file_count,
                                    top_level,
                                    entries,
                                };

                                if should_auto_pull {
                                    match begin_inbound_transfer(&incoming_root, offer).await {
                                        Ok(xfer) => {
                                            let pull = serde_json::to_string(&ClipWireMessage::FilesPull {
                                                id: xfer.id.clone(),
                                            }).unwrap();
                                            inbound_transfers.insert(xfer.id.clone(), xfer);
                                            let _ = out_tx.send(OutboundFrame::Text(pull)).await;
                                        }
                                        Err(e) => {
                                            warn!("begin inbound transfer failed: {e}");
                                        }
                                    }
                                } else {
                                    remote_offers.insert(id.clone(), offer);
                                    emit_ui(&ui_tx, ClipboardUiEvent {
                                        kind: "offer_pending".to_string(),
                                        direction: "inbound".to_string(),
                                        offer_id: Some(id),
                                        file_count,
                                        total_bytes,
                                        transferred_bytes: 0,
                                        label,
                                    });
                                }
                            }
                            ClipWireMessage::FilesPull { id } => {
                                if !enabled || same_machine {
                                    continue;
                                }
                                if let Some(batch) = local_batches.get(&id).cloned() {
                                    let tx_stream = out_tx.clone();
                                    let ui_stream = ui_tx.clone();
                                    tokio::spawn(async move {
                                        stream_outbound_batch(id, batch, tx_stream, ui_stream).await;
                                    });
                                } else {
                                    let err = serde_json::to_string(&ClipWireMessage::FilesError {
                                        id,
                                        message: "clipboard file batch expired".to_string(),
                                    }).unwrap();
                                    let _ = out_tx.send(OutboundFrame::Text(err)).await;
                                }
                            }
                            ClipWireMessage::FilesComplete { id } => {
                                if let Some(mut xfer) = inbound_transfers.remove(&id) {
                                    // Flush & close the last active file handle before exposing via CF_HDROP
                                    if let Some((_, mut f)) = xfer.open_file.take() {
                                        let _ = f.flush().await;
                                        drop(f);
                                    }
                                    let staged_top: Vec<PathBuf> = xfer
                                        .top_level
                                        .iter()
                                        .filter_map(|name| sanitize_rel_path(name).ok().map(|p| xfer.dest_dir.join(p)))
                                        .filter(|p| p.exists())
                                        .collect();
                                    if !staged_top.is_empty() {
                                        let sup = Arc::clone(&suppress);
                                        let h = xfer.hash.clone();
                                        let res = tokio::task::spawn_blocking(move || {
                                            let seq = write_files_to_clipboard(&staged_top)?;
                                            sup.record_local_write(seq, h);
                                            Ok::<(), String>(())
                                        }).await;
                                        if let Ok(Ok(())) = res {
                                            last_sent_hash = Some(xfer.hash);
                                            let ack = serde_json::to_string(&ClipWireMessage::FilesApplied {
                                                id: xfer.id.clone(),
                                                file_count: xfer.file_count,
                                                total_bytes: xfer.total_bytes,
                                            }).unwrap();
                                            let _ = out_tx.send(OutboundFrame::Text(ack)).await;
                                            let label = xfer.top_level.first().cloned().unwrap_or_default();
                                            emit_ui(&ui_tx, ClipboardUiEvent {
                                                kind: "synced_files".to_string(),
                                                direction: "inbound".to_string(),
                                                offer_id: Some(xfer.id),
                                                file_count: xfer.file_count,
                                                total_bytes: xfer.total_bytes,
                                                transferred_bytes: xfer.total_bytes,
                                                label,
                                            });
                                        }
                                    }
                                    prune_old_staging_dirs(&incoming_root, 3);
                                }
                            }
                            ClipWireMessage::FilesApplied { id, file_count, total_bytes } => {
                                let label = local_batches
                                    .get(&id)
                                    .and_then(|b| b.top_level.first().cloned())
                                    .unwrap_or_default();
                                emit_ui(&ui_tx, ClipboardUiEvent {
                                    kind: "synced_files".to_string(),
                                    direction: "outbound".to_string(),
                                    offer_id: Some(id),
                                    file_count,
                                    total_bytes,
                                    transferred_bytes: total_bytes,
                                    label,
                                });
                            }
                            ClipWireMessage::FilesError { id, message } => {
                                inbound_transfers.remove(&id);
                                emit_ui(&ui_tx, ClipboardUiEvent {
                                    kind: "error".to_string(),
                                    direction: "system".to_string(),
                                    offer_id: Some(id),
                                    file_count: 0,
                                    total_bytes: 0,
                                    transferred_bytes: 0,
                                    label: message,
                                });
                            }
                        }
                    }
                    Message::Binary(bin) => {
                        if !enabled || same_machine {
                            continue;
                        }
                        if let Some((id, png_slice)) = decode_image_binary(&bin) {
                            if let Some(meta) = pending_images.remove(&id) {
                                let png_vec = png_slice.to_vec();
                                let sz = png_vec.len() as u64;
                                let sup = Arc::clone(&suppress);
                                let h = meta.hash.clone();
                                let res = tokio::task::spawn_blocking(move || {
                                    let (dib, _, _) = png_to_dib(&png_vec)?;
                                    let seq = write_image_to_clipboard(&png_vec, &dib)?;
                                    sup.record_local_write(seq, h);
                                    Ok::<(), String>(())
                                }).await;
                                if let Ok(Ok(())) = res {
                                    last_sent_hash = Some(meta.hash);
                                    emit_ui(&ui_tx, ClipboardUiEvent {
                                        kind: "synced_image".to_string(),
                                        direction: "inbound".to_string(),
                                        offer_id: None,
                                        file_count: 0,
                                        total_bytes: sz,
                                        transferred_bytes: sz,
                                        label: format!("{}×{} ({})", meta.width, meta.height, format_bytes_label(sz)),
                                    });
                                }
                            }
                        } else if let Some((id, entry_idx, offset, chunk)) = decode_file_chunk_binary(&bin) {
                            if let Some(xfer) = inbound_transfers.get_mut(&id) {
                                if let Some(entry) = xfer.entries.get(entry_idx as usize) {
                                    if !entry.is_dir {
                                        let need_open = xfer
                                            .open_file
                                            .as_ref()
                                            .map(|(cur, _)| *cur != entry_idx)
                                            .unwrap_or(true);
                                        if need_open {
                                            if let Some((_, mut prev)) = xfer.open_file.take() {
                                                let _ = prev.flush().await;
                                            }
                                            if let Ok(rel) = sanitize_rel_path(&entry.rel_path) {
                                                let dest_file = xfer.dest_dir.join(rel);
                                                if let Some(parent) = dest_file.parent() {
                                                    let _ = tokio::fs::create_dir_all(parent).await;
                                                }
                                                if let Ok(f) = tokio::fs::OpenOptions::new()
                                                    .create(true)
                                                    .write(true)
                                                    .open(&dest_file)
                                                    .await
                                                {
                                                    xfer.open_file = Some((entry_idx, f));
                                                }
                                            }
                                        }
                                        if let Some((_, ref mut f)) = xfer.open_file {
                                            if f.seek(std::io::SeekFrom::Start(offset)).await.is_ok()
                                                && f.write_all(chunk).await.is_ok()
                                            {
                                                xfer.received_bytes = xfer.received_bytes.saturating_add(chunk.len() as u64);
                                                if xfer.total_bytes > 512 * 1024
                                                    && xfer.last_progress_emit.elapsed() >= Duration::from_millis(180)
                                                {
                                                    xfer.last_progress_emit = Instant::now();
                                                    let label = xfer.top_level.first().cloned().unwrap_or_default();
                                                    emit_ui(&ui_tx, ClipboardUiEvent {
                                                        kind: "progress".to_string(),
                                                        direction: "inbound".to_string(),
                                                        offer_id: Some(xfer.id.clone()),
                                                        file_count: xfer.file_count,
                                                        total_bytes: xfer.total_bytes,
                                                        transferred_bytes: xfer.received_bytes.min(xfer.total_bytes),
                                                        label,
                                                    });
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    debounce_handle.abort();
    writer_handle.abort();
    info!("Clipboard sync session ended (role={})", cfg.role);
    Ok(())
}

async fn begin_inbound_transfer(
    incoming_root: &PathBuf,
    offer: RemoteOffer,
) -> Result<InboundFileTransfer, String> {
    let safe_id: String = offer
        .id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(40)
        .collect();
    let dest_dir = incoming_root.join(if safe_id.is_empty() {
        uuid::Uuid::new_v4().to_string()
    } else {
        safe_id
    });
    tokio::fs::create_dir_all(&dest_dir)
        .await
        .map_err(|e| format!("failed to create staging dir: {e}"))?;

    // Pre-create all directories and zero-byte files so empty folders & 0-byte files are preserved!
    for entry in &offer.entries {
        let rel = sanitize_rel_path(&entry.rel_path)?;
        let full = dest_dir.join(rel);
        if entry.is_dir {
            tokio::fs::create_dir_all(&full)
                .await
                .map_err(|e| format!("create_dir_all failed: {e}"))?;
        } else {
            if let Some(p) = full.parent() {
                tokio::fs::create_dir_all(p)
                    .await
                    .map_err(|e| format!("create parent dir failed: {e}"))?;
            }
            if entry.size == 0 {
                let _ = tokio::fs::File::create(&full).await;
            }
        }
    }

    Ok(InboundFileTransfer {
        id: offer.id,
        hash: offer.hash,
        dest_dir,
        top_level: offer.top_level,
        entries: offer.entries,
        total_bytes: offer.total_bytes,
        file_count: offer.file_count,
        received_bytes: 0,
        last_progress_emit: Instant::now() - Duration::from_secs(1),
        open_file: None,
    })
}

async fn stream_outbound_batch(
    id: String,
    batch: CollectedFileBatch,
    out_tx: mpsc::Sender<OutboundFrame>,
    ui_tx: Option<mpsc::UnboundedSender<ClipboardUiEvent>>,
) {
    let mut buf = vec![0u8; FILE_CHUNK_BYTES];
    let mut sent_total: u64 = 0;
    let mut last_emit = Instant::now() - Duration::from_secs(1);
    let label = batch.top_level.first().cloned().unwrap_or_default();

    for (idx, (entry, src_path)) in batch
        .entries
        .iter()
        .zip(batch.source_paths.iter())
        .enumerate()
    {
        if entry.is_dir || entry.size == 0 {
            continue;
        }
        let mut file = match tokio::fs::File::open(src_path).await {
            Ok(f) => f,
            Err(e) => {
                let err_msg = serde_json::to_string(&ClipWireMessage::FilesError {
                    id: id.clone(),
                    message: format!("failed to read {}: {e}", entry.rel_path),
                })
                .unwrap();
                let _ = out_tx.send(OutboundFrame::Text(err_msg)).await;
                return;
            }
        };
        let mut offset: u64 = 0;
        loop {
            let n = match file.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) => {
                    let err_msg = serde_json::to_string(&ClipWireMessage::FilesError {
                        id: id.clone(),
                        message: format!("read error on {}: {e}", entry.rel_path),
                    })
                    .unwrap();
                    let _ = out_tx.send(OutboundFrame::Text(err_msg)).await;
                    return;
                }
            };
            let frame = encode_file_chunk_binary(&id, idx as u32, offset, &buf[..n]);
            if out_tx.send(OutboundFrame::Binary(frame)).await.is_err() {
                return;
            }
            offset += n as u64;
            sent_total += n as u64;
            if batch.total_bytes > 512 * 1024 && last_emit.elapsed() >= Duration::from_millis(180) {
                last_emit = Instant::now();
                emit_ui(
                    &ui_tx,
                    ClipboardUiEvent {
                        kind: "progress".to_string(),
                        direction: "outbound".to_string(),
                        offer_id: Some(id.clone()),
                        file_count: batch.file_count,
                        total_bytes: batch.total_bytes,
                        transferred_bytes: sent_total.min(batch.total_bytes),
                        label: label.clone(),
                    },
                );
            }
        }
    }

    let complete = serde_json::to_string(&ClipWireMessage::FilesComplete { id }).unwrap();
    let _ = out_tx.send(OutboundFrame::Text(complete)).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[tokio::test]
    async fn streams_nested_multi_file_batch_byte_exact_and_measures_speed() {
        let base = std::env::temp_dir().join(format!("steeddesk_clip_e2e_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let src_dir = base.join("src_folder");
        let incoming_root = base.join("incoming");
        std::fs::create_dir_all(src_dir.join("nested")).unwrap();
        std::fs::create_dir_all(&incoming_root).unwrap();

        // Create a 4 MB binary file + nested text file + empty subfolder
        let big_data: Vec<u8> = (0..(4 * 1024 * 1024))
            .map(|i| ((i * 31 + 17) & 0xFF) as u8)
            .collect();
        let big_sha = hex::encode(Sha256::digest(&big_data));
        std::fs::write(src_dir.join("payload.bin"), &big_data).unwrap();
        std::fs::write(src_dir.join("nested").join("hello.txt"), "跨屏粘贴板测试成功!").unwrap();
        std::fs::create_dir_all(src_dir.join("empty_sub")).unwrap();

        let batch = collect_files_for_paths(&[src_dir.clone()]).expect("collect");
        assert_eq!(batch.file_count, 2);
        assert_eq!(batch.total_bytes, (big_data.len() + "跨屏粘贴板测试成功!".len()) as u64);

        let offer = RemoteOffer {
            id: "xfer-e2e-1".to_string(),
            hash: batch.hash.clone(),
            total_bytes: batch.total_bytes,
            file_count: batch.file_count,
            top_level: batch.top_level.clone(),
            entries: batch.entries.clone(),
        };

        let t0 = Instant::now();
        let mut xfer = begin_inbound_transfer(&incoming_root, offer)
            .await
            .expect("begin inbound");
        let (out_tx, mut out_rx) = mpsc::channel::<OutboundFrame>(24);
        let producer = tokio::spawn(stream_outbound_batch(
            "xfer-e2e-1".to_string(),
            batch,
            out_tx,
            None,
        ));

        let mut completed = false;
        while let Some(frame) = out_rx.recv().await {
            match frame {
                OutboundFrame::Binary(bin) => {
                    let (id, entry_idx, offset, chunk) =
                        decode_file_chunk_binary(&bin).expect("chunk decode");
                    assert_eq!(id, "xfer-e2e-1");
                    let entry = &xfer.entries[entry_idx as usize];
                    let need_open = xfer
                        .open_file
                        .as_ref()
                        .map(|(cur, _)| *cur != entry_idx)
                        .unwrap_or(true);
                    if need_open {
                        if let Some((_, mut prev)) = xfer.open_file.take() {
                            prev.flush().await.unwrap();
                        }
                        let rel = sanitize_rel_path(&entry.rel_path).unwrap();
                        let dest = xfer.dest_dir.join(rel);
                        let f = tokio::fs::OpenOptions::new()
                            .create(true)
                            .write(true)
                            .open(&dest)
                            .await
                            .unwrap();
                        xfer.open_file = Some((entry_idx, f));
                    }
                    let (_, ref mut f) = xfer.open_file.as_mut().unwrap();
                    f.seek(std::io::SeekFrom::Start(offset)).await.unwrap();
                    f.write_all(chunk).await.unwrap();
                    xfer.received_bytes += chunk.len() as u64;
                }
                OutboundFrame::Text(t) => {
                    let msg: ClipWireMessage = serde_json::from_str(&t).unwrap();
                    if matches!(msg, ClipWireMessage::FilesComplete { .. }) {
                        if let Some((_, mut f)) = xfer.open_file.take() {
                            f.flush().await.unwrap();
                        }
                        completed = true;
                        break;
                    }
                }
            }
        }
        producer.await.unwrap();
        assert!(completed);
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;

        let out_big = std::fs::read(xfer.dest_dir.join("src_folder").join("payload.bin")).unwrap();
        assert_eq!(hex::encode(Sha256::digest(&out_big)), big_sha);
        let out_txt =
            std::fs::read_to_string(xfer.dest_dir.join("src_folder").join("nested").join("hello.txt"))
                .unwrap();
        assert_eq!(out_txt, "跨屏粘贴板测试成功!");
        assert!(xfer.dest_dir.join("src_folder").join("empty_sub").is_dir());

        eprintln!(
            "E2E 4 MB nested folder chunked transfer verified byte-exact in {:.1} ms ({:.1} MB/s)",
            elapsed_ms,
            4.0 / (elapsed_ms / 1000.0).max(0.001)
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}

