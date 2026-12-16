use std::collections::VecDeque;
use std::ffi::c_void;
use std::mem::ManuallyDrop;

use freedesk_core::protocol::{AnnexBStream, EncodedFrame, VideoCodec};
use windows::core::{Interface, GUID, HRESULT, PWSTR, VARIANT};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11Texture2D, ID3D11VideoContext, ID3D11VideoDevice, ID3D11VideoProcessor,
    ID3D11VideoProcessorEnumerator, ID3D11VideoProcessorInputView,
    ID3D11VideoProcessorOutputView, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
    D3D11_VIDEO_PROCESSOR_COLOR_SPACE, D3D11_VIDEO_PROCESSOR_CONTENT_DESC,
    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0,
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0,
    D3D11_VIDEO_PROCESSOR_STREAM, D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
    D3D11_VPIV_DIMENSION_TEXTURE2D, D3D11_VPOV_DIMENSION_TEXTURE2D, D3D11_TEX2D_VPIV,
    D3D11_TEX2D_VPOV,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_RATIONAL, DXGI_SAMPLE_DESC};
use windows::Win32::Media::MediaFoundation::{
    CODECAPI_AVEncCommonMaxBitRate, CODECAPI_AVEncCommonQualityVsSpeed, ICodecAPI, IMFActivate,
    IMFAttributes, IMFDXGIDeviceManager, IMFMediaBuffer, IMFMediaEvent, IMFMediaEventGenerator,
    IMFSample, IMFShutdown, IMFTransform, MFCreateDXGIDeviceManager, MFCreateDXGISurfaceBuffer,
    MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample, MFShutdown, MFStartup, MFTEnumEx,
    MFVideoFormat_H264, MFVideoFormat_HEVC, MFVideoFormat_NV12, MFVideoInterlace_Progressive,
    MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS, MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG,
    MFT_ENUM_FLAG_ASYNCMFT, MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER,
    MFT_ENUM_FLAG_SYNCMFT, MFT_FRIENDLY_NAME_Attribute, MFT_MESSAGE_COMMAND_FLUSH,
    MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_MESSAGE_NOTIFY_END_OF_STREAM,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_MESSAGE_SET_D3D_MANAGER, MFT_OUTPUT_DATA_BUFFER,
    MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES,
    MFT_REGISTER_TYPE_INFO, MF_E_NO_EVENTS_AVAILABLE, MF_E_TRANSFORM_NEED_MORE_INPUT,
    MF_E_TRANSFORM_STREAM_CHANGE, MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
    MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MPEG2_PROFILE, MF_MT_SUBTYPE, MF_SA_D3D11_AWARE,
    MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK, MF_VERSION, MFMediaType_Video, MFSTARTUP_FULL,
    METransformHaveOutput, METransformNeedInput, MF_EVENT_FLAG_NO_WAIT,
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
const E_AVENC_H264_VPROFILE_HIGH: u32 = 100;
const E_AVENC_COMMON_RATECONTROL_CBR: u32 = 0;
const E_AVENC_COMMON_RATECONTROL_PEAK_VBR: u32 = 1;

const NV12_POOL_SIZE: usize = 4;

/// GPU-side BGRA -> NV12 converter & hardware scaler using `ID3D11VideoProcessor`.
/// Keeps the entire capture -> color-convert -> scale -> encode pipeline in VRAM (~0.2ms/frame).
struct GpuNv12Converter {
    video_device: ID3D11VideoDevice,
    video_context: ID3D11VideoContext,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    nv12_pool: Vec<(ID3D11Texture2D, ID3D11VideoProcessorOutputView)>,
    pool_idx: usize,
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    cached_src_ptr: usize,
    cached_in_view: Option<ID3D11VideoProcessorInputView>,
}

impl GpuNv12Converter {
    fn new(
        device: &ID3D11Device,
        src_w: u32,
        src_h: u32,
        dst_w: u32,
        dst_h: u32,
    ) -> Result<Self, String> {
        unsafe {
            let video_device: ID3D11VideoDevice = device
                .cast()
                .map_err(|e| format!("cast ID3D11VideoDevice: {e}"))?;
            let ctx = device
                .GetImmediateContext()
                .map_err(|e| format!("GetImmediateContext: {e}"))?;
            let video_context: ID3D11VideoContext = ctx
                .cast()
                .map_err(|e| format!("cast ID3D11VideoContext: {e}"))?;

            let (enumerator, processor) =
                create_video_processor(&video_device, &video_context, src_w, src_h, dst_w, dst_h)?;

            let mut nv12_pool = Vec::with_capacity(NV12_POOL_SIZE);
            for _ in 0..NV12_POOL_SIZE {
                let tex_desc = D3D11_TEXTURE2D_DESC {
                    Width: dst_w,
                    Height: dst_h,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_NV12,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                };
                let mut tex: Option<ID3D11Texture2D> = None;
                device
                    .CreateTexture2D(&tex_desc, None, Some(&mut tex))
                    .map_err(|e| format!("CreateTexture2D NV12: {e}"))?;
                let tex = tex.ok_or_else(|| "no NV12 texture returned".to_string())?;

                let out_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                    ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                    },
                };
                let mut out_view: Option<ID3D11VideoProcessorOutputView> = None;
                video_device
                    .CreateVideoProcessorOutputView(&tex, &enumerator, &out_desc, Some(&mut out_view))
                    .map_err(|e| format!("CreateVideoProcessorOutputView: {e}"))?;
                let out_view =
                    out_view.ok_or_else(|| "no ID3D11VideoProcessorOutputView".to_string())?;
                nv12_pool.push((tex, out_view));
            }

            Ok(Self {
                video_device,
                video_context,
                enumerator,
                processor,
                nv12_pool,
                pool_idx: 0,
                src_w,
                src_h,
                dst_w,
                dst_h,
                cached_src_ptr: 0,
                cached_in_view: None,
            })
        }
    }

    fn convert(
        &mut self,
        src_bgra: &ID3D11Texture2D,
        src_w: u32,
        src_h: u32,
    ) -> Result<ID3D11Texture2D, String> {
        unsafe {
            if src_w != self.src_w || src_h != self.src_h {
                let (enumerator, processor) = create_video_processor(
                    &self.video_device,
                    &self.video_context,
                    src_w,
                    src_h,
                    self.dst_w,
                    self.dst_h,
                )?;
                self.enumerator = enumerator;
                self.processor = processor;
                self.src_w = src_w;
                self.src_h = src_h;
                self.cached_src_ptr = 0;
                self.cached_in_view = None;
            }

            let src_ptr = src_bgra.as_raw() as usize;
            if self.cached_src_ptr != src_ptr || self.cached_in_view.is_none() {
                let in_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                    FourCC: 0,
                    ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_VPIV {
                            MipSlice: 0,
                            ArraySlice: 0,
                        },
                    },
                };
                let mut in_view: Option<ID3D11VideoProcessorInputView> = None;
                self.video_device
                    .CreateVideoProcessorInputView(
                        src_bgra,
                        &self.enumerator,
                        &in_desc,
                        Some(&mut in_view),
                    )
                    .map_err(|e| format!("CreateVideoProcessorInputView: {e}"))?;
                self.cached_in_view = in_view;
                self.cached_src_ptr = src_ptr;
            }

            let in_view = self
                .cached_in_view
                .clone()
                .ok_or_else(|| "missing input view".to_string())?;
            let (nv12_tex, out_view) = &self.nv12_pool[self.pool_idx];
            self.pool_idx = (self.pool_idx + 1) % self.nv12_pool.len();

            let streams = [D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                OutputIndex: 0,
                InputFrameOrField: 0,
                PastFrames: 0,
                FutureFrames: 0,
                ppPastSurfaces: std::ptr::null_mut(),
                pInputSurface: ManuallyDrop::new(Some(in_view)),
                ppFutureSurfaces: std::ptr::null_mut(),
                ppPastSurfacesRight: std::ptr::null_mut(),
                pInputSurfaceRight: ManuallyDrop::new(None),
                ppFutureSurfacesRight: std::ptr::null_mut(),
            }];

            let blt_res = self
                .video_context
                .VideoProcessorBlt(&self.processor, out_view, 0, &streams);
            // Release our cloned input surface reference stored inside ManuallyDrop.
            let [stream] = streams;
            let _ = ManuallyDrop::into_inner(stream.pInputSurface);
            let _ = ManuallyDrop::into_inner(stream.pInputSurfaceRight);

            blt_res.map_err(|e| format!("VideoProcessorBlt: {e}"))?;
            Ok(nv12_tex.clone())
        }
    }
}

