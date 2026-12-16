use std::ffi::c_void;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use freedesk_core::protocol::{parse_input_packet, InputCommand};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, GetThreadDesktop, GetUserObjectInformationW, OpenInputDesktop, SetThreadDesktop,
    DESKTOP_ACCESS_FLAGS, DESKTOP_CONTROL_FLAGS, HDESK, UOI_NAME,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE,
    KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK,
    MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

use crate::native_stream::capture::CaptureRect;

const MAXIMUM_ALLOWED_ACCESS: u32 = 0x0200_0000;
const DESKTOP_FALLBACK_ACCESS: u32 = 0x01FF; // READOBJECTS | CREATEWINDOW | CREATEMENU | HOOKCONTROL | JOURNALRECORD | JOURNALPLAYBACK | ENUMERATE | WRITEOBJECTS | SWITCHDESKTOP

fn query_desktop_name(hdesk: HDESK) -> Option<String> {
    if hdesk.is_invalid() {
        return None;
    }
    let mut buf = [0u16; 128];
    let mut needed: u32 = 0;
    let ok = unsafe {
        GetUserObjectInformationW(
            windows::Win32::Foundation::HANDLE(hdesk.0),
            UOI_NAME,
            Some(buf.as_mut_ptr() as *mut c_void),
            (buf.len() * std::mem::size_of::<u16>()) as u32,
            Some(&mut needed),
        )
    };
    if ok.is_err() {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

/// Attaches the calling thread to the currently active Windows input desktop
/// (e.g. `WinSta0\Default` or `WinSta0\Winlogon` for Lock Screen and UAC prompts)
/// so `SendInput` reaches secure desktops when running as LocalSystem.
fn sync_thread_to_input_desktop(force: bool) {
    if std::env::var_os("FREEDESK_NO_DESKTOP_SWITCH").is_some() {
        return;
    }
    unsafe {
        let input_desk = OpenInputDesktop(
            DESKTOP_CONTROL_FLAGS(0),
            false,
            DESKTOP_ACCESS_FLAGS(MAXIMUM_ALLOWED_ACCESS),
        )
        .or_else(|_| {
            OpenInputDesktop(
                DESKTOP_CONTROL_FLAGS(0),
                false,
                DESKTOP_ACCESS_FLAGS(DESKTOP_FALLBACK_ACCESS),
            )
        });
        let Ok(hdesk) = input_desk else {
            return;
        };

        let should_switch = if force {
            true
        } else {
            let cur_name = GetThreadDesktop(GetCurrentThreadId())
                .ok()
                .and_then(query_desktop_name);
            match (cur_name, query_desktop_name(hdesk)) {
                (Some(cur), Some(inp)) => !cur.eq_ignore_ascii_case(&inp),
                _ => true,
            }
        };

        if should_switch {
            let _ = SetThreadDesktop(hdesk);
        }
        let _ = CloseDesktop(hdesk);
    }
}

fn send_inputs_with_desktop_retry(inputs: &[INPUT]) {
    let size = std::mem::size_of::<INPUT>() as i32;
    let sent = unsafe { SendInput(inputs, size) };
    if sent == 0 {
        // Desktop may have just switched to Winlogon (lock screen / UAC); re-attach and retry once.
        sync_thread_to_input_desktop(true);
        unsafe {
            let _ = SendInput(inputs, size);
        }
    }
}

/// Dedicated OS thread for input injection so `SetThreadDesktop(OpenInputDesktop)` can switch
/// seamlessly between `WinSta0\Default` and `WinSta0\Winlogon` without mutating Tokio workers.
pub struct InputDispatcher {
    tx: Option<mpsc::Sender<(Vec<u8>, CaptureRect)>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl InputDispatcher {
    pub fn start() -> Self {
        let (tx, rx) = mpsc::channel::<(Vec<u8>, CaptureRect)>();
        let thread = std::thread::spawn(move || {
            sync_thread_to_input_desktop(true);
            let mut last_sync = Instant::now();
            while let Ok((pkt, rect)) = rx.recv() {
                if last_sync.elapsed() >= Duration::from_millis(120) {
                    sync_thread_to_input_desktop(false);
                    last_sync = Instant::now();
                }
                handle_input_packet(&pkt, rect);
            }
        });
        Self {
            tx: Some(tx),
            thread: Some(thread),
        }
    }

    pub fn dispatch(&self, data: &[u8], capture_rect: CaptureRect) {
        if let Some(ref tx) = self.tx {
            let _ = tx.send((data.to_vec(), capture_rect));
        }
    }
}

impl Drop for InputDispatcher {
    fn drop(&mut self) {
        let _ = self.tx.take();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn to_abs_coord(norm: f32) -> i32 {
    (norm.clamp(0.0, 1.0) * 65535.0).round() as i32
}

fn query_virtual_desktop_rect() -> CaptureRect {
    unsafe {
        CaptureRect {
            left: GetSystemMetrics(SM_XVIRTUALSCREEN),
            top: GetSystemMetrics(SM_YVIRTUALSCREEN),
            width: GetSystemMetrics(SM_CXVIRTUALSCREEN),
            height: GetSystemMetrics(SM_CYVIRTUALSCREEN),
        }
    }
}

fn query_primary_monitor_rect() -> CaptureRect {
    unsafe {
        CaptureRect {
            left: 0,
            top: 0,
            width: GetSystemMetrics(SM_CXSCREEN),
            height: GetSystemMetrics(SM_CYSCREEN),
        }
    }
}

/// Maps normalized `[0, 1]` coordinates on the captured monitor (`cap`) into Windows
/// `MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK` `[0, 65535]` coordinates spanning the
/// entire multi-monitor virtual desktop (`virt`).
pub fn map_norm_to_virtual_desk(
    norm_x: f32,
    norm_y: f32,
    cap: CaptureRect,
    virt: CaptureRect,
) -> (i32, i32) {
    if !cap.is_valid() || !virt.is_valid() {
        return (to_abs_coord(norm_x), to_abs_coord(norm_y));
    }
    let nx = norm_x.clamp(0.0, 1.0) as f64;
    let ny = norm_y.clamp(0.0, 1.0) as f64;
    let max_x = (cap.width - 1).max(0) as f64;
    let max_y = (cap.height - 1).max(0) as f64;
    let px = cap.left as f64 + (nx * cap.width as f64).min(max_x);
    let py = cap.top as f64 + (ny * cap.height as f64).min(max_y);

    // Adding 0.5px pixel-center offset ensures Win10/11's `virt.left + ((dx * virt.width) >> 16)`
    // lands on the exact target physical pixel across single and multi-monitor layouts.
    let dx = (((px - virt.left as f64) + 0.5) * 65536.0 / (virt.width as f64))
        .floor()
        .clamp(0.0, 65535.0) as i32;
    let dy = (((py - virt.top as f64) + 0.5) * 65536.0 / (virt.height as f64))
        .floor()
        .clamp(0.0, 65535.0) as i32;
    (dx, dy)
}

fn resolve_abs_mouse_coords(norm_x: f32, norm_y: f32, capture_rect: CaptureRect) -> (i32, i32) {
    let cap = if capture_rect.is_valid() {
        capture_rect
    } else {
        query_primary_monitor_rect()
    };
    let virt = query_virtual_desktop_rect();
    map_norm_to_virtual_desk(norm_x, norm_y, cap, virt)
}

pub fn handle_input_packet(buf: &[u8], capture_rect: CaptureRect) {
    let Some(cmd) = parse_input_packet(buf) else {
        return;
    };
    inject_input(cmd, capture_rect);
}

fn mouse_button_flag_and_data(
    button: u8,
    down: bool,
) -> Option<(windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS, u32)> {
    match (button, down) {
        (0, true) => Some((MOUSEEVENTF_LEFTDOWN, 0)),
        (0, false) => Some((MOUSEEVENTF_LEFTUP, 0)),
        (1, true) => Some((MOUSEEVENTF_MIDDLEDOWN, 0)),
        (1, false) => Some((MOUSEEVENTF_MIDDLEUP, 0)),
        (2, true) => Some((MOUSEEVENTF_RIGHTDOWN, 0)),
        (2, false) => Some((MOUSEEVENTF_RIGHTUP, 0)),
        (3, true) => Some((MOUSEEVENTF_XDOWN, 1)),
        (3, false) => Some((MOUSEEVENTF_XUP, 1)),
        (4, true) => Some((MOUSEEVENTF_XDOWN, 2)),
        (4, false) => Some((MOUSEEVENTF_XUP, 2)),
        _ => None,
    }
}

pub fn inject_input(cmd: InputCommand, capture_rect: CaptureRect) {
    match cmd {
        InputCommand::MouseMove { norm_x, norm_y } => {
            let (dx, dy) = resolve_abs_mouse_coords(norm_x, norm_y, capture_rect);
            send_mouse(
                dx,
                dy,
                0,
                MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
            );
        }
        InputCommand::MouseButton {
            button,
            down,
            norm_x,
            norm_y,
        } => {
            let Some((flag, data)) = mouse_button_flag_and_data(button, down) else {
                return;
            };
            let (dx, dy) = resolve_abs_mouse_coords(norm_x, norm_y, capture_rect);
            // Send move and button press as two sequential events in one atomic SendInput batch
            // so game UI frameworks that ignore combined MOVE|ABSOLUTE|DOWN packets still register clicks.
            let inputs = [
                build_mouse_input(
                    dx,
                    dy,
                    0,
                    MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                ),
                build_mouse_input(0, 0, data, flag),
            ];
            send_inputs_with_desktop_retry(&inputs);
        }
        InputCommand::MouseMoveRelative { delta_x, delta_y } => {
            if delta_x != 0 || delta_y != 0 {
                send_mouse(delta_x as i32, delta_y as i32, 0, MOUSEEVENTF_MOVE);
            }
        }
        InputCommand::MouseButtonRelative { button, down } => {
            if let Some((flag, data)) = mouse_button_flag_and_data(button, down) {
                send_mouse(0, 0, data, flag);
            }
        }
        InputCommand::MouseWheel { delta_x, delta_y } => {
            if delta_y != 0 {
                send_mouse(0, 0, delta_y as i32 as u32, MOUSEEVENTF_WHEEL);
            }
            if delta_x != 0 {
                send_mouse(0, 0, delta_x as i32 as u32, MOUSEEVENTF_HWHEEL);
            }
        }
        InputCommand::Key { vk, down, extended } => {
            send_key(vk, down, extended);
        }
        InputCommand::Text(text) => send_inputs_with_desktop_retry(&unicode_inputs(&text)),
    }
}

fn unicode_inputs(text: &str) -> Vec<INPUT> {
    // Send both halves of a surrogate pair in the same ordered SendInput batch.
    let mut inputs = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        for flags in [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP] {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: unit,
                        dwFlags: flags,
                        ..Default::default()
                    },
                },
            });
        }
    }
    inputs
}

