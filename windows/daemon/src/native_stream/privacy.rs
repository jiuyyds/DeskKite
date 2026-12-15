use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tracing::{info, warn};
use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, EnumDisplayMonitors,
    FillRect, SetBkMode, SetTextColor, DT_CENTER, DT_SINGLELINE, DT_VCENTER, HDC, HMONITOR,
    PAINTSTRUCT, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW, RegisterClassW,
    SetWindowPos, ShowWindow, TranslateMessage, HWND_TOPMOST, MSG, PM_REMOVE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SW_SHOWNOACTIVATE, WM_CLOSE, WM_DISPLAYCHANGE, WM_HOTKEY, WM_PAINT,
    WM_QUIT, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

const WDA_EXCLUDEFROMCAPTURE: u32 = 0x0000_0011;
const LWA_ALPHA: u32 = 0x0000_0002;
const HOTKEY_ID: i32 = 0x444B; // "DK"
const MOD_ALT: u32 = 0x0001;
const MOD_CONTROL: u32 = 0x0002;
const MOD_SHIFT: u32 = 0x0004;
const MOD_NOREPEAT: u32 = 0x4000;

#[link(name = "user32")]
extern "system" {
    fn SetWindowDisplayAffinity(hwnd: HWND, dw_affinity: u32) -> BOOL;
    fn SetLayeredWindowAttributes(hwnd: HWND, cr_key: u32, b_alpha: u8, dw_flags: u32) -> BOOL;
    fn RegisterHotKey(hwnd: HWND, id: i32, fs_modifiers: u32, vk: u32) -> BOOL;
    fn UnregisterHotKey(hwnd: HWND, id: i32) -> BOOL;
}

#[link(name = "Magnification")]
extern "system" {
    fn MagInitialize() -> BOOL;
    fn MagUninitialize() -> BOOL;
    fn MagShowSystemCursor(show: BOOL) -> BOOL;
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

struct HiddenCursorGuard;

impl HiddenCursorGuard {
    fn try_hide() -> Option<Self> {
        unsafe {
            if MagInitialize() == 0 {
                return None;
            }
            if MagShowSystemCursor(0) == 0 {
                MagUninitialize();
                return None;
            }
        }
        Some(Self)
    }
}

impl Drop for HiddenCursorGuard {
    fn drop(&mut self) {
        unsafe {
            MagShowSystemCursor(1);
            MagUninitialize();
        }
    }
}

struct HotkeyGuard;

impl Drop for HotkeyGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = UnregisterHotKey(null_mut(), HOTKEY_ID);
        }
    }
}

unsafe extern "system" fn monitor_enum_cb(
    _hmon: HMONITOR,
    _hdc: HDC,
    rect: *mut RECT,
    data: LPARAM,
) -> BOOL {
    if !rect.is_null() && data != 0 {
        let out = &mut *(data as *mut Vec<RECT>);
        out.push(*rect);
    }
    1
}

pub fn enumerate_monitor_rects() -> Vec<RECT> {
    let mut rects: Vec<RECT> = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(monitor_enum_cb),
            &mut rects as *mut Vec<RECT> as LPARAM,
        );
    }
    rects
}

