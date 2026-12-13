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
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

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

pub struct DesktopCapturer {
    device: Option<ID3D11Device>,
    context: Option<ID3D11DeviceContext>,
    duplication: Option<IDXGIOutputDuplication>,
    staging: Option<ID3D11Texture2D>,
    dxgi_width: u32,
    dxgi_height: u32,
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
            let output = adapter
                .EnumOutputs(0)
                .map_err(|e| format!("EnumOutputs(0): {e}"))?;
            let output1: IDXGIOutput1 = output
                .cast()
                .map_err(|e| format!("cast IDXGIOutput1: {e}"))?;

            let duplication = output1
                .DuplicateOutput(&device)
                .map_err(|e| format!("DuplicateOutput: {e}"))?;

            let desc = duplication.GetDesc();
            let width = desc.ModeDesc.Width;
            let height = desc.ModeDesc.Height;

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

/// Fused nearest-neighbor downscale + BT.601 limited-range BGRA -> NV12 conversion.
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
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 {
        out_nv12.clear();
        return;
    }

    let y_size = dw * dh;
    let uv_size = y_size / 2;
    out_nv12.resize(y_size + uv_size, 0);

    let (y_plane, uv_plane) = out_nv12.split_at_mut(y_size);
    let src_stride = sw * 4;

    // Precompute horizontal source pixel byte offsets
    let mut x_offsets = Vec::with_capacity(dw);
    for dx in 0..dw {
        let sx = (dx * sw) / dw;
        x_offsets.push(sx * 4);
    }

    for dy in (0..dh).step_by(2) {
        let sy0 = (dy * sh) / dh;
        let sy1 = ((dy + 1) * sh) / dh;
        let row0 = &src_bgra[sy0 * src_stride..(sy0 + 1) * src_stride];
        let row1 = &src_bgra[sy1 * src_stride..(sy1 + 1) * src_stride];
        let (y_row0, y_row1) = y_plane[dy * dw..(dy + 2) * dw].split_at_mut(dw);
        let uv_row = &mut uv_plane[(dy / 2) * dw..((dy / 2) + 1) * dw];

        for dx_pair in 0..(dw / 2) {
            let dx0 = dx_pair * 2;
            let dx1 = dx0 + 1;
            let ox0 = x_offsets[dx0];
            let ox1 = x_offsets[dx1];

            let (b00, g00, r00) = (row0[ox0] as i32, row0[ox0 + 1] as i32, row0[ox0 + 2] as i32);
            let (b01, g01, r01) = (row0[ox1] as i32, row0[ox1 + 1] as i32, row0[ox1 + 2] as i32);
            let (b10, g10, r10) = (row1[ox0] as i32, row1[ox0 + 1] as i32, row1[ox0 + 2] as i32);
            let (b11, g11, r11) = (row1[ox1] as i32, row1[ox1 + 1] as i32, row1[ox1 + 2] as i32);

            y_row0[dx0] = (((66 * r00 + 129 * g00 + 25 * b00 + 128) >> 8) + 16).clamp(16, 235) as u8;
            y_row0[dx1] = (((66 * r01 + 129 * g01 + 25 * b01 + 128) >> 8) + 16).clamp(16, 235) as u8;
            y_row1[dx0] = (((66 * r10 + 129 * g10 + 25 * b10 + 128) >> 8) + 16).clamp(16, 235) as u8;
            y_row1[dx1] = (((66 * r11 + 129 * g11 + 25 * b11 + 128) >> 8) + 16).clamp(16, 235) as u8;

            let r_avg = (r00 + r01 + r10 + r11 + 2) >> 2;
            let g_avg = (g00 + g01 + g10 + g11 + 2) >> 2;
            let b_avg = (b00 + b01 + b10 + b11 + 2) >> 2;

            let u = (((-38 * r_avg - 74 * g_avg + 112 * b_avg + 128) >> 8) + 128).clamp(16, 240);
            let v = (((112 * r_avg - 94 * g_avg - 18 * b_avg + 128) >> 8) + 128).clamp(16, 240);

            uv_row[dx0] = u as u8;
            uv_row[dx1] = v as u8;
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
        // Pure white 4x4 BGRA -> 2x2 NV12
        let bgra = vec![255u8; 4 * 4 * 4];
        let mut nv12 = Vec::new();
        bgra_to_nv12_scaled(&bgra, 4, 4, 2, 2, &mut nv12);
        assert_eq!(nv12.len(), 2 * 2 * 3 / 2);
        assert_eq!(nv12[0], 235);
        assert_eq!(nv12[4], 128);
        assert_eq!(nv12[5], 128);
    }
}
