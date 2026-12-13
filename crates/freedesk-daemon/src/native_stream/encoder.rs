use std::ffi::c_void;
use std::mem::ManuallyDrop;

use windows::core::{Interface, GUID, HRESULT, PWSTR, VARIANT};
use windows::Win32::Media::MediaFoundation::{
    ICodecAPI, IMFActivate, IMFAttributes, IMFMediaBuffer, IMFMediaEvent, IMFMediaEventGenerator,
    IMFSample, IMFShutdown, IMFTransform, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample,
    MFShutdown, MFStartup, MFTEnumEx, MFVideoFormat_H264, MFVideoFormat_NV12,
    MFVideoInterlace_Progressive, MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS,
    MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG, MFT_ENUM_FLAG_ASYNCMFT, MFT_ENUM_FLAG_HARDWARE,
    MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT, MFT_FRIENDLY_NAME_Attribute,
    MFT_MESSAGE_COMMAND_FLUSH, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_END_OF_STREAM, MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_OUTPUT_DATA_BUFFER,
    MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES,
    MFT_REGISTER_TYPE_INFO, MF_E_NO_EVENTS_AVAILABLE, MF_E_TRANSFORM_NEED_MORE_INPUT,
    MF_E_TRANSFORM_STREAM_CHANGE, MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
    MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MPEG2_PROFILE, MF_MT_SUBTYPE,
    MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK, MF_VERSION, MFMediaType_Video,
    MFSTARTUP_FULL, METransformHaveOutput, METransformNeedInput, MF_EVENT_FLAG_NO_WAIT,
};
use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED,
};

const CODECAPI_AVLOW_LATENCY_MODE: GUID = GUID::from_u128(0x9c27891a_ed7a_40e1_88e8_b2279f0aeeec);
const CODECAPI_AVENC_MPV_DEFAULT_B_PICTURE_COUNT: GUID =
    GUID::from_u128(0x8d390aac_dc5c_4200_b57f_814d04babab2);
const CODECAPI_AVENC_MPV_GOP_SIZE: GUID = GUID::from_u128(0x95f31b26_95a4_41aa_9303_246a7fc6eef1);
const CODECAPI_AVENC_COMMON_MEAN_BIT_RATE: GUID =
    GUID::from_u128(0xf7222374_2144_4815_b550_a37f8e12ee52);
const CODECAPI_AVENC_VIDEO_FORCE_KEY_FRAME: GUID =
    GUID::from_u128(0x398c1b98_8353_475a_9ef2_8f265d260345);
const CODECAPI_AVENC_COMMON_RATE_CONTROL_MODE: GUID =
    GUID::from_u128(0x1c0608e9_370c_4710_8a58_cb6181c42423);

const E_AVENC_H264_VPROFILE_MAIN: u32 = 77;
const E_AVENC_COMMON_RATECONTROL_CBR: u32 = 0;

pub struct EncodedFrame {
    pub data: Vec<u8>,
    pub is_keyframe: bool,
    pub codec_string: String,
}

pub struct H264Encoder {
    transform: Option<IMFTransform>,
    event_gen: Option<IMFMediaEventGenerator>,
    is_async: bool,
    provides_samples: bool,
    pending_need_input: u32,
    width: u32,
    height: u32,
    encoder_name: String,
    cached_sps: Option<Vec<u8>>,
    cached_pps: Option<Vec<u8>>,
    codec_string: String,
    com_initialized: bool,
    mf_started: bool,
}

impl Drop for H264Encoder {
    fn drop(&mut self) {
        unsafe {
            // Release event generator and shut down/drop the MFT COM object BEFORE MFShutdown() / CoUninitialize()
            // so async hardware encoders (such as NVIDIA H.264 Encoder MFT) do not deadlock during teardown.
            let _ = self.event_gen.take();
            if let Some(transform) = self.transform.take() {
                let _ = transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
                if let Ok(shutdown) = transform.cast::<IMFShutdown>() {
                    let _ = shutdown.Shutdown();
                }
                drop(transform);
            }
            if self.mf_started {
                let _ = MFShutdown();
            }
            if self.com_initialized {
                CoUninitialize();
            }
        }
    }
}

