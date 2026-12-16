use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use freedesk_core::protocol::audio::{
    encode_ima_adpcm_stereo, AudioClientMsg, AudioCodec, AudioPacket, AudioServerMsg,
};
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;
use tracing::{info, warn};
use windows::core::{implement, IUnknown, Interface, Result as WinResult, PROPVARIANT};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    eConsole, eRender, ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
    IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Impl,
    IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, AUDIOCLIENT_ACTIVATION_PARAMS,
    AUDIOCLIENT_ACTIVATION_PARAMS_0, AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
    AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS, PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
    VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVE_FORMAT_PCM,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, BLOB, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentProcessId, SetEvent, WaitForSingleObject,
};
use windows::Win32::System::Variant::VT_BLOB;

const TARGET_SAMPLE_RATE: u32 = 48_000;
const TARGET_CHANNELS: u16 = 2;
/// 10 ms per packet @ 48 kHz = 480 stereo frames (960 i16 samples = 1920 bytes PCM16, 487 bytes ADPCM).
const PACKET_FRAMES: usize = 480;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 0x0003;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

#[repr(C)]
struct RawBlobPropVariant {
    vt: u16,
    reserved1: u16,
    reserved2: u16,
    reserved3: u16,
    blob: BLOB,
}

const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: windows::core::GUID =
    windows::core::GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
const KSDATAFORMAT_SUBTYPE_PCM: windows::core::GUID =
    windows::core::GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);

enum AudioOutbound {
    Text(AudioServerMsg),
    Binary(Vec<u8>),
}

/// RAII guard that mutes the host's default playback endpoint while a remote audio session is
/// active and unconditionally restores the original mute state when dropped.
struct HostMuteGuard {
    endpoint_vol: Option<IAudioEndpointVolume>,
    original_muted: bool,
    currently_muted: bool,
}

impl HostMuteGuard {
    fn new(initial_mute: bool) -> Self {
        let mut guard = Self {
            endpoint_vol: None,
            original_muted: false,
            currently_muted: false,
        };
        unsafe {
            let enumerator: Result<IMMDeviceEnumerator, _> =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL);
            if let Ok(enumerator) = enumerator {
                if let Ok(device) = enumerator.GetDefaultAudioEndpoint(eRender, eConsole) {
                    if let Ok(ep_vol) = device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                        let orig = ep_vol
                            .GetMute()
                            .map(|b| b.as_bool())
                            .unwrap_or(false);
                        guard.original_muted = orig;
                        guard.currently_muted = orig;
                        guard.endpoint_vol = Some(ep_vol);
                        if initial_mute {
                            guard.set_muted(true);
                        }
                    }
                }
            }
        }
        guard
    }

    fn set_muted(&mut self, muted: bool) -> bool {
        if let Some(ref ep_vol) = self.endpoint_vol {
            unsafe {
                if ep_vol.SetMute(muted, std::ptr::null()).is_ok() {
                    self.currently_muted = muted;
                    return true;
                }
            }
        }
        false
    }

    fn is_muted(&self) -> bool {
        self.currently_muted
    }
}

impl Drop for HostMuteGuard {
    fn drop(&mut self) {
        if let Some(ref ep_vol) = self.endpoint_vol {
            unsafe {
                let _ = ep_vol.SetMute(self.original_muted, std::ptr::null());
            }
        }
    }
}

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct ActivationHandler {
    event: HANDLE,
}

// HANDLE is only signaled via SetEvent from the WASAPI activation callback thread.
unsafe impl Send for ActivationHandler {}
unsafe impl Sync for ActivationHandler {}

