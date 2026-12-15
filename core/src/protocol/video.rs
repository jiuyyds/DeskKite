//! Binary WebSocket frames. All multi-byte numbers are little endian.

pub const VIDEO_HEADER_LEN: usize = 14;
const VIDEO_KIND: u8 = 0x01;
const KEYFRAME: u8 = 0x01;

/// The payload borrows the Annex B access unit directly from the WebSocket buffer.
#[derive(Debug, PartialEq, Eq)]
pub struct VideoPacket<'a> {
    pub is_keyframe: bool,
    pub width: u16,
    pub height: u16,
    pub ts_us: u64,
    pub payload: &'a [u8],
}

impl<'a> VideoPacket<'a> {
    pub fn parse(wire: &'a [u8]) -> Option<Self> {
        if wire.len() <= VIDEO_HEADER_LEN || wire[0] != VIDEO_KIND {
            return None;
        }
        Some(Self {
            is_keyframe: wire[1] & KEYFRAME != 0,
            width: u16::from_le_bytes(wire[2..4].try_into().ok()?),
            height: u16::from_le_bytes(wire[4..6].try_into().ok()?),
            ts_us: u64::from_le_bytes(wire[6..14].try_into().ok()?),
            payload: &wire[VIDEO_HEADER_LEN..],
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut wire = Vec::with_capacity(VIDEO_HEADER_LEN + self.payload.len());
        wire.push(VIDEO_KIND);
        wire.push(if self.is_keyframe { KEYFRAME } else { 0 });
        wire.extend_from_slice(&self.width.to_le_bytes());
        wire.extend_from_slice(&self.height.to_le_bytes());
        wire.extend_from_slice(&self.ts_us.to_le_bytes());
        wire.extend_from_slice(self.payload);
        wire
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyframe_matches_viewer_little_endian_dataview() {
        let wire = [
            1, 1, 0x80, 7, 0x38, 4, 8, 7, 6, 5, 4, 3, 2, 1, 0, 0, 1, 0x65,
        ];
        let frame = VideoPacket {
            is_keyframe: true,
            width: 1920,
            height: 1080,
            ts_us: 0x0102_0304_0506_0708,
            payload: &[0, 0, 1, 0x65],
        };
        assert_eq!(frame.encode(), wire);
        assert_eq!(VideoPacket::parse(&wire), Some(frame));
    }

    #[test]
    fn rejects_wrong_kind_truncated_header_and_missing_payload() {
        let mut wire = [1; 15];
        for end in 0..=14 {
            assert!(VideoPacket::parse(&wire[..end]).is_none());
        }
        wire[0] = 0x10;
        assert!(VideoPacket::parse(&wire).is_none());
    }

    #[test]
    fn unrelated_flags_do_not_turn_delta_into_keyframe() {
        let wire = [1, 0x80, 0, 5, 0xd0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0x41];
        let frame = VideoPacket::parse(&wire).unwrap();
        assert!(!frame.is_keyframe);
        assert_eq!(frame.encode()[1], 0);
        assert_eq!((frame.width, frame.height), (1280, 720));
        assert_eq!(frame.payload, &[0x41]);
    }
}