impl H264Encoder {
    /// Enumerates preferred H.264 encoder friendly name without creating a live GPU encoding session.
    pub fn probe_preferred_name() -> String {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let com_initialized = hr.is_ok();
            if MFStartup(MF_VERSION, MFSTARTUP_FULL).is_err() {
                if com_initialized {
                    CoUninitialize();
                }
                return "Windows H.264 MFT".to_string();
            }

            let attempts = [
                MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
                MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
                MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
            ];
            let output_filter = MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Video,
                guidSubtype: MFVideoFormat_H264,
            };

            let mut found: Option<String> = None;
            for flags in attempts {
                let mut activates_ptr: *mut Option<IMFActivate> = std::ptr::null_mut();
                let mut count: u32 = 0;
                if MFTEnumEx(
                    MFT_CATEGORY_VIDEO_ENCODER,
                    flags,
                    None,
                    Some(&output_filter),
                    &mut activates_ptr,
                    &mut count,
                )
                .is_ok()
                    && !activates_ptr.is_null()
                {
                    let slice = std::slice::from_raw_parts_mut(activates_ptr, count as usize);
                    for slot in slice.iter_mut() {
                        if let Some(activate) = slot.take() {
                            if found.is_none() {
                                found = read_friendly_name(&activate);
                            }
                            drop(activate);
                        }
                    }
                    CoTaskMemFree(Some(activates_ptr as *const c_void));
                    if found.is_some() {
                        break;
                    }
                }
            }

