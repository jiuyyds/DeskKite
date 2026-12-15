use windows::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE,
    MAPVK_VK_TO_VSC, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL,
    MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

use crate::native_stream::capture::CaptureRect;

#[derive(Debug, Clone, PartialEq)]
pub enum InputCommand {
    MouseMove { norm_x: f32, norm_y: f32 },
    MouseButton { button: u8, down: bool, norm_x: f32, norm_y: f32 },
    MouseWheel { delta_x: i16, delta_y: i16 },
    Key { vk: u16, down: bool, extended: bool },
    /// Pure relative mouse movement for Pointer Lock / 3D & FPS game mode (no ABSOLUTE flag).
    MouseMoveRelative { delta_x: i16, delta_y: i16 },
    /// Pure mouse button press/release without absolute cursor repositioning.
    MouseButtonRelative { button: u8, down: bool },
}

pub fn parse_input_packet(buf: &[u8]) -> Option<InputCommand> {
    let kind = *buf.first()?;
    match kind {
        0x10 if buf.len() >= 9 => {
            let norm_x = f32::from_le_bytes(buf[1..5].try_into().ok()?);
            let norm_y = f32::from_le_bytes(buf[5..9].try_into().ok()?);
            Some(InputCommand::MouseMove { norm_x, norm_y })
        }
        0x11 if buf.len() >= 11 => {
            let button = buf[1];
            let down = buf[2] != 0;
            let norm_x = f32::from_le_bytes(buf[3..7].try_into().ok()?);
            let norm_y = f32::from_le_bytes(buf[7..11].try_into().ok()?);
            Some(InputCommand::MouseButton {
                button,
                down,
                norm_x,
                norm_y,
            })
        }
        0x12 if buf.len() >= 5 => {
            let delta_x = i16::from_le_bytes(buf[1..3].try_into().ok()?);
            let delta_y = i16::from_le_bytes(buf[3..5].try_into().ok()?);
            Some(InputCommand::MouseWheel { delta_x, delta_y })
        }
        0x13 if buf.len() >= 5 => {
            let vk = u16::from_le_bytes(buf[1..3].try_into().ok()?);
            let down = buf[3] != 0;
            let extended = buf[4] != 0;
            Some(InputCommand::Key { vk, down, extended })
        }
        0x14 if buf.len() >= 5 => {
            let delta_x = i16::from_le_bytes(buf[1..3].try_into().ok()?);
            let delta_y = i16::from_le_bytes(buf[3..5].try_into().ok()?);
            Some(InputCommand::MouseMoveRelative { delta_x, delta_y })
        }
        0x15 if buf.len() >= 3 => {
            let button = buf[1];
            let down = buf[2] != 0;
            Some(InputCommand::MouseButtonRelative { button, down })
        }
        _ => None,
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
            unsafe {
                let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
            }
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
    }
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
    unsafe {
        let _ = SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
    }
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
    unsafe {
        let _ = SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mouse_move_button_wheel_and_key_packets() {
        let mut mv = vec![0x10u8];
        mv.extend_from_slice(&0.5f32.to_le_bytes());
        mv.extend_from_slice(&0.25f32.to_le_bytes());
        assert_eq!(
            parse_input_packet(&mv),
            Some(InputCommand::MouseMove {
                norm_x: 0.5,
                norm_y: 0.25
            })
        );

        let mut btn = vec![0x11u8, 2u8, 1u8];
        btn.extend_from_slice(&0.1f32.to_le_bytes());
        btn.extend_from_slice(&0.9f32.to_le_bytes());
        assert_eq!(
            parse_input_packet(&btn),
            Some(InputCommand::MouseButton {
                button: 2,
                down: true,
                norm_x: 0.1,
                norm_y: 0.9
            })
        );

        let mut wh = vec![0x12u8];
        wh.extend_from_slice(&(-120i16).to_le_bytes());
        wh.extend_from_slice(&(120i16).to_le_bytes());
        assert_eq!(
            parse_input_packet(&wh),
            Some(InputCommand::MouseWheel {
                delta_x: -120,
                delta_y: 120
            })
        );

        let mut key = vec![0x13u8];
        key.extend_from_slice(&0x0Du16.to_le_bytes());
        key.push(1);
        key.push(0);
        assert_eq!(
            parse_input_packet(&key),
            Some(InputCommand::Key {
                vk: 0x0D,
                down: true,
                extended: false
            })
        );

        let mut rel_mv = vec![0x14u8];
        rel_mv.extend_from_slice(&(-42i16).to_le_bytes());
        rel_mv.extend_from_slice(&(18i16).to_le_bytes());
        assert_eq!(
            parse_input_packet(&rel_mv),
            Some(InputCommand::MouseMoveRelative {
                delta_x: -42,
                delta_y: 18
            })
        );

        let rel_btn = vec![0x15u8, 0u8, 1u8];
        assert_eq!(
            parse_input_packet(&rel_btn),
            Some(InputCommand::MouseButtonRelative {
                button: 0,
                down: true
            })
        );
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