impl IActivateAudioInterfaceCompletionHandler_Impl for ActivationHandler_Impl {
    fn ActivateCompleted(
        &self,
        _activateoperation: Option<&IActivateAudioInterfaceAsyncOperation>,
    ) -> WinResult<()> {
        unsafe {
            let _ = SetEvent(self.event);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
struct SourcePcmFormat {
    sample_rate: u32,
    channels: u16,
    bits_per_sample: u16,
    is_float: bool,
}

enum CaptureBackend {
    ProcessLoopback {
        audio_client: IAudioClient,
        capture_client: IAudioCaptureClient,
        event: HANDLE,
        fmt: SourcePcmFormat,
    },
    EndpointLoopback {
        audio_client: IAudioClient,
        capture_client: IAudioCaptureClient,
        event: HANDLE,
        fmt: SourcePcmFormat,
    },
}

impl CaptureBackend {
    fn mode_name(&self) -> &'static str {
        match self {
            Self::ProcessLoopback { .. } => "process_loopback",
            Self::EndpointLoopback { .. } => "endpoint_loopback",
        }
    }

    fn parts(&self) -> (&IAudioClient, &IAudioCaptureClient, HANDLE, SourcePcmFormat) {
        match self {
            Self::ProcessLoopback {
                audio_client,
                capture_client,
                event,
                fmt,
            }
            | Self::EndpointLoopback {
                audio_client,
                capture_client,
                event,
                fmt,
            } => (audio_client, capture_client, *event, *fmt),
        }
    }
}

impl Drop for CaptureBackend {
    fn drop(&mut self) {
        let (client, _, event, _) = self.parts();
        unsafe {
            let _ = client.Stop();
            if !event.is_invalid() {
                let _ = CloseHandle(event);
            }
        }
    }
}

unsafe fn try_init_process_loopback() -> Result<CaptureBackend, String> {
    let done_event = CreateEventW(None, true, false, None)
        .map_err(|e| format!("CreateEventW(activation): {e}"))?;

    let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: GetCurrentProcessId(),
                ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
            },
        },
    };

    let raw_prop = RawBlobPropVariant {
        vt: VT_BLOB.0,
        reserved1: 0,
        reserved2: 0,
        reserved3: 0,
        blob: BLOB {
            cbSize: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
            pBlobData: (&mut params as *mut AUDIOCLIENT_ACTIVATION_PARAMS) as *mut u8,
        },
    };
    let prop_ptr = &raw_prop as *const RawBlobPropVariant as *const PROPVARIANT;

    let handler: IActivateAudioInterfaceCompletionHandler =
        ActivationHandler { event: done_event }.into();
    let op = ActivateAudioInterfaceAsync(
        VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
        &IAudioClient::IID,
        Some(prop_ptr),
        &handler,
    );

    let op = match op {
        Ok(o) => o,
        Err(e) => {
            let _ = CloseHandle(done_event);
            return Err(format!("ActivateAudioInterfaceAsync: {e}"));
        }
    };

    let wait = WaitForSingleObject(done_event, 3000);
    let _ = CloseHandle(done_event);
    if wait != WAIT_OBJECT_0 {
        return Err("process loopback activation timed out".to_string());
    }

    let mut activate_hr = windows::core::HRESULT(0);
    let mut activated: Option<IUnknown> = None;
    op.GetActivateResult(&mut activate_hr, &mut activated)
        .map_err(|e| format!("GetActivateResult: {e}"))?;
    activate_hr
        .ok()
        .map_err(|e| format!("process loopback HRESULT: {e}"))?;

    let unk = activated.ok_or_else(|| "missing IAudioClient from process loopback".to_string())?;
    let audio_client: IAudioClient = unk
        .cast()
        .map_err(|e| format!("cast process loopback IAudioClient: {e}"))?;

    let wfx = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: TARGET_CHANNELS,
        nSamplesPerSec: TARGET_SAMPLE_RATE,
        nAvgBytesPerSec: TARGET_SAMPLE_RATE * (TARGET_CHANNELS as u32) * 2,
        nBlockAlign: TARGET_CHANNELS * 2,
        wBitsPerSample: 16,
        cbSize: 0,
    };

    let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
        | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;

    audio_client
        .Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 200_000, 0, &wfx, None)
        .map_err(|e| format!("IAudioClient::Initialize(process_loopback): {e}"))?;

    let ready_event =
        CreateEventW(None, false, false, None).map_err(|e| format!("CreateEventW(audio): {e}"))?;
    if let Err(e) = audio_client.SetEventHandle(ready_event) {
        let _ = CloseHandle(ready_event);
        return Err(format!("SetEventHandle: {e}"));
    }

    let capture_client: IAudioCaptureClient = match audio_client.GetService() {
        Ok(c) => c,
        Err(e) => {
            let _ = CloseHandle(ready_event);
            return Err(format!("GetService(IAudioCaptureClient): {e}"));
        }
    };

    if let Err(e) = audio_client.Start() {
        let _ = CloseHandle(ready_event);
        return Err(format!("IAudioClient::Start: {e}"));
    }

    Ok(CaptureBackend::ProcessLoopback {
        audio_client,
        capture_client,
        event: ready_event,
        fmt: SourcePcmFormat {
            sample_rate: TARGET_SAMPLE_RATE,
            channels: TARGET_CHANNELS,
            bits_per_sample: 16,
            is_float: false,
        },
    })
}