            let _ = MFShutdown();
            if com_initialized {
                CoUninitialize();
            }
            found.unwrap_or_else(|| "Windows H.264 MFT".to_string())
        }
    }

    pub fn new(width: u32, height: u32, fps: u32, bitrate_kbps: u32) -> Result<Self, String> {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let com_initialized = hr.is_ok();
            MFStartup(MF_VERSION, MFSTARTUP_FULL).map_err(|e| format!("MFStartup: {e}"))?;

            // Prefer hardware encoder (NVENC / QSV / AMF), fall back to built-in Microsoft H.264 MFT.
            let attempts = [
                MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
                MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
                MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
            ];

            let mut last_err = String::from("no Windows H.264 encoder MFT available");
            for flags in attempts {
                match try_create_mft(flags, width, height, fps, bitrate_kbps) {
                    Ok((transform, event_gen, is_async, provides_samples, encoder_name)) => {
                        return Ok(Self {
                            transform: Some(transform),
                            event_gen,
                            is_async,
                            provides_samples,
                            pending_need_input: if is_async { 0 } else { 1 },
                            width,
                            height,
                            encoder_name,
                            cached_sps: None,
                            cached_pps: None,
                            codec_string: "avc1.4D0028".to_string(),
                            com_initialized,
                            mf_started: true,
                        });
                    }
                    Err(e) => {
                        last_err = e;
                    }
                }
            }

            let _ = MFShutdown();
            if com_initialized {
                CoUninitialize();
            }
            Err(last_err)
        }
    }

    fn transform(&self) -> Result<&IMFTransform, String> {
        self.transform
            .as_ref()
            .ok_or_else(|| "H264Encoder transform already dropped".to_string())
    }

    pub fn encoder_name(&self) -> &str {
        &self.encoder_name
    }

    pub fn codec_string(&self) -> &str {
        &self.codec_string
    }

    pub fn set_bitrate_kbps(&self, bitrate_kbps: u32) {
        let bps = bitrate_kbps.clamp(300, 100_000) * 1000;
        if let Some(codec_api) = self
            .transform
            .as_ref()
            .and_then(|t| t.cast::<ICodecAPI>().ok())
        {
            unsafe {
                let _ = codec_api.SetValue(&CODECAPI_AVENC_COMMON_MEAN_BIT_RATE, &VARIANT::from(bps));
            }
        }
    }

    pub fn force_keyframe(&self) {
        if let Some(codec_api) = self
            .transform
            .as_ref()
            .and_then(|t| t.cast::<ICodecAPI>().ok())
        {
            unsafe {
                let _ = codec_api.SetValue(
                    &CODECAPI_AVENC_VIDEO_FORCE_KEY_FRAME,
                    &VARIANT::from(1u32),
                );
            }
        }
    }

    pub fn encode(
        &mut self,
        nv12: &[u8],
        timestamp_100ns: i64,
        duration_100ns: i64,
        force_idr: bool,
    ) -> Result<Option<EncodedFrame>, String> {
        let expected_len = (self.width as usize) * (self.height as usize) * 3 / 2;
        if nv12.len() < expected_len {
            return Err("NV12 buffer smaller than configured frame size".to_string());
        }

        if force_idr {
            self.force_keyframe();
        }

        if self.is_async {
            self.wait_for_need_input()?;
        }

        let sample = create_nv12_sample(&nv12[..expected_len], timestamp_100ns, duration_100ns)?;
        let transform = self.transform()?.clone();
        unsafe {
            transform
                .ProcessInput(0, &sample, 0)
                .map_err(|e| format!("MFT ProcessInput: {e}"))?;
        }
        if self.is_async && self.pending_need_input > 0 {
            self.pending_need_input -= 1;
        }

        if self.is_async {
            self.drain_async_output()
        } else {
            self.pull_sync_output()
        }
    }

    fn wait_for_need_input(&mut self) -> Result<(), String> {
        let gen = self
            .event_gen
            .as_ref()
            .ok_or_else(|| "async MFT missing IMFMediaEventGenerator".to_string())?
            .clone();
        while self.pending_need_input == 0 {
            let event: IMFMediaEvent = unsafe {
                gen.GetEvent(MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS(0))
                    .map_err(|e| format!("IMFMediaEventGenerator::GetEvent: {e}"))?
            };
            let ev_type = unsafe {
                event
                    .GetType()
                    .map_err(|e| format!("IMFMediaEvent::GetType: {e}"))?
            };
            if ev_type == METransformNeedInput.0 as u32 {
                self.pending_need_input += 1;
            } else if ev_type == METransformHaveOutput.0 as u32 {
                let _ = self.read_one_output_sample();
            }
        }
        Ok(())
    }

    fn drain_async_output(&mut self) -> Result<Option<EncodedFrame>, String> {
        let gen = self
            .event_gen
            .as_ref()
            .ok_or_else(|| "async MFT missing IMFMediaEventGenerator".to_string())?
            .clone();
        let mut collected: Option<Vec<u8>> = None;

        for _ in 0..8 {
            // Wait only if the encoder has not yet asked for the next input; once it wants input, poll non-blockingly.
            let wait_flags = if self.pending_need_input == 0 {
                MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS(0)
            } else {
                MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS(MF_EVENT_FLAG_NO_WAIT.0)
            };

            let event: IMFMediaEvent = match unsafe { gen.GetEvent(wait_flags) } {
                Ok(ev) => ev,
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => break,
                Err(e) => return Err(format!("IMFMediaEventGenerator::GetEvent: {e}")),
            };
            let ev_type = unsafe {
                event
                    .GetType()
                    .map_err(|e| format!("IMFMediaEvent::GetType: {e}"))?
            };
            if ev_type == METransformNeedInput.0 as u32 {
                self.pending_need_input += 1;
            } else if ev_type == METransformHaveOutput.0 as u32 {
                if let Some(bytes) = self.read_one_output_sample()? {
                    collected = Some(bytes);
                    break;
                }
            }
        }

        Ok(collected.map(|bytes| self.finalize_annex_b(bytes)))
    }

    fn pull_sync_output(&mut self) -> Result<Option<EncodedFrame>, String> {
        match self.read_one_output_sample()? {
            Some(bytes) => Ok(Some(self.finalize_annex_b(bytes))),
            None => Ok(None),
        }
    }

    fn read_one_output_sample(&mut self) -> Result<Option<Vec<u8>>, String> {
        let transform = self.transform()?.clone();
        unsafe {
            let allocated_sample: Option<IMFSample> = if self.provides_samples {
                None
            } else {
                let stream_info = transform
                    .GetOutputStreamInfo(0)
                    .map_err(|e| format!("GetOutputStreamInfo: {e}"))?;
                let sample = MFCreateSample().map_err(|e| format!("MFCreateSample: {e}"))?;
                let buf = MFCreateMemoryBuffer(stream_info.cbSize.max(1024 * 1024))
                    .map_err(|e| format!("MFCreateMemoryBuffer: {e}"))?;
                sample
                    .AddBuffer(&buf)
                    .map_err(|e| format!("AddBuffer: {e}"))?;
                Some(sample)
            };

            let mut out_buffers = [MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: ManuallyDrop::new(allocated_sample),
                dwStatus: 0,
                pEvents: ManuallyDrop::new(None),
            }];
            let mut status: u32 = 0;

            let res = transform.ProcessOutput(0, &mut out_buffers, &mut status);

            let ret = match res {
                Ok(()) => {
                    let sample_opt = ManuallyDrop::into_inner(std::ptr::read(&out_buffers[0].pSample));
                    let _ev_opt = ManuallyDrop::into_inner(std::ptr::read(&out_buffers[0].pEvents));
                    if let Some(sample) = sample_opt {
                        let buf = sample
                            .ConvertToContiguousBuffer()
                            .map_err(|e| format!("ConvertToContiguousBuffer: {e}"))?;
                        let mut ptr: *mut u8 = std::ptr::null_mut();
                        let mut len: u32 = 0;
                        buf.Lock(&mut ptr, None, Some(&mut len))
                            .map_err(|e| format!("output IMFMediaBuffer::Lock: {e}"))?;
                        let data = std::slice::from_raw_parts(ptr, len as usize).to_vec();
                        let _ = buf.Unlock();
                        Ok(Some(data))
                    } else {
                        Ok(None)
                    }
                }
                Err(e) => {
                    let _s_opt = ManuallyDrop::into_inner(std::ptr::read(&out_buffers[0].pSample));
                    let _ev_opt = ManuallyDrop::into_inner(std::ptr::read(&out_buffers[0].pEvents));
                    let code: HRESULT = e.code();
                    if code == MF_E_TRANSFORM_NEED_MORE_INPUT {
                        Ok(None)
                    } else if code == MF_E_TRANSFORM_STREAM_CHANGE {
                        let next_out = transform
                            .GetOutputAvailableType(0, 0)
                            .map_err(|err| format!("GetOutputAvailableType: {err}"))?;
                        transform
                            .SetOutputType(0, &next_out, 0)
                            .map_err(|err| format!("SetOutputType after stream change: {err}"))?;
                        Ok(None)
                    } else {
                        Err(format!("MFT ProcessOutput: {e}"))
                    }
                }
            };

            ret
        }
    }

    fn finalize_annex_b(&mut self, raw: Vec<u8>) -> EncodedFrame {
        let (final_bytes, is_keyframe, sps, pps) = process_annex_b_packet(
            &raw,
            self.cached_sps.as_deref(),
            self.cached_pps.as_deref(),
        );
        if let Some(s) = sps {
            if s.len() >= 4 {
                self.codec_string = format!("avc1.{:02X}{:02X}{:02X}", s[1], s[2], s[3]);
            }
            self.cached_sps = Some(s);
        }
        if let Some(p) = pps {
            self.cached_pps = Some(p);
        }
        EncodedFrame {
            data: final_bytes,
            is_keyframe,
            codec_string: self.codec_string.clone(),
        }
    }
}