unsafe extern "system" fn curtain_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_null() {
                let brush = CreateSolidBrush(0x0000_0000);
                FillRect(hdc, &ps.rcPaint, brush);
                DeleteObject(brush as *mut c_void);

                SetBkMode(hdc, TRANSPARENT as i32);
                SetTextColor(hdc, 0x004A_4A4A); // Subtle dark-gray text on black curtain
                let mut text = to_wide_null(
                    "SteedDesk 隐私屏保护中  ·  按 Ctrl + Alt + Shift + P 可随时退出",
                );
                let mut rc = ps.rcPaint;
                DrawTextW(
                    hdc,
                    text.as_mut_ptr(),
                    (text.len() - 1) as i32,
                    &mut rc,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }
            EndPaint(hwnd, &ps);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

static REGISTER_CURTAIN_CLASS: Once = Once::new();
const CURTAIN_CLASS_NAME: &str = "SteedDeskPrivacyCurtainV1";

struct CurtainWindow(HWND);

impl Drop for CurtainWindow {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct PrivacyStateEvent {
    pub active: bool,
    pub reason: String,
}

/// Manages a session-scoped Windows privacy curtain that blacks out every physical monitor
/// locally while staying 100% invisible to DXGI Desktop Duplication (`WDA_EXCLUDEFROMCAPTURE`).
/// Always exits automatically on remote disconnect, display change, or local `Ctrl+Alt+Shift+P`.
pub struct PrivacyCurtainHandle {
    stop_flag: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl PrivacyCurtainHandle {
    pub fn start(
        session_stop: Arc<AtomicBool>,
        state_tx: mpsc::UnboundedSender<PrivacyStateEvent>,
    ) -> Result<Self, String> {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let t_stop = Arc::clone(&stop_flag);
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);

        let thread = std::thread::Builder::new()
            .name("steeddesk-privacy".to_string())
            .spawn(move || {
                let class_wide = to_wide_null(CURTAIN_CLASS_NAME);
                let hinst = unsafe { GetModuleHandleW(null()) };

                REGISTER_CURTAIN_CLASS.call_once(|| {
                    let wc = WNDCLASSW {
                        style: 0,
                        lpfnWndProc: Some(curtain_wnd_proc),
                        cbClsExtra: 0,
                        cbWndExtra: 0,
                        hInstance: hinst,
                        hIcon: null_mut(),
                        hCursor: null_mut(),
                        hbrBackground: null_mut(),
                        lpszMenuName: null(),
                        lpszClassName: class_wide.as_ptr(),
                    };
                    unsafe {
                        RegisterClassW(&wc);
                    }
                });

                let rects = enumerate_monitor_rects();
                if rects.is_empty() {
                    let _ = ready_tx.send(Err("未检测到可遮挡的显示器".to_string()));
                    return;
                }

                let mut windows: Vec<CurtainWindow> = Vec::with_capacity(rects.len());
                let ex_style = WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_TRANSPARENT
                    | WS_EX_NOACTIVATE
                    | WS_EX_LAYERED;

                for r in &rects {
                    let w = (r.right - r.left).max(1);
                    let h = (r.bottom - r.top).max(1);
                    let hwnd = unsafe {
                        CreateWindowExW(
                            ex_style,
                            class_wide.as_ptr(),
                            class_wide.as_ptr(),
                            WS_POPUP,
                            r.left,
                            r.top,
                            w,
                            h,
                            null_mut(),
                            null_mut(),
                            hinst,
                            null(),
                        )
                    };
                    if hwnd.is_null() {
                        let _ = ready_tx.send(Err("创建隐私屏窗口失败".to_string()));
                        return;
                    }
                    let cw = CurtainWindow(hwnd);
                    unsafe {
                        let _ = SetLayeredWindowAttributes(cw.0, 0, 255, LWA_ALPHA);
                        // CRITICAL: Exclude curtain from DXGI Desktop Duplication BEFORE showing it!
                        if SetWindowDisplayAffinity(cw.0, WDA_EXCLUDEFROMCAPTURE) == 0 {
                            let _ = ready_tx.send(Err(
                                "当前 Windows 系统不支持防窥排除捕获 (WDA_EXCLUDEFROMCAPTURE)，已取消遮挡"
                                    .to_string(),
                            ));
                            return;
                        }
                    }
                    windows.push(cw);
                }

                let hotkey_ok = unsafe {
                    RegisterHotKey(
                        null_mut(),
                        HOTKEY_ID,
                        MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
                        b'P' as u32,
                    ) != 0
                };
                let _hk_guard = hotkey_ok.then_some(HotkeyGuard);
                if !hotkey_ok {
                    warn!("Privacy curtain hotkey Ctrl+Alt+Shift+P already registered; continuing with remote-off/disconnect fail-safe");
                }

                for cw in &windows {
                    unsafe {
                        ShowWindow(cw.0, SW_SHOWNOACTIVATE);
                    }
                }

                let _cursor_guard = HiddenCursorGuard::try_hide();
                let _ = ready_tx.send(Ok(()));
                let _ = state_tx.send(PrivacyStateEvent {
                    active: true,
                    reason: "enabled".to_string(),
                });
                info!(
                    "Privacy curtain active on {} monitor(s) (cursor_hidden={})",
                    windows.len(),
                    _cursor_guard.is_some()
                );

                let mut exit_reason = "remote_off";
                let mut last_topmost = Instant::now();
                let mut msg: MSG = unsafe { std::mem::zeroed() };

                loop {
                    if t_stop.load(Ordering::Relaxed) || session_stop.load(Ordering::Relaxed) {
                        break;
                    }

                    let mut exited = false;
                    unsafe {
                        while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                            match msg.message {
                                WM_HOTKEY if msg.wParam as i32 == HOTKEY_ID => {
                                    exit_reason = "local_hotkey";
                                    exited = true;
                                    break;
                                }
                                WM_DISPLAYCHANGE => {
                                    exit_reason = "display_changed";
                                    exited = true;
                                    break;
                                }
                                WM_QUIT | WM_CLOSE => {
                                    exited = true;
                                    break;
                                }
                                _ => {
                                    TranslateMessage(&msg);
                                    DispatchMessageW(&msg);
                                }
                            }
                        }
                    }
                    if exited {
                        break;
                    }

                    if last_topmost.elapsed() >= Duration::from_millis(500) {
                        last_topmost = Instant::now();
                        for cw in &windows {
                            unsafe {
                                let _ = SetWindowPos(
                                    cw.0,
                                    HWND_TOPMOST,
                                    0,
                                    0,
                                    0,
                                    0,
                                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                                );
                            }
                        }
                    }

                    std::thread::sleep(Duration::from_millis(20));
                }

                drop(_cursor_guard);
                drop(windows);
                info!("Privacy curtain exited (reason={exit_reason})");
                let _ = state_tx.send(PrivacyStateEvent {
                    active: false,
                    reason: exit_reason.to_string(),
                });
            })
            .map_err(|e| format!("failed to spawn privacy curtain thread: {e}"))?;

        match ready_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(())) => Ok(Self {
                stop_flag,
                thread: Some(thread),
            }),
            Ok(Err(err)) => {
                let _ = thread.join();
                Err(err)
            }
            Err(_) => {
                stop_flag.store(true, Ordering::SeqCst);
                let _ = thread.join();
                Err("隐私屏启动超时".to_string())
            }
        }
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for PrivacyCurtainHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enumerates_at_least_one_monitor_rect_on_windows() {
        let rects = enumerate_monitor_rects();
        assert!(!rects.is_empty());
        assert!(rects[0].right > rects[0].left);
        assert!(rects[0].bottom > rects[0].top);
    }
}
