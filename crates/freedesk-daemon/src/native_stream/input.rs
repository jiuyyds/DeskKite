use windows::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE,
    MAPVK_VK_TO_VSC, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL,
    MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT, VIRTUAL_KEY,
};

#[derive(Debug, Clone, PartialEq)]
pub enum InputCommand {
    MouseMove { norm_x: f32, norm_y: f32 },
    MouseButton { button: u8, down: bool, norm_x: f32, norm_y: f32 },
    MouseWheel { delta_x: i16, delta_y: i16 },
    Key { vk: u16, down: bool, extended: bool },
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
        _ => None,
    }
}

fn to_abs_coord(norm: f32) -> i32 {
    (norm.clamp(0.0, 1.0) * 65535.0).round() as i32
}

pub fn handle_input_packet(buf: &[u8]) {
    let Some(cmd) = parse_input_packet(buf) else {
        return;
    };
    inject_input(cmd);
}

pub fn inject_input(cmd: InputCommand) {
    match cmd {
        InputCommand::MouseMove { norm_x, norm_y } => {
            send_mouse(
                to_abs_coord(norm_x),
                to_abs_coord(norm_y),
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
            let (flag, data) = match (button, down) {
                (0, true) => (MOUSEEVENTF_LEFTDOWN, 0),
                (0, false) => (MOUSEEVENTF_LEFTUP, 0),
                (1, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
                (1, false) => (MOUSEEVENTF_MIDDLEUP, 0),
                (2, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
                (2, false) => (MOUSEEVENTF_RIGHTUP, 0),
                (3, true) => (MOUSEEVENTF_XDOWN, 1),
                (3, false) => (MOUSEEVENTF_XUP, 1),
                (4, true) => (MOUSEEVENTF_XDOWN, 2),
                (4, false) => (MOUSEEVENTF_XUP, 2),
                _ => return,
            };
            send_mouse(
                to_abs_coord(norm_x),
                to_abs_coord(norm_y),
                data,
                MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK | flag,
            );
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

fn send_mouse(
    dx: i32,
    dy: i32,
    mouse_data: u32,
    flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS,
) {
    let input = INPUT {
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
    };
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
    }
}