unsafe fn try_create_mft(
    flags: MFT_ENUM_FLAG,
    width: u32,
    height: u32,
    fps: u32,
    bitrate_kbps: u32,
) -> Result<
    (
        IMFTransform,
        Option<IMFMediaEventGenerator>,
        bool,
        bool,
        String,
    ),
    String,
> {
    let output_filter = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    };
    let mut activates_ptr: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count: u32 = 0;

    MFTEnumEx(
        MFT_CATEGORY_VIDEO_ENCODER,
        flags,
        None,
        Some(&output_filter),
        &mut activates_ptr,
        &mut count,
    )
    .map_err(|e| format!("MFTEnumEx: {e}"))?;

    if count == 0 || activates_ptr.is_null() {
        return Err("no matching H.264 MFT found".to_string());
    }

    let mut chosen = None;
    let mut last_err = String::from("no usable H.264 MFT");

    let slice = std::slice::from_raw_parts_mut(activates_ptr, count as usize);
    for slot in slice.iter_mut() {
        if chosen.is_some() {
            let _ = slot.take();
            continue;
        }
        let Some(activate) = slot.take() else {
            continue;
        };
        let name = read_friendly_name(&activate).unwrap_or_else(|| "Windows H.264 MFT".to_string());
        match activate_and_configure(&activate, width, height, fps, bitrate_kbps) {
            Ok((transform, event_gen, is_async, provides_samples)) => {
                tracing::info!("Initialized H.264 MFT: {name} ({width}x{height}@{fps}fps, async={is_async})");
                chosen = Some((transform, event_gen, is_async, provides_samples, name));
            }
            Err(e) => {
                let _ = activate.ShutdownObject();
                last_err = format!("{name}: {e}");
            }
        }
    }
    CoTaskMemFree(Some(activates_ptr as *const c_void));

    chosen.ok_or(last_err)
}