unsafe fn create_video_processor(
    video_device: &ID3D11VideoDevice,
    video_context: &ID3D11VideoContext,
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
) -> Result<(ID3D11VideoProcessorEnumerator, ID3D11VideoProcessor), String> {
    let content_desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
        InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
        InputFrameRate: DXGI_RATIONAL {
            Numerator: 60,
            Denominator: 1,
        },
        InputWidth: src_w,
        InputHeight: src_h,
        OutputFrameRate: DXGI_RATIONAL {
            Numerator: 60,
            Denominator: 1,
        },
        OutputWidth: dst_w,
        OutputHeight: dst_h,
        Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
    };

    let enumerator = video_device
        .CreateVideoProcessorEnumerator(&content_desc)
        .map_err(|e| format!("CreateVideoProcessorEnumerator: {e}"))?;
    let processor = video_device
        .CreateVideoProcessor(&enumerator, 0)
        .map_err(|e| format!("CreateVideoProcessor: {e}"))?;

    // Disable automatic post-processing (denoise/edge-enhance) for crisp text and minimal latency.
    video_context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);

    let src_rect = RECT {
        left: 0,
        top: 0,
        right: src_w as i32,
        bottom: src_h as i32,
    };
    let dst_rect = RECT {
        left: 0,
        top: 0,
        right: dst_w as i32,
        bottom: dst_h as i32,
    };
    video_context.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&src_rect));
    video_context.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&dst_rect));
    video_context.VideoProcessorSetOutputTargetRect(&processor, true, Some(&dst_rect));

    // Input: Full-range sRGB (0-255); Output: BT.709 limited-range NV12 (16-235) matching WebCodecs.
    let mut in_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE::default();
    in_cs._bitfield = (2u32 << 5) | (1u32 << 2); // Nominal_Range=2 (0-255), YCbCr_Matrix=1 (BT.709)
    video_context.VideoProcessorSetStreamColorSpace(&processor, 0, &in_cs);

    let mut out_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE::default();
    out_cs._bitfield = (1u32 << 5) | (1u32 << 2); // Nominal_Range=1 (16-235), YCbCr_Matrix=1 (BT.709)
    video_context.VideoProcessorSetOutputColorSpace(&processor, &out_cs);

    Ok((enumerator, processor))
}

