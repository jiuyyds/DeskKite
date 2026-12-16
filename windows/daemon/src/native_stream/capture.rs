use std::ptr::null_mut;
use std::time::{Duration, Instant};

use tracing::warn;
use windows::core::{Interface, HRESULT};
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
    D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_ACCESS_LOST,
    DXGI_ERROR_INVALID_CALL, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, OpenInputDesktop, SetThreadDesktop, DESKTOP_ACCESS_FLAGS, DESKTOP_CONTROL_FLAGS,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SetProcessDPIAware, SM_CXSCREEN, SM_CYSCREEN,
};

/// Ensures physical pixel metrics and GDI fallback capture respect true monitor resolution
/// on 125%/150%+ DPI-scaled displays.
pub fn enable_per_monitor_dpi_awareness() {
    unsafe {
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_err() {
            let _ = SetProcessDPIAware();
        }
    }
}

const DESKTOP_READOBJECTS_FLAG: u32 = 0x0001;
const DESKTOP_SWITCHDESKTOP_FLAG: u32 = 0x0100;

fn attach_to_input_desktop() {
    if std::env::var_os("FREEDESK_NO_DESKTOP_SWITCH").is_some() {
        return;
    }
    unsafe {
        if let Ok(hdesk) = OpenInputDesktop(
            DESKTOP_CONTROL_FLAGS(0),
            false,
            DESKTOP_ACCESS_FLAGS(DESKTOP_READOBJECTS_FLAG | DESKTOP_SWITCHDESKTOP_FLAG),
        ) {
            let _ = SetThreadDesktop(hdesk);
            let _ = CloseDesktop(hdesk);
        }
    }
}

/// Physical pixel rectangle of a display or virtual desktop in Windows virtual-screen coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CaptureRect {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

impl CaptureRect {
    pub fn is_valid(self) -> bool {
        self.width > 0 && self.height > 0
    }
}

pub struct DesktopCapturer {
    device: Option<ID3D11Device>,
    context: Option<ID3D11DeviceContext>,
    duplication: Option<IDXGIOutputDuplication>,
    staging: Option<ID3D11Texture2D>,
    gpu_frame: Option<ID3D11Texture2D>,
    dxgi_width: u32,
    dxgi_height: u32,
    desktop_left: i32,
    desktop_top: i32,
    desktop_width: i32,
    desktop_height: i32,
    width: u32,
    height: u32,
    has_valid_frame: bool,
    has_gpu_frame: bool,
    device_generation: u64,
    last_dxgi_retry: Instant,
    logged_fallback: bool,
    buf: Vec<u8>,
}

pub struct CapturedFrame<'a> {
    pub width: u32,
    pub height: u32,
    pub bgra: &'a [u8],
}

impl DesktopCapturer {
    pub fn new() -> Self {
        let mut cap = Self {
            device: None,
            context: None,
            duplication: None,
            staging: None,
            gpu_frame: None,
            dxgi_width: 0,
            dxgi_height: 0,
            desktop_left: 0,
            desktop_top: 0,
            desktop_width: 0,
            desktop_height: 0,
            width: 0,
            height: 0,
            has_valid_frame: false,
            has_gpu_frame: false,
            device_generation: 0,
            last_dxgi_retry: Instant::now() - Duration::from_secs(5),
            logged_fallback: false,
            buf: Vec::new(),
        };
        let _ = cap.init_dxgi();
        cap
    }

    pub fn d3d11_device(&self) -> Option<&ID3D11Device> {
        self.device.as_ref()
    }

    pub fn device_generation(&self) -> u64 {
        self.device_generation
    }

    pub fn last_gpu_texture(&self) -> Option<(&ID3D11Texture2D, u32, u32)> {
        if self.has_gpu_frame && self.dxgi_width > 0 && self.dxgi_height > 0 {
            self.gpu_frame
                .as_ref()
                .map(|t| (t, self.dxgi_width, self.dxgi_height))
        } else {
            None
        }
    }

    pub fn dimensions(&self) -> (u32, u32) {
        if self.width > 0 && self.height > 0 {
            (self.width, self.height)
        } else {
            let (w, h) = query_primary_screen_size();
            (w.max(640) as u32, h.max(360) as u32)
        }
    }

    pub fn desktop_rect(&self) -> CaptureRect {
        if self.desktop_width > 0 && self.desktop_height > 0 {
            CaptureRect {
                left: self.desktop_left,
                top: self.desktop_top,
                width: self.desktop_width,
                height: self.desktop_height,
            }
        } else {
            let (w, h) = query_primary_screen_size();
            CaptureRect {
                left: 0,
                top: 0,
                width: w.max(0),
                height: h.max(0),
            }
        }
    }