unsafe fn init_endpoint_loopback() -> Result<CaptureBackend, String> {
    let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
        .map_err(|e| format!("CoCreateInstance(MMDeviceEnumerator): {e}"))?;
    let device = enumerator
        .GetDefaultAudioEndpoint(eRender, eConsole)
        .map_err(|e| format!("GetDefaultAudioEndpoint: {e}"))?;
    let audio_client: IAudioClient = device
        .Activate(CLSCTX_ALL, None)
        .map_err(|e| format!("Activate(IAudioClient): {e}"))?;

    let mix_ptr = audio_client
        .GetMixFormat()
        .map_err(|e| format!("GetMixFormat: {e}"))?;
    let wfx = *mix_ptr;
    let is_float = if wfx.wFormatTag == WAVE_FORMAT_IEEE_FLOAT {
        true
    } else if wfx.wFormatTag == WAVE_FORMAT_EXTENSIBLE as u16 {
        let ext = *(mix_ptr as *const WAVEFORMATEXTENSIBLE);
        let sub = std::ptr::addr_of!(ext.SubFormat).read_unaligned();
        sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
    } else {
        let _ = KSDATAFORMAT_SUBTYPE_PCM;
        false
    };

    let fmt = SourcePcmFormat {
        sample_rate: wfx.nSamplesPerSec,
        channels: wfx.nChannels.max(1),
        bits_per_sample: wfx.wBitsPerSample,
        is_float,
    };

    let init_res = audio_client.Initialize(
        AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
        200_000,
        0,
        mix_ptr,
        None,
    );
    CoTaskMemFree(Some(mix_ptr as *const c_void));
    init_res.map_err(|e| format!("IAudioClient::Initialize(endpoint_loopback): {e}"))?;

    let ready_event =
        CreateEventW(None, false, false, None).map_err(|e| format!("CreateEventW(audio): {e}"))?;
    if let Err(e) = audio_client.SetEventHandle(ready_event) {
        let _ = CloseHandle(ready_event);
        return Err(format!("SetEventHandle: {e}"));
    }

    let capture_client: IAudioCaptureClient = match audio_client.GetService() {
        Ok(c) => c,
        Err(e) => {
            let _ = CloseHandle(ready_event);
            return Err(format!("GetService(IAudioCaptureClient): {e}"));
        }
    };

    if let Err(e) = audio_client.Start() {
        let _ = CloseHandle(ready_event);
        return Err(format!("IAudioClient::Start: {e}"));
    }

    Ok(CaptureBackend::EndpointLoopback {
        audio_client,
        capture_client,
        event: ready_event,
        fmt,
    })
}