fn build_mouse_input(
    dx: i32,
    dy: i32,
    mouse_data: u32,
    flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS,
) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: mouse_data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn send_mouse(
    dx: i32,
    dy: i32,
    mouse_data: u32,
    flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS,
) {
    let input = build_mouse_input(dx, dy, mouse_data, flags);
    send_inputs_with_desktop_retry(&[input]);
}

fn send_key(vk: u16, down: bool, extended: bool) {
    let scancode = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16;
    let mut flags: KEYBD_EVENT_FLAGS = if scancode != 0 {
        KEYEVENTF_SCANCODE
    } else {
        KEYBD_EVENT_FLAGS(0)
    };
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if !down {
        flags |= KEYEVENTF_KEYUP;
    }

    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: if scancode == 0 {
                    VIRTUAL_KEY(vk)
                } else {
                    VIRTUAL_KEY(0)
                },
                wScan: scancode,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    send_inputs_with_desktop_retry(&[input]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_input_pairs_each_utf16_unit_with_a_key_release() {
        let inputs = unicode_inputs("中😀");
        let units = [0x4e2d, 0xd83d, 0xde00];
        let key_flags = [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP];
        assert_eq!(inputs.len(), units.len() * 2);
        for (pair, unit) in inputs.chunks_exact(2).zip(units) {
            for (event, flags) in pair.iter().zip(key_flags) {
                assert_eq!(event.r#type, INPUT_KEYBOARD);
                let key = unsafe { event.Anonymous.ki };
                assert_eq!(key.wVk, VIRTUAL_KEY(0));
                assert_eq!(key.wScan, unit);
                assert_eq!(key.dwFlags, flags);
            }
        }
    }

    fn simulate_windows_virtual_desk_pixel(dx: i32, dy: i32, virt: CaptureRect) -> (i32, i32) {
        let px = virt.left + ((dx as i64 * virt.width as i64) >> 16) as i32;
        let py = virt.top + ((dy as i64 * virt.height as i64) >> 16) as i32;
        (px, py)
    }

    #[test]
    fn maps_mouse_coords_accurately_across_multi_monitor_layouts() {
        // Case 1: Single 2560x1440 monitor
        let single = CaptureRect {
            left: 0,
            top: 0,
            width: 2560,
            height: 1440,
        };
        let (dx, dy) = map_norm_to_virtual_desk(0.5, 0.5, single, single);
        assert_eq!(simulate_windows_virtual_desk_pixel(dx, dy, single), (1280, 720));
        let (dx_end, dy_end) = map_norm_to_virtual_desk(1.0, 1.0, single, single);
        assert_eq!(
            simulate_windows_virtual_desk_pixel(dx_end, dy_end, single),
            (2559, 1439)
        );

        // Case 2: Secondary 1920x1080 on the RIGHT of primary 2560x1440
        let virt_right = CaptureRect {
            left: 0,
            top: 0,
            width: 4480,
            height: 1440,
        };
        let (dx, dy) = map_norm_to_virtual_desk(0.5, 0.5, single, virt_right);
        assert_eq!(
            simulate_windows_virtual_desk_pixel(dx, dy, virt_right),
            (1280, 720)
        );
        let (dx, dy) = map_norm_to_virtual_desk(1.0, 0.25, single, virt_right);
        assert_eq!(
            simulate_windows_virtual_desk_pixel(dx, dy, virt_right),
            (2559, 360)
        );

        // Case 3: Secondary 1920x1080 on the LEFT (negative SM_XVIRTUALSCREEN = -1920)
        let virt_left = CaptureRect {
            left: -1920,
            top: 0,
            width: 4480,
            height: 1440,
        };
        let (dx, dy) = map_norm_to_virtual_desk(0.0, 0.0, single, virt_left);
        assert_eq!(
            simulate_windows_virtual_desk_pixel(dx, dy, virt_left),
            (0, 0)
        );
        let (dx, dy) = map_norm_to_virtual_desk(0.5, 0.5, single, virt_left);
        assert_eq!(
            simulate_windows_virtual_desk_pixel(dx, dy, virt_left),
            (1280, 720)
        );

        // Case 4: Secondary 1920x1080 ABOVE primary 2560x1440 (negative SM_YVIRTUALSCREEN = -1080)
        let virt_top = CaptureRect {
            left: 0,
            top: -1080,
            width: 2560,
            height: 2520,
        };
        let (dx, dy) = map_norm_to_virtual_desk(0.25, 0.0, single, virt_top);
        assert_eq!(
            simulate_windows_virtual_desk_pixel(dx, dy, virt_top),
            (640, 0)
        );
        let (dx, dy) = map_norm_to_virtual_desk(0.25, 1.0, single, virt_top);
        assert_eq!(
            simulate_windows_virtual_desk_pixel(dx, dy, virt_top),
            (640, 1439)
        );
    }
}