unsafe fn read_friendly_name(activate: &IMFActivate) -> Option<String> {
    let attrs: &IMFAttributes = &activate.cast().ok()?;
    let mut pw = PWSTR::null();
    let mut len: u32 = 0;
    attrs
        .GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut pw, &mut len)
        .ok()?;
    let text = if pw.is_null() {
        None
    } else {
        pw.to_string().ok()
    };
    if !pw.is_null() {
        CoTaskMemFree(Some(pw.0 as *const c_void));
    }
    text
}

unsafe fn activate_and_configure(
    activate: &IMFActivate,
    width: u32,
    height: u32,
    fps: u32,
    bitrate_kbps: u32,
) -> Result<(IMFTransform, Option<IMFMediaEventGenerator>, bool, bool), String> {
    let transform: IMFTransform = activate
        .ActivateObject()
        .map_err(|e| format!("ActivateObject: {e}"))?;

    let mut is_async = false;
    if let Ok(attrs) = transform.GetAttributes() {
        if attrs.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0 {
            let _ = attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1);
            is_async = true;
        }
    }

    let event_gen = if is_async {
        Some(
            transform
                .cast::<IMFMediaEventGenerator>()
                .map_err(|e| format!("cast IMFMediaEventGenerator: {e}"))?,
        )
    } else {
        None
    };

    if let Ok(codec_api) = transform.cast::<ICodecAPI>() {
        let _ = codec_api.SetValue(&CODECAPI_AVLOW_LATENCY_MODE, &VARIANT::from(true));
        let _ = codec_api.SetValue(
            &CODECAPI_AVENC_MPV_DEFAULT_B_PICTURE_COUNT,
            &VARIANT::from(0u32),
        );
        let _ = codec_api.SetValue(
            &CODECAPI_AVENC_MPV_GOP_SIZE,
            &VARIANT::from((fps * 2).max(30)),
        );
        let _ = codec_api.SetValue(
            &CODECAPI_AVENC_COMMON_RATE_CONTROL_MODE,
            &VARIANT::from(E_AVENC_COMMON_RATECONTROL_CBR),
        );
        let _ = codec_api.SetValue(
            &CODECAPI_AVENC_COMMON_MEAN_BIT_RATE,
            &VARIANT::from(bitrate_kbps * 1000),
        );
    }

    let frame_size = ((width as u64) << 32) | (height as u64);
    let frame_rate = ((fps as u64) << 32) | 1u64;

    let out_type = MFCreateMediaType().map_err(|e| format!("MFCreateMediaType out: {e}"))?;
    out_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(|e| e.to_string())?;
    out_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264).map_err(|e| e.to_string())?;
    out_type
        .SetUINT32(&MF_MT_AVG_BITRATE, bitrate_kbps * 1000)
        .map_err(|e| e.to_string())?;
    out_type
        .SetUINT64(&MF_MT_FRAME_SIZE, frame_size)
        .map_err(|e| e.to_string())?;
    out_type
        .SetUINT64(&MF_MT_FRAME_RATE, frame_rate)
        .map_err(|e| e.to_string())?;
    out_type
        .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
        .map_err(|e| e.to_string())?;
    let _ = out_type.SetUINT32(&MF_MT_MPEG2_PROFILE, E_AVENC_H264_VPROFILE_MAIN);

    transform
        .SetOutputType(0, &out_type, 0)
        .map_err(|e| format!("SetOutputType(H264): {e}"))?;

    let in_type = MFCreateMediaType().map_err(|e| format!("MFCreateMediaType in: {e}"))?;
    in_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(|e| e.to_string())?;
    in_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12).map_err(|e| e.to_string())?;
    in_type
        .SetUINT64(&MF_MT_FRAME_SIZE, frame_size)
        .map_err(|e| e.to_string())?;
    in_type
        .SetUINT64(&MF_MT_FRAME_RATE, frame_rate)
        .map_err(|e| e.to_string())?;
    in_type
        .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
        .map_err(|e| e.to_string())?;

    transform
        .SetInputType(0, &in_type, 0)
        .map_err(|e| format!("SetInputType(NV12): {e}"))?;

    let stream_info = transform
        .GetOutputStreamInfo(0)
        .map_err(|e| format!("GetOutputStreamInfo: {e}"))?;
    let provides_samples = (stream_info.dwFlags
        & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32)
        != 0;

    let _ = transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
    transform
        .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
        .map_err(|e| format!("MFT_MESSAGE_NOTIFY_BEGIN_STREAMING: {e}"))?;
    transform
        .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
        .map_err(|e| format!("MFT_MESSAGE_NOTIFY_START_OF_STREAM: {e}"))?;

    Ok((transform, event_gen, is_async, provides_samples))
}