pub struct H264Encoder {
    transform: Option<IMFTransform>,
    event_gen: Option<IMFMediaEventGenerator>,
    d3d_manager: Option<IMFDXGIDeviceManager>,
    gpu_converter: Option<GpuNv12Converter>,
    pending_outputs: VecDeque<Vec<u8>>,
    stream: AnnexBStream,
    is_async: bool,
    provides_samples: bool,
    pending_need_input: u32,
    width: u32,
    height: u32,
    encoder_name: String,
    com_initialized: bool,
    mf_started: bool,
}

impl Drop for H264Encoder {
    fn drop(&mut self) {
        unsafe {
            // Release GPU resources, event generator, and shut down/drop the MFT COM object
            // BEFORE MFShutdown() / CoUninitialize() so async hardware encoders do not deadlock.
            let _ = self.gpu_converter.take();
            let _ = self.event_gen.take();
            if let Some(transform) = self.transform.take() {
                let _ = transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
                if let Ok(shutdown) = transform.cast::<IMFShutdown>() {
                    let _ = shutdown.Shutdown();
                }
                drop(transform);
            }
            let _ = self.d3d_manager.take();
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
    /// Enumerates preferred hardware/software video encoder friendly name without creating a live GPU session.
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
                (
                    MFVideoFormat_HEVC,
                    MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
                    "HEVC",
                ),
                (
                    MFVideoFormat_HEVC,
                    MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
                    "HEVC",
                ),
                (
                    MFVideoFormat_H264,
                    MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
                    "H.264",
                ),
                (
                    MFVideoFormat_H264,
                    MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
                    "H.264",
                ),
                (
                    MFVideoFormat_H264,
                    MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
                    "H.264",
                ),
            ];

            let mut found: Option<String> = None;
            for (subtype, flags, tag) in attempts {
                let output_filter = MFT_REGISTER_TYPE_INFO {
                    guidMajorType: MFMediaType_Video,
                    guidSubtype: subtype,
                };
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
                                if let Some(name) = read_friendly_name(&activate) {
                                    found = Some(if tag == "HEVC" {
                                        format!("{name} (HEVC)")
                                    } else {
                                        name
                                    });
                                }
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
        Self::new_with_device(false, width, height, width, height, fps, bitrate_kbps, None)
    }

    pub fn new_with_preference(
        prefer_hevc: bool,
        width: u32,
        height: u32,
        fps: u32,
        bitrate_kbps: u32,
    ) -> Result<Self, String> {
        Self::new_with_device(
            prefer_hevc,
            width,
            height,
            width,
            height,
            fps,
            bitrate_kbps,
            None,
        )
    }

    /// Creates an encoder, attaching `d3d_device` for zero-copy VRAM capture -> GPU VideoProcessor
    /// NV12 conversion -> D3D11 hardware MFT encoding whenever the driver supports `MF_SA_D3D11_AWARE`.
    #[allow(clippy::too_many_arguments)]
    pub fn new_with_device(
        prefer_hevc: bool,
        src_width: u32,
        src_height: u32,
        width: u32,
        height: u32,
        fps: u32,
        bitrate_kbps: u32,
        d3d_device: Option<&ID3D11Device>,
    ) -> Result<Self, String> {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let com_initialized = hr.is_ok();
            MFStartup(MF_VERSION, MFSTARTUP_FULL).map_err(|e| format!("MFStartup: {e}"))?;

            let d3d_manager: Option<IMFDXGIDeviceManager> = d3d_device.and_then(|dev| {
                let mut reset_token: u32 = 0;
                let mut mgr: Option<IMFDXGIDeviceManager> = None;
                if MFCreateDXGIDeviceManager(&mut reset_token, &mut mgr).is_ok() {
                    if let Some(ref m) = mgr {
                        if m.ResetDevice(dev, reset_token).is_ok() {
                            return mgr;
                        }
                    }
                }
                None
            });

            // When client supports HEVC, prefer hardware HEVC first (~40-50% bitrate savings),
            // then fall back to hardware/software H.264 MFTs. Never use software HEVC.
            let mut attempts: Vec<(VideoCodec, MFT_ENUM_FLAG, bool)> = Vec::with_capacity(5);
            if prefer_hevc {
                attempts.push((
                    VideoCodec::Hevc,
                    MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
                    true,
                ));
                attempts.push((
                    VideoCodec::Hevc,
                    MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
                    true,
                ));
            }
            attempts.push((
                VideoCodec::H264,
                MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
                true,
            ));
            attempts.push((
                VideoCodec::H264,
                MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
                true,
            ));
            attempts.push((
                VideoCodec::H264,
                MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
                false,
            ));

            let mut last_err = String::from("no Windows video encoder MFT available");
            for (codec, flags, is_hw) in attempts {
                let mgr_ref = if is_hw { d3d_manager.as_ref() } else { None };
                match try_create_mft(codec, flags, width, height, fps, bitrate_kbps, mgr_ref) {
                    Ok((transform, event_gen, is_async, provides_samples, d3d11_bound, encoder_name)) => {
                        let gpu_converter = if d3d11_bound {
                            d3d_device.and_then(|dev| {
                                match GpuNv12Converter::new(dev, src_width, src_height, width, height) {
                                    Ok(conv) => Some(conv),
                                    Err(e) => {
                                        tracing::warn!(
                                            "D3D11 VideoProcessor unavailable ({e}); falling back to CPU NV12"
                                        );
                                        None
                                    }
                                }
                            })
                        } else {
                            None
                        };

                        let label = if gpu_converter.is_some() {
                            format!("{encoder_name} [GPU Zero-Copy]")
                        } else {
                            encoder_name
                        };
                        tracing::info!(
                            "Active encoder: {label} ({width}x{height}@{fps}fps, {bitrate_kbps}kbps, async={is_async}, gpu_zero_copy={})",
                            gpu_converter.is_some()
                        );

                        return Ok(Self {
                            transform: Some(transform),
                            event_gen,
                            d3d_manager: if gpu_converter.is_some() { d3d_manager } else { None },
                            gpu_converter,
                            pending_outputs: VecDeque::with_capacity(4),
                            stream: AnnexBStream::new(codec, width, height),
                            is_async,
                            provides_samples,
                            pending_need_input: if is_async { 0 } else { 1 },
                            width,
                            height,
                            encoder_name: label,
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

    pub fn is_gpu_zero_copy(&self) -> bool {
        self.gpu_converter.is_some()
    }

    pub fn disable_gpu_zero_copy(&mut self) {
        self.gpu_converter = None;
    }

    fn transform(&self) -> Result<&IMFTransform, String> {
        self.transform
            .as_ref()
            .ok_or_else(|| "H264Encoder transform already dropped".to_string())
    }

    pub fn encoder_name(&self) -> &str {
        &self.encoder_name
    }

    pub fn codec(&self) -> VideoCodec {
        self.stream.codec()
    }

    pub fn codec_string(&self) -> &str {
        self.stream.codec_string()
    }

    pub fn set_bitrate_kbps(&self, bitrate_kbps: u32) {
        let clamped = bitrate_kbps.clamp(300, 100_000);
        let bps = clamped * 1000;
        let max_bps = clamped.saturating_mul(1500).min(120_000_000);
        if let Some(codec_api) = self
            .transform
            .as_ref()
            .and_then(|t| t.cast::<ICodecAPI>().ok())
        {
            unsafe {
                let _ = codec_api.SetValue(&CODECAPI_AVENC_COMMON_MEAN_BIT_RATE, &VARIANT::from(bps));
                let _ = codec_api.SetValue(&CODECAPI_AVEncCommonMaxBitRate, &VARIANT::from(max_bps));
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

    /// Zero-copy GPU encode path: converts BGRA D3D11 texture -> NV12 D3D11 texture via hardware
    /// `ID3D11VideoProcessor` and passes it directly to the MFT via `MFCreateDXGISurfaceBuffer`.
    pub fn encode_d3d11_bgra(
        &mut self,
        src_bgra: &ID3D11Texture2D,
        src_w: u32,
        src_h: u32,
        timestamp_100ns: i64,
        duration_100ns: i64,
        force_idr: bool,
    ) -> Result<Vec<EncodedFrame>, String> {
        let nv12_tex = {
            let conv = self
                .gpu_converter
                .as_mut()
                .ok_or_else(|| "GPU zero-copy converter not initialized".to_string())?;
            conv.convert(src_bgra, src_w, src_h)?
        };

        if force_idr {
            self.force_keyframe();
        }

        if self.is_async {
            self.wait_for_need_input()?;
        }

        let sample = create_dxgi_sample(&nv12_tex, timestamp_100ns, duration_100ns)?;
        self.submit_and_drain(sample)
    }

    /// CPU NV12 fallback encode path (used for GDI capture or non-D3D11-aware encoders).
    pub fn encode(
        &mut self,
        nv12: &[u8],
        timestamp_100ns: i64,
        duration_100ns: i64,
        force_idr: bool,
    ) -> Result<Vec<EncodedFrame>, String> {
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
        self.submit_and_drain(sample)
    }

    fn submit_and_drain(&mut self, sample: IMFSample) -> Result<Vec<EncodedFrame>, String> {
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
                // CRITICAL: Never discard encoded frames! Buffer them so the H.264/HEVC
                // P-frame reference chain stays intact.
                if let Some(bytes) = self.read_one_output_sample()? {
                    self.pending_outputs.push_back(bytes);
                }
            }
        }
        Ok(())
    }

    fn drain_async_output(&mut self) -> Result<Vec<EncodedFrame>, String> {
        let gen = self
            .event_gen
            .as_ref()
            .ok_or_else(|| "async MFT missing IMFMediaEventGenerator".to_string())?
            .clone();
        let mut frames: Vec<EncodedFrame> = Vec::with_capacity(self.pending_outputs.len() + 1);
        while let Some(bytes) = self.pending_outputs.pop_front() {
            frames.push(self.stream.process(bytes));
        }

        for _ in 0..16 {
            // Wait only if the encoder has not yet emitted an output AND is not asking for input.
            let wait_flags = if frames.is_empty() && self.pending_need_input == 0 {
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
                    frames.push(self.stream.process(bytes));
                }
            }
        }

        Ok(frames)
    }

    fn pull_sync_output(&mut self) -> Result<Vec<EncodedFrame>, String> {
        let mut out = Vec::new();
        while let Some(bytes) = self.read_one_output_sample()? {
            out.push(self.stream.process(bytes));
        }
        Ok(out)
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
                    let sample_opt =
                        ManuallyDrop::into_inner(std::ptr::read(&out_buffers[0].pSample));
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
}

unsafe fn try_create_mft(
    codec: VideoCodec,
    flags: MFT_ENUM_FLAG,
    width: u32,
    height: u32,
    fps: u32,
    bitrate_kbps: u32,
    d3d_manager: Option<&IMFDXGIDeviceManager>,
) -> Result<
    (
        IMFTransform,
        Option<IMFMediaEventGenerator>,
        bool,
        bool,
        bool,
        String,
    ),
    String,
> {
    let subtype = match codec {
        VideoCodec::Hevc => MFVideoFormat_HEVC,
        VideoCodec::H264 => MFVideoFormat_H264,
    };
    let output_filter = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: subtype,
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
        return Err(format!("no matching {} MFT found", codec.as_str()));
    }

    let mut chosen = None;
    let mut last_err = format!("no usable {} MFT", codec.as_str());

    let slice = std::slice::from_raw_parts_mut(activates_ptr, count as usize);
    for slot in slice.iter_mut() {
        if chosen.is_some() {
            let _ = slot.take();
            continue;
        }
        let Some(activate) = slot.take() else {
            continue;
        };
        let name =
            read_friendly_name(&activate).unwrap_or_else(|| format!("Windows {} MFT", codec.as_str()));
        match activate_and_configure(&activate, codec, width, height, fps, bitrate_kbps, d3d_manager) {
            Ok((transform, event_gen, is_async, provides_samples, d3d11_bound)) => {
                chosen = Some((
                    transform,
                    event_gen,
                    is_async,
                    provides_samples,
                    d3d11_bound,
                    name,
                ));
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

unsafe fn apply_codec_api_settings(transform: &IMFTransform, fps: u32, mean_bps: u32, max_bps: u32) {
    if let Ok(codec_api) = transform.cast::<ICodecAPI>() {
        let _ = codec_api.SetValue(&CODECAPI_AVLOW_LATENCY_MODE, &VARIANT::from(true));
        let _ = codec_api.SetValue(
            &CODECAPI_AVENC_MPV_DEFAULT_B_PICTURE_COUNT,
            &VARIANT::from(0u32),
        );
        // Long GOP (30s) eliminates periodic 2s IDR spikes over lossless WebSocket transport.
        let _ = codec_api.SetValue(
            &CODECAPI_AVENC_MPV_GOP_SIZE,
            &VARIANT::from((fps * 30).max(300)),
        );
        // Prefer Peak-Constrained VBR (or CBR fallback) so high-bitrate LAN targets (35-65 Mbps)
        // aren't artificially capped by quality-mode heuristics.
        if codec_api
            .SetValue(
                &CODECAPI_AVENC_COMMON_RATE_CONTROL_MODE,
                &VARIANT::from(E_AVENC_COMMON_RATECONTROL_PEAK_VBR),
            )
            .is_err()
        {
            let _ = codec_api.SetValue(
                &CODECAPI_AVENC_COMMON_RATE_CONTROL_MODE,
                &VARIANT::from(E_AVENC_COMMON_RATECONTROL_CBR),
            );
        }
        let _ = codec_api.SetValue(
            &CODECAPI_AVENC_COMMON_MEAN_BIT_RATE,
            &VARIANT::from(mean_bps),
        );
        let _ = codec_api.SetValue(&CODECAPI_AVEncCommonMaxBitRate, &VARIANT::from(max_bps));
        // 0 = fastest / lowest latency (per Microsoft Codecapi.h: 0=fastest, 100=slowest/highest quality).
        let _ = codec_api.SetValue(&CODECAPI_AVEncCommonQualityVsSpeed, &VARIANT::from(0u32));
    }
}

unsafe fn activate_and_configure(
    activate: &IMFActivate,
    codec: VideoCodec,
    width: u32,
    height: u32,
    fps: u32,
    bitrate_kbps: u32,
    d3d_manager: Option<&IMFDXGIDeviceManager>,
) -> Result<(IMFTransform, Option<IMFMediaEventGenerator>, bool, bool, bool), String> {
    let transform: IMFTransform = activate
        .ActivateObject()
        .map_err(|e| format!("ActivateObject: {e}"))?;

    let mut is_async = false;
    let mut d3d11_aware = false;
    if let Ok(attrs) = transform.GetAttributes() {
        if attrs.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0 {
            let _ = attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1);
            is_async = true;
        }
        if attrs.GetUINT32(&MF_SA_D3D11_AWARE).unwrap_or(0) != 0 {
            d3d11_aware = true;
        }
    }

    let mut d3d11_bound = false;
    if d3d11_aware {
        if let Some(mgr) = d3d_manager {
            if transform
                .ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, mgr.as_raw() as usize)
                .is_ok()
            {
                d3d11_bound = true;
            }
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

    let clamped_kbps = bitrate_kbps.clamp(300, 100_000);
    let mean_bps = clamped_kbps * 1000;
    let max_bps = clamped_kbps.saturating_mul(1500).min(120_000_000);

    apply_codec_api_settings(&transform, fps, mean_bps, max_bps);

    let frame_size = ((width as u64) << 32) | (height as u64);
    let frame_rate = ((fps as u64) << 32) | 1u64;
    let subtype = match codec {
        VideoCodec::Hevc => MFVideoFormat_HEVC,
        VideoCodec::H264 => MFVideoFormat_H264,
    };

    let out_type = MFCreateMediaType().map_err(|e| format!("MFCreateMediaType out: {e}"))?;
    out_type
        .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
        .map_err(|e| e.to_string())?;
    out_type
        .SetGUID(&MF_MT_SUBTYPE, &subtype)
        .map_err(|e| e.to_string())?;
    out_type
        .SetUINT32(&MF_MT_AVG_BITRATE, mean_bps)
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

    if codec == VideoCodec::H264 {
        let _ = out_type.SetUINT32(&MF_MT_MPEG2_PROFILE, E_AVENC_H264_VPROFILE_HIGH);
        if transform.SetOutputType(0, &out_type, 0).is_err() {
            let _ = out_type.SetUINT32(&MF_MT_MPEG2_PROFILE, E_AVENC_H264_VPROFILE_MAIN);
            transform
                .SetOutputType(0, &out_type, 0)
                .map_err(|e| format!("SetOutputType(H264): {e}"))?;
        }
    } else {
        transform
            .SetOutputType(0, &out_type, 0)
            .map_err(|e| format!("SetOutputType(HEVC): {e}"))?;
    }

    let in_type = MFCreateMediaType().map_err(|e| format!("MFCreateMediaType in: {e}"))?;
    in_type
        .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
        .map_err(|e| e.to_string())?;
    in_type
        .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)
        .map_err(|e| e.to_string())?;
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

    // Re-apply ICodecAPI settings AFTER media type negotiation because several NVIDIA/Intel MFTs
    // reset rate-control & low-latency parameters during SetOutputType/SetInputType.
    apply_codec_api_settings(&transform, fps, mean_bps, max_bps);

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

    Ok((transform, event_gen, is_async, provides_samples, d3d11_bound))
}

fn create_dxgi_sample(
    nv12_tex: &ID3D11Texture2D,
    timestamp_100ns: i64,
    duration_100ns: i64,
) -> Result<IMFSample, String> {
    unsafe {
        let sample = MFCreateSample().map_err(|e| format!("MFCreateSample: {e}"))?;
        let buffer: IMFMediaBuffer =
            MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, nv12_tex, 0, false)
                .map_err(|e| format!("MFCreateDXGISurfaceBuffer: {e}"))?;
        sample
            .AddBuffer(&buffer)
            .map_err(|e| format!("AddBuffer(DXGI): {e}"))?;
        sample
            .SetSampleTime(timestamp_100ns)
            .map_err(|e| format!("SetSampleTime: {e}"))?;
        sample
            .SetSampleDuration(duration_100ns)
            .map_err(|e| format!("SetSampleDuration: {e}"))?;
        Ok(sample)
    }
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