    fn init_dxgi(&mut self) -> Result<(), String> {
        attach_to_input_desktop();
        self.last_dxgi_retry = Instant::now();
        self.duplication = None;
        self.staging = None;
        self.gpu_frame = None;
        self.device = None;
        self.context = None;
        self.has_gpu_frame = false;

        unsafe {
            let mut device: Option<ID3D11Device> = None;
            let mut context: Option<ID3D11DeviceContext> = None;

            let video_flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
            if D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE(null_mut()),
                video_flags,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .is_err()
            {
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_HARDWARE,
                    HMODULE(null_mut()),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
                .map_err(|e| format!("D3D11CreateDevice: {e}"))?;
            }

            let device = device.ok_or_else(|| "no ID3D11Device returned".to_string())?;
            let context = context.ok_or_else(|| "no ID3D11DeviceContext returned".to_string())?;

            if let Ok(mt) = device.cast::<ID3D11Multithread>() {
                let _ = mt.SetMultithreadProtected(true);
            }

            let dxgi_device: IDXGIDevice = device
                .cast()
                .map_err(|e| format!("cast IDXGIDevice: {e}"))?;
            let adapter = dxgi_device
                .GetAdapter()
                .map_err(|e| format!("GetAdapter: {e}"))?;

            // Prefer the primary desktop output (DesktopCoordinates origin at 0,0) on multi-monitor setups,
            // falling back to the first attached output if none starts at (0,0).
            let mut chosen_output = None;
            let mut chosen_rect = RECT::default();
            let mut idx = 0u32;
            while let Ok(candidate) = adapter.EnumOutputs(idx) {
                idx += 1;
                if let Ok(out_desc) = candidate.GetDesc() {
                    if !out_desc.AttachedToDesktop.as_bool() {
                        continue;
                    }
                    let rc = out_desc.DesktopCoordinates;
                    let is_primary = rc.left == 0 && rc.top == 0;
                    if chosen_output.is_none() || is_primary {
                        chosen_rect = rc;
                        chosen_output = Some(candidate);
                        if is_primary {
                            break;
                        }
                    }
                } else if chosen_output.is_none() {
                    chosen_output = Some(candidate);
                }
            }
            let output = match chosen_output {
                Some(o) => o,
                None => adapter
                    .EnumOutputs(0)
                    .map_err(|e| format!("EnumOutputs(0): {e}"))?,
            };
            let output1: IDXGIOutput1 = output
                .cast()
                .map_err(|e| format!("cast IDXGIOutput1: {e}"))?;

            let duplication = output1
                .DuplicateOutput(&device)
                .map_err(|e| format!("DuplicateOutput: {e}"))?;

            let desc = duplication.GetDesc();
            let width = desc.ModeDesc.Width;
            let height = desc.ModeDesc.Height;
            let rect_w = chosen_rect.right - chosen_rect.left;
            let rect_h = chosen_rect.bottom - chosen_rect.top;

            let tex_desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };

            let mut staging: Option<ID3D11Texture2D> = None;
            device
                .CreateTexture2D(&tex_desc, None, Some(&mut staging))
                .map_err(|e| format!("CreateTexture2D staging: {e}"))?;

            let gpu_tex_desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut gpu_frame: Option<ID3D11Texture2D> = None;
            let _ = device.CreateTexture2D(&gpu_tex_desc, None, Some(&mut gpu_frame));

            self.device = Some(device);
            self.context = Some(context);
            self.duplication = Some(duplication);
            self.staging = staging;
            self.gpu_frame = gpu_frame;
            self.dxgi_width = width;
            self.dxgi_height = height;
            self.device_generation = self.device_generation.wrapping_add(1);
            if rect_w > 0 && rect_h > 0 {
                self.desktop_left = chosen_rect.left;
                self.desktop_top = chosen_rect.top;
                self.desktop_width = rect_w;
                self.desktop_height = rect_h;
            } else {
                self.desktop_left = 0;
                self.desktop_top = 0;
                self.desktop_width = width as i32;
                self.desktop_height = height as i32;
            }
            self.width = width;
            self.height = height;
            self.has_valid_frame = false;
            self.has_gpu_frame = false;
            self.buf.resize((width * height * 4) as usize, 0);
            Ok(())
        }
    }

    fn gdi_or_standby_fallback(&mut self) -> Result<Option<CapturedFrame<'_>>, String> {
        match self.capture_gdi() {
            Ok(_) => {
                self.logged_fallback = false;
                Ok(self.last_frame())
            }
            Err(err) => {
                if !self.logged_fallback {
                    warn!(
                        "Desktop capture unavailable ({err}); streaming standby frame until desktop is active"
                    );
                    self.logged_fallback = true;
                }
                let (w, h) = self.dimensions();
                let expected = (w as usize) * (h as usize) * 4;
                self.width = w;
                self.height = h;
                if self.buf.len() < expected {
                    self.buf.resize(expected, 0);
                }
                Ok(None)
            }
        }
    }

    /// Captures the next desktop frame.
    /// When `gpu_only` is true and DXGI has a VRAM target texture, the frame is blitted purely
    /// GPU->GPU with zero staging readback or CPU memcpy.
    /// Loops over cursor-only DXGI wakeups within the `timeout_ms` budget so mouse motion never
    /// causes spurious missed frames.
    pub fn capture_frame_ex(
        &mut self,
        timeout_ms: u32,
        gpu_only: bool,
    ) -> Result<Option<(u32, u32)>, String> {
        if self.duplication.is_none() && self.last_dxgi_retry.elapsed() >= Duration::from_secs(1) {
            let _ = self.init_dxgi();
        }

        if self.duplication.is_none() || self.context.is_none() || self.staging.is_none() {
            self.has_gpu_frame = false;
            return Ok(self.gdi_or_standby_fallback()?.map(|f| (f.width, f.height)));
        }

        let wait_budget = if !self.has_valid_frame {
            timeout_ms.max(100)
        } else {
            timeout_ms
        };
        let deadline = Instant::now() + Duration::from_millis(wait_budget as u64);

        loop {
            let remaining_ms = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .min(u32::MAX as u128) as u32;

            let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource: Option<IDXGIResource> = None;

            let acquire_res = unsafe {
                self.duplication
                    .as_ref()
                    .expect("checked duplication")
                    .AcquireNextFrame(remaining_ms, &mut frame_info, &mut resource)
            };

            match acquire_res {
                Ok(()) => {}
                Err(e) => {
                    let code: HRESULT = e.code();
                    if code == DXGI_ERROR_WAIT_TIMEOUT {
                        if !self.has_valid_frame {
                            self.has_gpu_frame = false;
                            return Ok(self.gdi_or_standby_fallback()?.map(|f| (f.width, f.height)));
                        }
                        return Ok(None);
                    }
                    if code == DXGI_ERROR_ACCESS_LOST || code == DXGI_ERROR_INVALID_CALL {
                        self.duplication = None;
                        self.has_gpu_frame = false;
                        if self.init_dxgi().is_ok() {
                            return Ok(None);
                        }
                        return Ok(self.gdi_or_standby_fallback()?.map(|f| (f.width, f.height)));
                    }
                    self.duplication = None;
                    self.has_gpu_frame = false;
                    return Ok(self.gdi_or_standby_fallback()?.map(|f| (f.width, f.height)));
                }
            }

            // Skip redundant copy when DXGI wakes up solely for hardware cursor movement,
            // and keep waiting within the remaining frame budget instead of stalling a full frame.
            if frame_info.LastPresentTime == 0
                && frame_info.AccumulatedFrames == 0
                && self.has_valid_frame
            {
                unsafe {
                    if let Some(dup) = self.duplication.as_ref() {
                        let _ = dup.ReleaseFrame();
                    }
                }
                if Instant::now() >= deadline {
                    return Ok(None);
                }
                continue;
            }

            let use_gpu_fastpath = gpu_only && self.gpu_frame.is_some();
            let copy_res = {
                let context = self.context.as_ref().expect("checked context");
                let staging = self.staging.as_ref().expect("checked staging");
                let gpu_target = self.gpu_frame.as_ref();
                (|| -> Result<(), String> {
                    let res = resource.ok_or_else(|| "missing IDXGIResource".to_string())?;
                    let src_tex: ID3D11Texture2D = res
                        .cast()
                        .map_err(|e| format!("cast frame ID3D11Texture2D: {e}"))?;

                    unsafe {
                        if let Some(gpu_tex) = gpu_target {
                            context.CopyResource(gpu_tex, &src_tex);
                        }
                        self.width = self.dxgi_width;
                        self.height = self.dxgi_height;

                        if !use_gpu_fastpath {
                            context.CopyResource(staging, &src_tex);
                            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                            context
                                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                                .map_err(|e| format!("Map staging: {e}"))?;

                            let w = self.dxgi_width as usize;
                            let h = self.dxgi_height as usize;
                            let row_bytes = w * 4;
                            let pitch = mapped.RowPitch as usize;
                            let src_ptr = mapped.pData as *const u8;

                            self.buf.resize(h * row_bytes, 0);
                            if pitch == row_bytes {
                                std::ptr::copy_nonoverlapping(
                                    src_ptr,
                                    self.buf.as_mut_ptr(),
                                    h * row_bytes,
                                );
                            } else {
                                for y in 0..h {
                                    std::ptr::copy_nonoverlapping(
                                        src_ptr.add(y * pitch),
                                        self.buf.as_mut_ptr().add(y * row_bytes),
                                        row_bytes,
                                    );
                                }
                            }
                            context.Unmap(staging, 0);
                        }
                    }
                    Ok(())
                })()
            };

            unsafe {
                if let Some(dup) = self.duplication.as_ref() {
                    let _ = dup.ReleaseFrame();
                }
            }

            copy_res?;
            self.has_valid_frame = true;
            self.has_gpu_frame = self.gpu_frame.is_some();
            self.logged_fallback = false;
            return Ok(Some((self.width, self.height)));
        }
    }

    /// Reads back the latest GPU texture into CPU `self.buf` if needed when falling back to CPU encoding.
    pub fn ensure_cpu_frame_from_gpu(&mut self) -> Option<CapturedFrame<'_>> {
        if self.has_gpu_frame {
            if let (Some(context), Some(staging), Some(gpu_tex)) = (
                self.context.as_ref(),
                self.staging.as_ref(),
                self.gpu_frame.as_ref(),
            ) {
                unsafe {
                    context.CopyResource(staging, gpu_tex);
                    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                    if context
                        .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                        .is_ok()
                    {
                        let w = self.dxgi_width as usize;
                        let h = self.dxgi_height as usize;
                        let row_bytes = w * 4;
                        let pitch = mapped.RowPitch as usize;
                        let src_ptr = mapped.pData as *const u8;
                        self.buf.resize(h * row_bytes, 0);
                        if pitch == row_bytes {
                            std::ptr::copy_nonoverlapping(
                                src_ptr,
                                self.buf.as_mut_ptr(),
                                h * row_bytes,
                            );
                        } else {
                            for y in 0..h {
                                std::ptr::copy_nonoverlapping(
                                    src_ptr.add(y * pitch),
                                    self.buf.as_mut_ptr().add(y * row_bytes),
                                    row_bytes,
                                );
                            }
                        }
                        context.Unmap(staging, 0);
                    }
                }
            }
        }
        self.last_frame()
    }

    pub fn last_frame(&self) -> Option<CapturedFrame<'_>> {
        let expected = (self.width as usize) * (self.height as usize) * 4;
        if self.width == 0 || self.height == 0 || self.buf.len() < expected {
            return None;
        }
        Some(CapturedFrame {
            width: self.width,
            height: self.height,
            bgra: &self.buf[..expected],
        })
    }

    fn capture_gdi(&mut self) -> Result<CapturedFrame<'_>, String> {
        attach_to_input_desktop();
        let (w, h) = query_primary_screen_size();
        if w <= 0 || h <= 0 {
            return Err("invalid screen dimensions".to_string());
        }
        let wu = w as u32;
        let hu = h as u32;
        let expected = (wu as usize) * (hu as usize) * 4;
        let mut tmp_buf = vec![0u8; expected];

        unsafe {
            let screen_dc = GetDC(None);
            if screen_dc.is_invalid() {
                return Err(format!("GetDC(NULL) failed: {}", std::io::Error::last_os_error()));
            }
            let mem_dc = CreateCompatibleDC(screen_dc);
            if mem_dc.is_invalid() {
                let err = std::io::Error::last_os_error();
                let _ = ReleaseDC(None, screen_dc);
                return Err(format!("CreateCompatibleDC failed: {err}"));
            }
            let bmp = CreateCompatibleBitmap(screen_dc, w, h);
            if bmp.is_invalid() {
                let err = std::io::Error::last_os_error();
                let _ = DeleteDC(mem_dc);
                let _ = ReleaseDC(None, screen_dc);
                return Err(format!("CreateCompatibleBitmap failed: {err}"));
            }

            let old = SelectObject(mem_dc, bmp);
            let blt_ok = BitBlt(mem_dc, 0, 0, w, h, screen_dc, 0, 0, SRCCOPY);
            let _ = SelectObject(mem_dc, old);

            if blt_ok.is_err() {
                let err = std::io::Error::last_os_error();
                let _ = DeleteObject(bmp);
                let _ = DeleteDC(mem_dc);
                let _ = ReleaseDC(None, screen_dc);
                return Err(format!("BitBlt failed: {err}"));
            }

            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };

            let scanlines = GetDIBits(
                mem_dc,
                bmp,
                0,
                hu,
                Some(tmp_buf.as_mut_ptr() as *mut _),
                &mut bmi,
                DIB_RGB_COLORS,
            );

            let err = std::io::Error::last_os_error();
            let _ = DeleteObject(bmp);
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);

            if scanlines == 0 {
                return Err(format!("GetDIBits failed: {err}"));
            }
        }

        let _ = RECT::default();
        self.desktop_left = 0;
        self.desktop_top = 0;
        self.desktop_width = w;
        self.desktop_height = h;
        self.width = wu;
        self.height = hu;
        self.buf = tmp_buf;
        self.has_valid_frame = true;
        Ok(CapturedFrame {
            width: self.width,
            height: self.height,
            bgra: &self.buf,
        })
    }
}

fn query_primary_screen_size() -> (i32, i32) {
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}