fn convert_chunk_to_stereo_48k_i16(
    raw: &[u8],
    frames: usize,
    fmt: SourcePcmFormat,
    out_stereo: &mut Vec<i16>,
) {
    let ch = fmt.channels as usize;
    if frames == 0 || ch == 0 {
        return;
    }

    // Fast path: already 48kHz stereo PCM16 (always hit by ProcessLoopback)
    if fmt.sample_rate == TARGET_SAMPLE_RATE
        && ch == 2
        && !fmt.is_float
        && fmt.bits_per_sample == 16
    {
        let byte_len = (frames * 4).min(raw.len());
        for pair in raw[..byte_len].chunks_exact(2) {
            out_stereo.push(i16::from_le_bytes([pair[0], pair[1]]));
        }
        return;
    }

    // Decode source frames into stereo f32 at source sample rate
    let mut src_stereo: Vec<(f32, f32)> = Vec::with_capacity(frames);
    let bytes_per_sample = (fmt.bits_per_sample / 8).max(1) as usize;
    let frame_stride = ch * bytes_per_sample;
    let avail_frames = frames.min(raw.len() / frame_stride);

    for f in 0..avail_frames {
        let base = f * frame_stride;
        let read_ch = |c: usize| -> f32 {
            let off = base + c * bytes_per_sample;
            if fmt.is_float && bytes_per_sample == 4 {
                f32::from_le_bytes([raw[off], raw[off + 1], raw[off + 2], raw[off + 3]])
            } else if !fmt.is_float && bytes_per_sample == 2 {
                i16::from_le_bytes([raw[off], raw[off + 1]]) as f32 / 32768.0
            } else if !fmt.is_float && bytes_per_sample == 4 {
                i32::from_le_bytes([raw[off], raw[off + 1], raw[off + 2], raw[off + 3]]) as f32
                    / 2_147_483_648.0
            } else {
                0.0
            }
        };
        let l = read_ch(0);
        let r = if ch >= 2 { read_ch(1) } else { l };
        src_stereo.push((l, r));
    }

    if fmt.sample_rate == TARGET_SAMPLE_RATE || src_stereo.len() < 2 {
        for (l, r) in src_stereo {
            out_stereo.push((l.clamp(-1.0, 1.0) * 32767.0) as i16);
            out_stereo.push((r.clamp(-1.0, 1.0) * 32767.0) as i16);
        }
        return;
    }

    // Linear resample to 48kHz
    let ratio = fmt.sample_rate as f64 / TARGET_SAMPLE_RATE as f64;
    let dst_frames = ((src_stereo.len() as f64) / ratio).round().max(1.0) as usize;
    let last_idx = src_stereo.len() - 1;
    for i in 0..dst_frames {
        let pos = i as f64 * ratio;
        let idx = (pos as usize).min(last_idx);
        let next = (idx + 1).min(last_idx);
        let frac = (pos - idx as f64) as f32;
        let (l0, r0) = src_stereo[idx];
        let (l1, r1) = src_stereo[next];
        let l = l0 + (l1 - l0) * frac;
        let r = r0 + (r1 - r0) * frac;
        out_stereo.push((l.clamp(-1.0, 1.0) * 32767.0) as i16);
        out_stereo.push((r.clamp(-1.0, 1.0) * 32767.0) as i16);
    }
}

pub async fn run_audio_session<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    ws_stream: WebSocketStream<S>,
    query_map: &HashMap<String, String>,
    stop_flag: Arc<AtomicBool>,
) -> Result<(), String> {
    let initial_mute_host = query_map
        .get("mute_host")
        .map(|s| s != "0" && !s.eq_ignore_ascii_case("false"))
        .unwrap_or(true);
    let initial_codec = match query_map.get("codec").map(String::as_str) {
        Some("ima_adpcm") | Some("adpcm") => AudioCodec::ImaAdpcm,
        _ => AudioCodec::Pcm16,
    };

    let want_host_mute = Arc::new(AtomicBool::new(initial_mute_host));
    let codec_id = Arc::new(AtomicU8::new(initial_codec.wire_id()));
    let (tx, mut rx) = mpsc::channel::<AudioOutbound>(24);

    let thread_stop = Arc::clone(&stop_flag);
    let thread_mute = Arc::clone(&want_host_mute);
    let thread_codec = Arc::clone(&codec_id);
    let thread_tx = tx.clone();

    let capture_thread = std::thread::spawn(move || {
        run_wasapi_capture_thread(thread_tx, thread_stop, thread_mute, thread_codec);
    });

    let (mut ws_sink, mut ws_source) = ws_stream.split();
    let send_stop = Arc::clone(&stop_flag);
    let send_task = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            let res = match msg {
                AudioOutbound::Text(m) => match serde_json::to_string(&m) {
                    Ok(txt) => ws_sink.send(Message::Text(txt.into())).await,
                    Err(_) => break,
                },
                AudioOutbound::Binary(bin) => ws_sink.send(Message::Binary(bin.into())).await,
            };
            if res.is_err() {
                break;
            }
        }
        send_stop.store(true, Ordering::SeqCst);
        let _ = ws_sink.close().await;
    });

    while let Some(incoming) = ws_source.next().await {
        match incoming {
            Ok(Message::Text(txt)) => {
                if let Ok(cmd) = serde_json::from_str::<AudioClientMsg>(&txt) {
                    match cmd {
                        AudioClientMsg::SetHostMute { muted } => {
                            want_host_mute.store(muted, Ordering::SeqCst);
                        }
                        AudioClientMsg::SetCodec { codec } => {
                            codec_id.store(codec.wire_id(), Ordering::SeqCst);
                        }
                    }
                }
            }
            Ok(Message::Close(_)) | Err(_) => break,
            _ => {}
        }
        if stop_flag.load(Ordering::SeqCst) {
            break;
        }
    }

    stop_flag.store(true, Ordering::SeqCst);
    send_task.abort();
    let _ = capture_thread.join();
    Ok(())
}

