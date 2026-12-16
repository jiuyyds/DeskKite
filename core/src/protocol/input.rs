//! Binary input packets. Key codes use the Windows virtual-key numbering
//! on every platform. Absolute pointer positions are normalized to the capture area.

#[derive(Debug, Clone, PartialEq)]
pub enum InputCommand {
    MouseMove {
        norm_x: f32,
        norm_y: f32,
    },
    MouseButton {
        button: u8,
        down: bool,
        norm_x: f32,
        norm_y: f32,
    },
    MouseWheel {
        delta_x: i16,
        delta_y: i16,
    },
    Key {
        vk: u16,
        down: bool,
        extended: bool,
    },
    /// Pure relative mouse movement for Pointer Lock / 3D & FPS game mode (no ABSOLUTE flag).
    MouseMoveRelative {
        delta_x: i16,
        delta_y: i16,
    },
    /// Pure mouse button press/release without absolute cursor repositioning.
    MouseButtonRelative {
        button: u8,
        down: bool,
    },
    /// Committed UTF-8 input. Return, tab and backspace travel as key events.
    Text(String),
}

fn valid_text_bytes(bytes: &[u8]) -> bool {
    (1..=1024).contains(&bytes.len()) && !bytes.iter().any(u8::is_ascii_control)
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
        0x16 if valid_text_bytes(&buf[1..]) => {
            let text = std::str::from_utf8(&buf[1..]).ok()?;
            Some(InputCommand::Text(text.to_owned()))
        }
        _ => None,
    }
}

/// Returns an empty buffer for text that cannot be sent as one committed input.
pub fn encode_input_packet(command: &InputCommand) -> Vec<u8> {
    use InputCommand::*;
    let mut wire = Vec::with_capacity(11);
    match *command {
        MouseMove { norm_x, norm_y } => {
            wire.push(0x10);
            wire.extend_from_slice(&norm_x.to_le_bytes());
            wire.extend_from_slice(&norm_y.to_le_bytes());
        }
        MouseButton {
            button,
            down,
            norm_x,
            norm_y,
        } => {
            wire.extend_from_slice(&[0x11, button, u8::from(down)]);
            wire.extend_from_slice(&norm_x.to_le_bytes());
            wire.extend_from_slice(&norm_y.to_le_bytes());
        }
        MouseWheel { delta_x, delta_y } | MouseMoveRelative { delta_x, delta_y } => {
            wire.push(if matches!(command, MouseWheel { .. }) {
                0x12
            } else {
                0x14
            });
            wire.extend_from_slice(&delta_x.to_le_bytes());
            wire.extend_from_slice(&delta_y.to_le_bytes());
        }
        Key { vk, down, extended } => {
            wire.push(0x13);
            wire.extend_from_slice(&vk.to_le_bytes());
            wire.extend_from_slice(&[u8::from(down), u8::from(extended)]);
        }
        MouseButtonRelative { button, down } => {
            wire.extend_from_slice(&[0x15, button, u8::from(down)]);
        }
        Text(ref text) => {
            if !valid_text_bytes(text.as_bytes()) {
                return Vec::new();
            }
            wire.push(0x16);
            wire.extend_from_slice(text.as_bytes());
        }
    }
    wire
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_matches_viewer_packets_in_both_directions() {
        use InputCommand::*;
        let fixtures: &[(InputCommand, &[u8])] = &[
            (
                MouseMove {
                    norm_x: 0.5,
                    norm_y: 0.25,
                },
                &[0x10, 0, 0, 0, 0x3f, 0, 0, 0x80, 0x3e],
            ),
            (
                MouseButton {
                    button: 2,
                    down: true,
                    norm_x: 0.1,
                    norm_y: 0.9,
                },
                &[0x11, 2, 1, 0xcd, 0xcc, 0xcc, 0x3d, 0x66, 0x66, 0x66, 0x3f],
            ),
            (
                MouseWheel {
                    delta_x: -120,
                    delta_y: 120,
                },
                &[0x12, 0x88, 0xff, 0x78, 0],
            ),
            (
                Key {
                    vk: 0x1234,
                    down: false,
                    extended: true,
                },
                &[0x13, 0x34, 0x12, 0, 1],
            ),
            (
                MouseMoveRelative {
                    delta_x: i16::MIN,
                    delta_y: i16::MAX,
                },
                &[0x14, 0, 0x80, 0xff, 0x7f],
            ),
            (
                MouseButtonRelative {
                    button: 4,
                    down: true,
                },
                &[0x15, 4, 1],
            ),
        ];

        for (command, wire) in fixtures {
            assert_eq!(encode_input_packet(command), *wire);
            assert_eq!(parse_input_packet(wire).as_ref(), Some(command));
            for end in 0..wire.len() {
                assert_eq!(parse_input_packet(&wire[..end]), None);
            }
        }
    }

    #[test]
    fn committed_text_round_trips_mixed_utf8_and_respects_the_byte_limit() {
        for text in ["A中文😀".to_owned(), " ".to_owned(), "😀".repeat(256)] {
            let mut wire = vec![0x16];
            wire.extend_from_slice(text.as_bytes());
            let command = parse_input_packet(&wire).expect("valid committed text");
            assert_eq!(command, InputCommand::Text(text));
            assert_eq!(encode_input_packet(&command), wire);
        }
        let mut oversized = vec![0x16];
        oversized.extend_from_slice("😀".repeat(256).as_bytes());
        oversized.push(b'a');
        assert_eq!(parse_input_packet(&oversized), None);
    }

    #[test]
    fn committed_text_rejects_empty_invalid_utf8_and_control_bytes() {
        assert_eq!(parse_input_packet(&[0x16]), None);
        assert_eq!(parse_input_packet(&[0x16, 0xe4, 0xb8]), None);
        for byte in (0..=31).chain([127]) {
            assert_eq!(parse_input_packet(&[0x16, b'a', byte]), None);
        }
    }

    #[test]
    fn encoder_does_not_emit_invalid_text_packets() {
        for text in ["".to_owned(), "a\tb".to_owned(), "a".repeat(1025)] {
            assert!(encode_input_packet(&InputCommand::Text(text)).is_empty());
        }
    }

    #[test]
    fn parser_ignores_trailing_bytes_and_rejects_unknown_input_kinds() {
        assert_eq!(parse_input_packet(&[0x17, 1, 0]), None);
        assert_eq!(
            parse_input_packet(&[0x13, 13, 0, 2, 0, 99]),
            Some(InputCommand::Key {
                vk: 13,
                down: true,
                extended: false
            })
        );
    }
}
