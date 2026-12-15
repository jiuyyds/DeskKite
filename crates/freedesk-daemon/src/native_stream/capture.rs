use std::ptr::null_mut;
use std::time::{Duration, Instant};

use tracing::warn;
use windows::core::{Interface, HRESULT};
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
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
    dxgi_width: u32,
    dxgi_height: u32,
    desktop_left: i32,
    desktop_top: i32,
    desktop_width: i32,
    desktop_height: i32,
    width: u32,
    height: u32,
    has_valid_frame: bool,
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
            dxgi_width: 0,
            dxgi_height: 0,
            desktop_left: 0,
            desktop_top: 0,
            desktop_width: 0,
            desktop_height: 0,
            width: 0,
            height: 0,
            has_valid_frame: false,
            last_dxgi_retry: Instant::now() - Duration::from_secs(5),
            logged_fallback: false,
            buf: Vec::new(),
        };
        let _ = cap.init_dxgi();
        cap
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
        self.device = None;
        self.context = None;

        unsafe {
            let mut device: Option<ID3D11Device> = None;
            let mut context: Option<ID3D11DeviceContext> = None;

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

            let device = device.ok_or_else(|| "no ID3D11Device returned".to_string())?;
            let context = context.ok_or_else(|| "no ID3D11DeviceContext returned".to_string())?;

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

            self.device = Some(device);
            self.context = Some(context);
            self.duplication = Some(duplication);
            self.staging = staging;
            self.dxgi_width = width;
            self.dxgi_height = height;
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

    pub fn capture_frame(&mut self, timeout_ms: u32) -> Result<Option<CapturedFrame<'_>>, String> {
        if self.duplication.is_none() && self.last_dxgi_retry.elapsed() >= Duration::from_secs(1) {
            let _ = self.init_dxgi();
        }

        if self.duplication.is_none() || self.context.is_none() || self.staging.is_none() {
            return self.gdi_or_standby_fallback();
        }

        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;

        let wait_ms = if !self.has_valid_frame {
            timeout_ms.max(100)
        } else {
            timeout_ms
        };
        let acquire_res = unsafe {
            self.duplication
                .as_ref()
                .expect("checked duplication")
                .AcquireNextFrame(wait_ms, &mut frame_info, &mut resource)
        };

        match acquire_res {
            Ok(()) => {}
            Err(e) => {
                let code: HRESULT = e.code();
                if code == DXGI_ERROR_WAIT_TIMEOUT {
                    if !self.has_valid_frame {
                        return self.gdi_or_standby_fallback();
                    }
                    return Ok(None);
                }
                if code == DXGI_ERROR_ACCESS_LOST || code == DXGI_ERROR_INVALID_CALL {
                    self.duplication = None;
                    if self.init_dxgi().is_ok() {
                        return Ok(None);
                    }
                    return self.gdi_or_standby_fallback();
                }
                self.duplication = None;
                return self.gdi_or_standby_fallback();
            }
        }

        // Skip redundant GPU->CPU copy when DXGI wakes up solely for hardware cursor movement.
        if frame_info.LastPresentTime == 0 && frame_info.AccumulatedFrames == 0 && self.has_valid_frame {
            unsafe {
                if let Some(dup) = self.duplication.as_ref() {
                    let _ = dup.ReleaseFrame();
                }
            }
            return Ok(None);
        }

        let copy_res = {
            let context = self.context.as_ref().expect("checked context");
            let staging = self.staging.as_ref().expect("checked staging");
            (|| -> Result<(), String> {
                let res = resource.ok_or_else(|| "missing IDXGIResource".to_string())?;
                let src_tex: ID3D11Texture2D = res
                    .cast()
                    .map_err(|e| format!("cast frame ID3D11Texture2D: {e}"))?;

                unsafe {
                    context.CopyResource(staging, &src_tex);
                    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                    context
                        .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                        .map_err(|e| format!("Map staging: {e}"))?;

                    let w = self.dxgi_width as usize;
                    let h = self.dxgi_height as usize;
                    self.width = self.dxgi_width;
                    self.height = self.dxgi_height;
                    let row_bytes = w * 4;
                    let pitch = mapped.RowPitch as usize;
                    let src_ptr = mapped.pData as *const u8;

                    self.buf.resize(h * row_bytes, 0);
                    if pitch == row_bytes {
                        std::ptr::copy_nonoverlapping(src_ptr, self.buf.as_mut_ptr(), h * row_bytes);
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
        self.logged_fallback = false;
        Ok(Some(CapturedFrame {
            width: self.width,
            height: self.height,
            bgra: &self.buf,
        }))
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

/// Computes an even encoding target resolution that fits within `max_w x max_h`
/// while preserving source aspect ratio and avoiding upscaling.
pub fn compute_scaled_dimensions(src_w: u32, src_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let sw = src_w.max(2);
    let sh = src_h.max(2);
    let mw = max_w.max(2);
    let mh = max_h.max(2);

    let scale_w = mw as f64 / sw as f64;
    let scale_h = mh as f64 / sh as f64;
    let scale = scale_w.min(scale_h).min(1.0);

    let mut dw = ((sw as f64 * scale).round() as u32).max(2);
    let mut dh = ((sh as f64 * scale).round() as u32).max(2);
    dw &= !1;
    dh &= !1;
    (dw.max(2), dh.max(2))
}

#[inline(always)]
fn rgb_to_y(r: i32, g: i32, b: i32) -> u8 {
    // BT.709 limited-range luma matching WebCodecs / Chromium default HD color matrix
    (((47 * r + 157 * g + 16 * b + 128) >> 8) + 16).clamp(16, 235) as u8
}

#[inline(always)]
fn rgb_to_uv(r_avg: i32, g_avg: i32, b_avg: i32) -> (u8, u8) {
    // BT.709 limited-range chroma with exact neutral-gray sum (0)
    let u = (((-26 * r_avg - 86 * g_avg + 112 * b_avg + 128) >> 8) + 128).clamp(16, 240) as u8;
    let v = (((112 * r_avg - 102 * g_avg - 10 * b_avg + 128) >> 8) + 128).clamp(16, 240) as u8;
    (u, v)
}

#[inline(always)]
fn bilerp_u8(c00: u8, c01: u8, c10: u8, c11: u8, wx: i32, wy: i32) -> i32 {
    let inv_wx = 256 - wx;
    let inv_wy = 256 - wy;
    let top = (c00 as i32) * inv_wx + (c01 as i32) * wx;
    let bot = (c10 as i32) * inv_wx + (c11 as i32) * wx;
    (top * inv_wy + bot * wy + 32_768) >> 16
}

/// Fused 1:1 sequential fast-path or center-aligned bilinear downscale + BT.709 limited-range BGRA -> NV12.
/// Both `dst_w` and `dst_h` must be positive even numbers.
pub fn bgra_to_nv12_scaled(
    src_bgra: &[u8],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    out_nv12: &mut Vec<u8>,
) {
    let sw = src_w as usize;
    let sh = src_h as usize;
    let dw = (dst_w as usize) & !1;
    let dh = (dst_h as usize) & !1;
    let src_stride = sw * 4;
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 || src_bgra.len() < sh * src_stride {
        out_nv12.clear();
        return;
    }

    let y_size = dw * dh;
    let uv_size = y_size / 2;
    out_nv12.resize(y_size + uv_size, 0);

    let (y_plane, uv_plane) = out_nv12.split_at_mut(y_size);

    // 1:1 native fast-path: sequential 8-byte chunks, zero index indirection or scaling math.
    if sw == dw && sh == dh {
        for dy_pair in 0..(dh / 2) {
            let dy = dy_pair * 2;
            let row0 = &src_bgra[dy * src_stride..(dy + 1) * src_stride];
            let row1 = &src_bgra[(dy + 1) * src_stride..(dy + 2) * src_stride];
            let (y_row0, y_row1) = y_plane[dy * dw..(dy + 2) * dw].split_at_mut(dw);
            let uv_row = &mut uv_plane[dy_pair * dw..(dy_pair + 1) * dw];

            for (((p0, p1), (y0, y1)), uv) in row0
                .chunks_exact(8)
                .zip(row1.chunks_exact(8))
                .zip(y_row0.chunks_exact_mut(2).zip(y_row1.chunks_exact_mut(2)))
                .zip(uv_row.chunks_exact_mut(2))
            {
                let (b00, g00, r00) = (p0[0] as i32, p0[1] as i32, p0[2] as i32);
                let (b01, g01, r01) = (p0[4] as i32, p0[5] as i32, p0[6] as i32);
                let (b10, g10, r10) = (p1[0] as i32, p1[1] as i32, p1[2] as i32);
                let (b11, g11, r11) = (p1[4] as i32, p1[5] as i32, p1[6] as i32);

                y0[0] = rgb_to_y(r00, g00, b00);
                y0[1] = rgb_to_y(r01, g01, b01);
                y1[0] = rgb_to_y(r10, g10, b10);
                y1[1] = rgb_to_y(r11, g11, b11);

                let (u, v) = rgb_to_uv(
                    (r00 + r01 + r10 + r11 + 2) >> 2,
                    (g00 + g01 + g10 + g11 + 2) >> 2,
                    (b00 + b01 + b10 + b11 + 2) >> 2,
                );
                uv[0] = u;
                uv[1] = v;
            }
        }
        return;
    }

    // Center-aligned 8-bit fixed-point bilinear coordinates: ((dx + 0.5) * sw / dw - 0.5)
    let max_x_fp = (sw - 1) * 256;
    let max_y_fp = (sh - 1) * 256;
    let mut x_taps: Vec<(usize, usize, i32)> = Vec::with_capacity(dw);
    for dx in 0..dw {
        let pos_fp = (((2 * dx + 1) * sw * 256) / (2 * dw))
            .saturating_sub(128)
            .min(max_x_fp);
        let sx0 = pos_fp >> 8;
        let sx1 = (sx0 + 1).min(sw - 1);
        let wx = (pos_fp & 255) as i32;
        x_taps.push((sx0 * 4, sx1 * 4, wx));
    }

    for dy_pair in 0..(dh / 2) {
        let dy0 = dy_pair * 2;
        let dy1 = dy0 + 1;

        let y0_fp = (((2 * dy0 + 1) * sh * 256) / (2 * dh))
            .saturating_sub(128)
            .min(max_y_fp);
        let sy0_a = y0_fp >> 8;
        let sy0_b = (sy0_a + 1).min(sh - 1);
        let wy0 = (y0_fp & 255) as i32;

        let y1_fp = (((2 * dy1 + 1) * sh * 256) / (2 * dh))
            .saturating_sub(128)
            .min(max_y_fp);
        let sy1_a = y1_fp >> 8;
        let sy1_b = (sy1_a + 1).min(sh - 1);
        let wy1 = (y1_fp & 255) as i32;

        let r0a = &src_bgra[sy0_a * src_stride..(sy0_a + 1) * src_stride];
        let r0b = &src_bgra[sy0_b * src_stride..(sy0_b + 1) * src_stride];
        let r1a = &src_bgra[sy1_a * src_stride..(sy1_a + 1) * src_stride];
        let r1b = &src_bgra[sy1_b * src_stride..(sy1_b + 1) * src_stride];

        let (y_row0, y_row1) = y_plane[dy0 * dw..(dy0 + 2) * dw].split_at_mut(dw);
        let uv_row = &mut uv_plane[dy_pair * dw..(dy_pair + 1) * dw];

        for dx_pair in 0..(dw / 2) {
            let dx0 = dx_pair * 2;
            let dx1 = dx0 + 1;
            let (ox0a, ox0b, wx0) = x_taps[dx0];
            let (ox1a, ox1b, wx1) = x_taps[dx1];

            let b00 = bilerp_u8(r0a[ox0a], r0a[ox0b], r0b[ox0a], r0b[ox0b], wx0, wy0);
            let g00 = bilerp_u8(r0a[ox0a + 1], r0a[ox0b + 1], r0b[ox0a + 1], r0b[ox0b + 1], wx0, wy0);
            let r00 = bilerp_u8(r0a[ox0a + 2], r0a[ox0b + 2], r0b[ox0a + 2], r0b[ox0b + 2], wx0, wy0);

            let b01 = bilerp_u8(r0a[ox1a], r0a[ox1b], r0b[ox1a], r0b[ox1b], wx1, wy0);
            let g01 = bilerp_u8(r0a[ox1a + 1], r0a[ox1b + 1], r0b[ox1a + 1], r0b[ox1b + 1], wx1, wy0);
            let r01 = bilerp_u8(r0a[ox1a + 2], r0a[ox1b + 2], r0b[ox1a + 2], r0b[ox1b + 2], wx1, wy0);

            let b10 = bilerp_u8(r1a[ox0a], r1a[ox0b], r1b[ox0a], r1b[ox0b], wx0, wy1);
            let g10 = bilerp_u8(r1a[ox0a + 1], r1a[ox0b + 1], r1b[ox0a + 1], r1b[ox0b + 1], wx0, wy1);
            let r10 = bilerp_u8(r1a[ox0a + 2], r1a[ox0b + 2], r1b[ox0a + 2], r1b[ox0b + 2], wx0, wy1);

            let b11 = bilerp_u8(r1a[ox1a], r1a[ox1b], r1b[ox1a], r1b[ox1b], wx1, wy1);
            let g11 = bilerp_u8(r1a[ox1a + 1], r1a[ox1b + 1], r1b[ox1a + 1], r1b[ox1b + 1], wx1, wy1);
            let r11 = bilerp_u8(r1a[ox1a + 2], r1a[ox1b + 2], r1b[ox1a + 2], r1b[ox1b + 2], wx1, wy1);

            y_row0[dx0] = rgb_to_y(r00, g00, b00);
            y_row0[dx1] = rgb_to_y(r01, g01, b01);
            y_row1[dx0] = rgb_to_y(r10, g10, b10);
            y_row1[dx1] = rgb_to_y(r11, g11, b11);

            let (u, v) = rgb_to_uv(
                (r00 + r01 + r10 + r11 + 2) >> 2,
                (g00 + g01 + g10 + g11 + 2) >> 2,
                (b00 + b01 + b10 + b11 + 2) >> 2,
            );
            uv_row[dx0] = u;
            uv_row[dx1] = v;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_dimensions_preserving_aspect_ratio_and_even() {
        assert_eq!(compute_scaled_dimensions(2560, 1440, 1920, 1080), (1920, 1080));
        assert_eq!(compute_scaled_dimensions(1920, 1080, 1280, 720), (1280, 720));
        assert_eq!(compute_scaled_dimensions(1280, 720, 1920, 1080), (1280, 720));
    }

    #[test]
    fn converts_bgra_to_nv12_expected_size_and_luma() {
        // Pure white 4x4 BGRA -> 2x2 NV12 (downscaled box-filter path)
        let bgra = vec![255u8; 4 * 4 * 4];
        let mut nv12 = Vec::new();
        bgra_to_nv12_scaled(&bgra, 4, 4, 2, 2, &mut nv12);
        assert_eq!(nv12.len(), 2 * 2 * 3 / 2);
        assert_eq!(nv12[0], 235);
        assert_eq!(nv12[4], 128);
        assert_eq!(nv12[5], 128);
    }

    #[test]
    fn converts_bgra_1to1_fast_path_and_averages_box_downscale() {
        // 1:1 native fast-path: black 2x2 BGRA -> 2x2 NV12 (Y=16, UV=128)
        let mut black_bgra = vec![0u8; 2 * 2 * 4];
        for px in black_bgra.chunks_exact_mut(4) {
            px[3] = 255;
        }
        let mut nv12 = Vec::new();
        bgra_to_nv12_scaled(&black_bgra, 2, 2, 2, 2, &mut nv12);
        assert_eq!(nv12, vec![16, 16, 16, 16, 128, 128]);

        // Box filter downscale: alternating black/white columns in 4x2 -> 2x2 averages to mid-gray
        let mut checker = vec![0u8; 4 * 2 * 4];
        for y in 0..2 {
            for x in 0..4 {
                let idx = (y * 4 + x) * 4;
                let val = if x % 2 == 0 { 255 } else { 0 };
                checker[idx] = val;
                checker[idx + 1] = val;
                checker[idx + 2] = val;
                checker[idx + 3] = 255;
            }
        }
        bgra_to_nv12_scaled(&checker, 4, 2, 2, 2, &mut nv12);
        assert_eq!(nv12.len(), 6);
        assert!(nv12[0] > 110 && nv12[0] < 140);
    }

    #[test]
    fn bgra_to_nv12_preserves_all_four_quadrants_1to1_and_downscaled() {
        let sw = 16usize;
        let sh = 8usize;
        let mut bgra = vec![0u8; sw * sh * 4];
        for y in 0..sh {
            for x in 0..sw {
                // Distinct intensities per quadrant: TL=240, TR=170, BL=95, BR=20
                let v = match (y < sh / 2, x < sw / 2) {
                    (true, true) => 240u8,
                    (true, false) => 170u8,
                    (false, true) => 95u8,
                    (false, false) => 20u8,
                };
                let idx = (y * sw + x) * 4;
                bgra[idx] = v;
                bgra[idx + 1] = v;
                bgra[idx + 2] = v;
                bgra[idx + 3] = 255;
            }
        }

        // 1:1 path
        let mut nv12_1to1 = Vec::new();
        bgra_to_nv12_scaled(&bgra, sw as u32, sh as u32, sw as u32, sh as u32, &mut nv12_1to1);
        assert_eq!(nv12_1to1.len(), sw * sh * 3 / 2);
        let y_tl_1 = nv12_1to1[1 * sw + 2];
        let y_tr_1 = nv12_1to1[1 * sw + (sw - 2)];
        let y_bl_1 = nv12_1to1[(sh - 2) * sw + 2];
        let y_br_1 = nv12_1to1[(sh - 2) * sw + (sw - 2)];
        assert!(y_tl_1 > y_tr_1 && y_tr_1 > y_bl_1 && y_bl_1 > y_br_1);
        assert!(y_tr_1 > 140 && y_bl_1 > 80 && y_br_1 < 45);

        // Downscaled path (simulates 2K -> 1K downscale)
        let dw = 12usize;
        let dh = 6usize;
        let mut nv12_scaled = Vec::new();
        bgra_to_nv12_scaled(&bgra, sw as u32, sh as u32, dw as u32, dh as u32, &mut nv12_scaled);
        assert_eq!(nv12_scaled.len(), dw * dh * 3 / 2);
        let y_tl_s = nv12_scaled[0 * dw + 1];
        let y_tr_s = nv12_scaled[0 * dw + (dw - 2)];
        let y_bl_s = nv12_scaled[(dh - 1) * dw + 1];
        let y_br_s = nv12_scaled[(dh - 1) * dw + (dw - 2)];
        assert!(y_tl_s > y_tr_s && y_tr_s > y_bl_s && y_bl_s > y_br_s);
        assert!(y_tr_s > 140 && y_bl_s > 80 && y_br_s < 45);
    }
}