fn run_wasapi_capture_thread(
    tx: mpsc::Sender<AudioOutbound>,
    stop_flag: Arc<AtomicBool>,
    want_host_mute: Arc<AtomicBool>,
    codec_id: Arc<AtomicU8>,
) {
    unsafe {
        let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let mut mute_guard = HostMuteGuard::new(want_host_mute.load(Ordering::SeqCst));

        // Prefer Win10 2004+ / Win11 Process Loopback (captures upstream of endpoint mute so host
        // speakers are 100% silent on every audio driver with zero virtual audio driver needed).
        let backend = match try_init_process_loopback() {
            Ok(b) => Ok(b),
            Err(proc_err) => {
                warn!("Process loopback unavailable ({proc_err}); falling back to endpoint loopback");
                init_endpoint_loopback()
            }
        };

        let backend = match backend {
            Ok(b) => b,
            Err(err) => {
                let _ = tx.blocking_send(AudioOutbound::Text(AudioServerMsg::Error {
                    message: format!("WASAPI audio capture unavailable: {err}"),
                }));
                drop(mute_guard);
                if com_ok {
                    CoUninitialize();
                }
                return;
            }
        };

        let capture_mode = backend.mode_name().to_string();
        let initial_codec =
            AudioCodec::from_wire_id(codec_id.load(Ordering::Relaxed)).unwrap_or(AudioCodec::Pcm16);
        info!(
            "WASAPI audio streaming started (mode={capture_mode}, codec={}, host_muted={})",
            initial_codec.as_str(),
            mute_guard.is_muted()
        );

        let _ = tx.blocking_send(AudioOutbound::Text(AudioServerMsg::Ready {
            sample_rate: TARGET_SAMPLE_RATE,
            channels: TARGET_CHANNELS as u8,
            codec: initial_codec,
            host_muted: mute_guard.is_muted(),
            capture_mode,
        }));

        let (_, capture_client, event, fmt) = backend.parts();
        let start = Instant::now();
        let mut pcm_accum: Vec<i16> = Vec::with_capacity(PACKET_FRAMES * 4);
        let mut last_applied_mute = mute_guard.is_muted();
        let mut silent_packets_streak: u32 = 0;

        while !stop_flag.load(Ordering::SeqCst) {
            let desired_mute = want_host_mute.load(Ordering::SeqCst);
            if desired_mute != last_applied_mute {
                if mute_guard.set_muted(desired_mute) {
                    last_applied_mute = mute_guard.is_muted();
                    let _ = tx.try_send(AudioOutbound::Text(AudioServerMsg::HostMuteState {
                        muted: last_applied_mute,
                        reason: "remote_toggle".to_string(),
                    }));
                } else {
                    last_applied_mute = desired_mute;
                }
            }

            let wait = WaitForSingleObject(event, 40);
            if stop_flag.load(Ordering::SeqCst) {
                break;
            }
            if wait != WAIT_OBJECT_0 {
                continue;
            }

            loop {
                let mut data_ptr: *mut u8 = std::ptr::null_mut();
                let mut num_frames: u32 = 0;
                let mut flags: u32 = 0;
                let res = capture_client.GetBuffer(
                    &mut data_ptr,
                    &mut num_frames,
                    &mut flags,
                    None,
                    None,
                );
                if res.is_err() || num_frames == 0 {
                    break;
                }

                let is_silent = (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data_ptr.is_null();
                if is_silent {
                    // Emit brief trailing silence to cleanly flush client ring buffer, then idle at 0 kbps.
                    if silent_packets_streak < 15 {
                        pcm_accum.resize(pcm_accum.len() + (num_frames as usize) * 2, 0);
                    }
                } else {
                    let frame_bytes =
                        (num_frames as usize) * (fmt.channels as usize) * ((fmt.bits_per_sample / 8).max(1) as usize);
                    let slice = std::slice::from_raw_parts(data_ptr, frame_bytes);
                    convert_chunk_to_stereo_48k_i16(slice, num_frames as usize, fmt, &mut pcm_accum);
                }

                let _ = capture_client.ReleaseBuffer(num_frames);

                // Emit fixed 10 ms stereo packets for ultra-low jitter
                let needed_samples = PACKET_FRAMES * 2;
                while pcm_accum.len() >= needed_samples {
                    let chunk: Vec<i16> = pcm_accum.drain(..needed_samples).collect();
                    let all_zero = chunk.iter().all(|&s| s == 0);
                    if all_zero {
                        silent_packets_streak = silent_packets_streak.saturating_add(1);
                        if silent_packets_streak > 15 {
                            continue;
                        }
                    } else {
                        silent_packets_streak = 0;
                    }

                    let active_codec = AudioCodec::from_wire_id(codec_id.load(Ordering::Relaxed))
                        .unwrap_or(AudioCodec::Pcm16);
                    let payload: Vec<u8> = match active_codec {
                        AudioCodec::Pcm16 => {
                            let mut bytes = Vec::with_capacity(chunk.len() * 2);
                            for s in &chunk {
                                bytes.extend_from_slice(&s.to_le_bytes());
                            }
                            bytes
                        }
                        AudioCodec::ImaAdpcm => encode_ima_adpcm_stereo(&chunk),
                    };

                    let pkt = AudioPacket {
                        codec: active_codec,
                        channels: TARGET_CHANNELS as u8,
                        host_muted: mute_guard.is_muted(),
                        sample_rate: TARGET_SAMPLE_RATE,
                        ts_us: start.elapsed().as_micros() as u64,
                        payload: &payload,
                    }
                    .encode();

                    // Use try_send so momentary TCP stalls drop audio instead of building latency
                    match tx.try_send(AudioOutbound::Binary(pkt)) {
                        Ok(()) => {}
                        Err(mpsc::error::TrySendError::Full(_)) => {}
                        Err(mpsc::error::TrySendError::Closed(_)) => {
                            stop_flag.store(true, Ordering::SeqCst);
                            break;
                        }
                    }
                }
            }
        }

        drop(backend);
        drop(mute_guard);
        if com_ok {
            CoUninitialize();
        }
        let _ = Duration::from_millis(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_blob_propvariant_matches_win32_propvariant_size() {
        assert_eq!(
            std::mem::size_of::<RawBlobPropVariant>(),
            std::mem::size_of::<PROPVARIANT>()
        );
    }

    #[test]
    fn resamples_44100_float_stereo_to_48000_i16() {
        let frames = 441usize; // 10ms @ 44.1kHz
        let mut raw = Vec::with_capacity(frames * 8);
        for _ in 0..frames {
            raw.extend_from_slice(&0.5f32.to_le_bytes());
            raw.extend_from_slice(&(-0.5f32).to_le_bytes());
        }
        let fmt = SourcePcmFormat {
            sample_rate: 44_100,
            channels: 2,
            bits_per_sample: 32,
            is_float: true,
        };
        let mut out = Vec::new();
        convert_chunk_to_stereo_48k_i16(&raw, frames, fmt, &mut out);
        assert_eq!(out.len(), 480 * 2);
        assert!((out[10] - 16383).abs() <= 2);
        assert!((out[11] + 16383).abs() <= 2);
    }
}