fn create_nv12_sample(
    nv12: &[u8],
    timestamp_100ns: i64,
    duration_100ns: i64,
) -> Result<IMFSample, String> {
    unsafe {
        let sample = MFCreateSample().map_err(|e| format!("MFCreateSample: {e}"))?;
        let buffer: IMFMediaBuffer = MFCreateMemoryBuffer(nv12.len() as u32)
            .map_err(|e| format!("MFCreateMemoryBuffer: {e}"))?;

        let mut dst_ptr: *mut u8 = std::ptr::null_mut();
        buffer
            .Lock(&mut dst_ptr, None, None)
            .map_err(|e| format!("input IMFMediaBuffer::Lock: {e}"))?;
        std::ptr::copy_nonoverlapping(nv12.as_ptr(), dst_ptr, nv12.len());
        let _ = buffer.Unlock();
        buffer
            .SetCurrentLength(nv12.len() as u32)
            .map_err(|e| format!("SetCurrentLength: {e}"))?;

        sample
            .AddBuffer(&buffer)
            .map_err(|e| format!("AddBuffer: {e}"))?;
        sample
            .SetSampleTime(timestamp_100ns)
            .map_err(|e| format!("SetSampleTime: {e}"))?;
        sample
            .SetSampleDuration(duration_100ns)
            .map_err(|e| format!("SetSampleDuration: {e}"))?;
        Ok(sample)
    }
}

/// Scans an Annex-B byte buffer for NAL units, extracts SPS/PPS, detects IDR keyframes (type 5),
/// and ensures SPS+PPS precede any IDR keyframe that lacks them inline.
pub fn process_annex_b_packet(
    raw: &[u8],
    cached_sps: Option<&[u8]>,
    cached_pps: Option<&[u8]>,
) -> (Vec<u8>, bool, Option<Vec<u8>>, Option<Vec<u8>>) {
    let mut sps: Option<Vec<u8>> = None;
    let mut pps: Option<Vec<u8>> = None;
    let mut is_keyframe = false;

    for nal in split_annex_b_nals(raw) {
        if nal.is_empty() {
            continue;
        }
        let nal_type = nal[0] & 0x1F;
        match nal_type {
            7 => sps = Some(nal.to_vec()),
            8 => pps = Some(nal.to_vec()),
            5 => is_keyframe = true,
            _ => {}
        }
    }

    if is_keyframe && (sps.is_none() || pps.is_none()) {
        let eff_sps = sps.as_deref().or(cached_sps);
        let eff_pps = pps.as_deref().or(cached_pps);
        if let (Some(s), Some(p)) = (eff_sps, eff_pps) {
            let mut out = Vec::with_capacity(8 + s.len() + p.len() + raw.len());
            if sps.is_none() {
                out.extend_from_slice(&[0, 0, 0, 1]);
                out.extend_from_slice(s);
            }
            if pps.is_none() {
                out.extend_from_slice(&[0, 0, 0, 1]);
                out.extend_from_slice(p);
            }
            out.extend_from_slice(raw);
            return (out, true, sps, pps);
        }
    }

    (raw.to_vec(), is_keyframe, sps, pps)
}

pub fn split_annex_b_nals(data: &[u8]) -> Vec<&[u8]> {
    let mut starts: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i + 2 < data.len() {
        if i + 3 < data.len() && data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 0 && data[i + 3] == 1 {
            starts.push((i, 4));
            i += 4;
        } else if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push((i, 3));
            i += 3;
        } else {
            i += 1;
        }
    }

    let mut out = Vec::with_capacity(starts.len());
    for idx in 0..starts.len() {
        let content_start = starts[idx].0 + starts[idx].1;
        let content_end = if idx + 1 < starts.len() {
            starts[idx + 1].0
        } else {
            data.len()
        };
        if content_start <= content_end {
            out.push(&data[content_start..content_end]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_sps_pps_and_prepends_before_idr_when_missing() {
        let sps_bytes = [0x67u8, 0x4D, 0x00, 0x28, 0xAB];
        let pps_bytes = [0x68u8, 0xEE, 0x3C, 0x80];
        let idr_only = [0x00u8, 0x00, 0x00, 0x01, 0x65, 0x88, 0x84];

        let (out, is_kf, _, _) = process_annex_b_packet(&idr_only, Some(&sps_bytes), Some(&pps_bytes));
        assert!(is_kf);
        let nals = split_annex_b_nals(&out);
        assert_eq!(nals.len(), 3);
        assert_eq!(nals[0], &sps_bytes);
        assert_eq!(nals[1], &pps_bytes);
        assert_eq!(nals[2], &[0x65, 0x88, 0x84]);
    }

    #[test]
    fn detects_delta_frame_without_prepending() {
        let p_frame = [0x00u8, 0x00, 0x01, 0x41, 0x9A, 0x11];
        let (out, is_kf, sps, pps) = process_annex_b_packet(&p_frame, None, None);
        assert!(!is_kf);
        assert!(sps.is_none());
        assert!(pps.is_none());
        assert_eq!(out, p_frame);
    }
}
