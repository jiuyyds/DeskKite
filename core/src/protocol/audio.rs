//! Audio streaming packet format, control messages, and low-latency IMA-ADPCM codec.
//! Binary audio packets use little-endian framing with message kind `0x02`.

use serde::{Deserialize, Serialize};

pub const AUDIO_HEADER_LEN: usize = 16;
pub const AUDIO_KIND: u8 = 0x02;
pub const AUDIO_FLAG_HOST_MUTED: u8 = 0x01;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioCodec {
    /// Uncompressed 16-bit signed little-endian interleaved PCM (48kHz stereo = 1536 kbps, 0ms latency).
    Pcm16,
    /// Stereo/mono IMA-ADPCM 4-bit (48kHz stereo = ~384 kbps, 0ms algorithmic latency).
    ImaAdpcm,
}

impl AudioCodec {
    pub fn wire_id(self) -> u8 {
        match self {
            Self::Pcm16 => 0x01,
            Self::ImaAdpcm => 0x02,
        }
    }

    pub fn from_wire_id(id: u8) -> Option<Self> {
        match id {
            0x01 => Some(Self::Pcm16),
            0x02 => Some(Self::ImaAdpcm),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pcm16 => "pcm16",
            Self::ImaAdpcm => "ima_adpcm",
        }
    }
}

/// Binary audio frame sent over the dedicated `/audio` WebSocket channel.
#[derive(Debug, PartialEq, Eq)]
pub struct AudioPacket<'a> {
    pub codec: AudioCodec,
    pub channels: u8,
    pub host_muted: bool,
    pub sample_rate: u32,
    pub ts_us: u64,
    pub payload: &'a [u8],
}

impl<'a> AudioPacket<'a> {
    pub fn parse(wire: &'a [u8]) -> Option<Self> {
        if wire.len() <= AUDIO_HEADER_LEN || wire[0] != AUDIO_KIND {
            return None;
        }
        let codec = AudioCodec::from_wire_id(wire[1])?;
        let channels = wire[2];
        if channels == 0 || channels > 2 {
            return None;
        }
        let host_muted = (wire[3] & AUDIO_FLAG_HOST_MUTED) != 0;
        let sample_rate = u32::from_le_bytes(wire[4..8].try_into().ok()?);
        let ts_us = u64::from_le_bytes(wire[8..16].try_into().ok()?);
        Some(Self {
            codec,
            channels,
            host_muted,
            sample_rate,
            ts_us,
            payload: &wire[AUDIO_HEADER_LEN..],
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut wire = Vec::with_capacity(AUDIO_HEADER_LEN + self.payload.len());
        wire.push(AUDIO_KIND);
        wire.push(self.codec.wire_id());
        wire.push(self.channels);
        wire.push(if self.host_muted { AUDIO_FLAG_HOST_MUTED } else { 0 });
        wire.extend_from_slice(&self.sample_rate.to_le_bytes());
        wire.extend_from_slice(&self.ts_us.to_le_bytes());
        wire.extend_from_slice(self.payload);
        wire
    }
}

/// Client-to-host JSON control messages on the `/audio` WebSocket channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AudioClientMsg {
    SetHostMute { muted: bool },
    SetCodec { codec: AudioCodec },
}

/// Host-to-client JSON status messages on the `/audio` WebSocket channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AudioServerMsg {
    Ready {
        sample_rate: u32,
        channels: u8,
        codec: AudioCodec,
        host_muted: bool,
        capture_mode: String,
    },
    HostMuteState {
        muted: bool,
        reason: String,
    },
    Error {
        message: String,
    },
}

const IMA_INDEX_TABLE: [i32; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];

const IMA_STEP_TABLE: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

#[derive(Debug, Clone, Copy, Default)]
struct ImaChannelState {
    predictor: i32,
    index: i32,
}

impl ImaChannelState {
    #[inline]
    fn encode_sample(&mut self, sample: i16) -> u8 {
        let step = IMA_STEP_TABLE[self.index as usize];
        let mut diff = sample as i32 - self.predictor;
        let mut nibble: u8 = 0;
        if diff < 0 {
            nibble = 8;
            diff = -diff;
        }
        let mut vpdiff = step >> 3;
        if diff >= step {
            nibble |= 4;
            diff -= step;
            vpdiff += step;
        }
        let step2 = step >> 1;
        if diff >= step2 {
            nibble |= 2;
            diff -= step2;
            vpdiff += step2;
        }
        let step4 = step >> 2;
        if diff >= step4 {
            nibble |= 1;
            vpdiff += step4;
        }
        if (nibble & 8) != 0 {
            self.predictor -= vpdiff;
        } else {
            self.predictor += vpdiff;
        }
        self.predictor = self.predictor.clamp(-32768, 32767);
        self.index = (self.index + IMA_INDEX_TABLE[(nibble & 0x0F) as usize]).clamp(0, 88);
        nibble & 0x0F
    }

    #[inline]
    fn decode_nibble(&mut self, nibble: u8) -> i16 {
        let step = IMA_STEP_TABLE[self.index as usize];
        let mut vpdiff = step >> 3;
        if (nibble & 4) != 0 {
            vpdiff += step;
        }
        if (nibble & 2) != 0 {
            vpdiff += step >> 1;
        }
        if (nibble & 1) != 0 {
            vpdiff += step >> 2;
        }
        if (nibble & 8) != 0 {
            self.predictor -= vpdiff;
        } else {
            self.predictor += vpdiff;
        }
        self.predictor = self.predictor.clamp(-32768, 32767);
        self.index = (self.index + IMA_INDEX_TABLE[(nibble & 0x0F) as usize]).clamp(0, 88);
        self.predictor as i16
    }
}

fn initial_ima_index(first: i16, second: i16) -> i32 {
    let delta = (second as i32 - first as i32).abs();
    let target = (delta / 2).max(7);
    for (idx, &step) in IMA_STEP_TABLE.iter().enumerate() {
        if step >= target {
            return idx as i32;
        }
    }
    88
}

/// Encodes interleaved stereo (2-channel) PCM16 samples into a self-contained IMA-ADPCM block.
/// Block layout:
/// - 8-byte header: `[left_pred_i16_le, left_idx_u8, 0, right_pred_i16_le, right_idx_u8, 0]`
///   representing the first stereo frame `(pcm[0], pcm[1])`.
/// - Followed by 1 byte per stereo frame (`low nibble = left`, `high nibble = right`) for remaining frames.
pub fn encode_ima_adpcm_stereo(interleaved_pcm: &[i16]) -> Vec<u8> {
    let frames = interleaved_pcm.len() / 2;
    if frames == 0 {
        return Vec::new();
    }
    let init_l_idx = if frames > 1 {
        initial_ima_index(interleaved_pcm[0], interleaved_pcm[2])
    } else {
        0
    };
    let init_r_idx = if frames > 1 {
        initial_ima_index(interleaved_pcm[1], interleaved_pcm[3])
    } else {
        0
    };
    let mut left = ImaChannelState {
        predictor: interleaved_pcm[0] as i32,
        index: init_l_idx,
    };
    let mut right = ImaChannelState {
        predictor: interleaved_pcm[1] as i32,
        index: init_r_idx,
    };
    let mut out = Vec::with_capacity(8 + frames.saturating_sub(1));
    out.extend_from_slice(&(left.predictor as i16).to_le_bytes());
    out.push(left.index as u8);
    out.push(0);
    out.extend_from_slice(&(right.predictor as i16).to_le_bytes());
    out.push(right.index as u8);
    out.push(0);

    for f in 1..frames {
        let ln = left.encode_sample(interleaved_pcm[f * 2]);
        let rn = right.encode_sample(interleaved_pcm[f * 2 + 1]);
        out.push((ln & 0x0F) | ((rn & 0x0F) << 4));
    }
    out
}

/// Decodes a stereo IMA-ADPCM block produced by `encode_ima_adpcm_stereo` back into interleaved PCM16.
pub fn decode_ima_adpcm_stereo(block: &[u8]) -> Option<Vec<i16>> {
    if block.len() < 8 {
        return None;
    }
    let l_pred = i16::from_le_bytes([block[0], block[1]]);
    let l_idx = (block[2] as i32).clamp(0, 88);
    let r_pred = i16::from_le_bytes([block[4], block[5]]);
    let r_idx = (block[6] as i32).clamp(0, 88);

    let mut left = ImaChannelState {
        predictor: l_pred as i32,
        index: l_idx,
    };
    let mut right = ImaChannelState {
        predictor: r_pred as i32,
        index: r_idx,
    };

    let data = &block[8..];
    let mut out = Vec::with_capacity((1 + data.len()) * 2);
    out.push(l_pred);
    out.push(r_pred);
    for &byte in data {
        let ln = byte & 0x0F;
        let rn = (byte >> 4) & 0x0F;
        out.push(left.decode_nibble(ln));
        out.push(right.decode_nibble(rn));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_packet_round_trips_little_endian() {
        let payload = [0x11, 0x22, 0x33, 0x44];
        let pkt = AudioPacket {
            codec: AudioCodec::Pcm16,
            channels: 2,
            host_muted: true,
            sample_rate: 48_000,
            ts_us: 1_234_567,
            payload: &payload,
        };
        let wire = pkt.encode();
        assert_eq!(wire.len(), AUDIO_HEADER_LEN + 4);
        assert_eq!(wire[0], AUDIO_KIND);
        assert_eq!(wire[1], 0x01);
        assert_eq!(wire[2], 2);
        assert_eq!(wire[3], AUDIO_FLAG_HOST_MUTED);
        assert_eq!(AudioPacket::parse(&wire), Some(pkt));
    }

    #[test]
    fn ima_adpcm_stereo_round_trips_sine_wave_with_high_fidelity() {
        let frames = 480usize; // 10ms @ 48kHz
        let mut pcm = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let t = i as f64 / 48_000.0;
            let l = ((2.0 * std::f64::consts::PI * 440.0 * t).sin() * 18_000.0) as i16;
            let r = ((2.0 * std::f64::consts::PI * 880.0 * t).sin() * 14_000.0) as i16;
            pcm.push(l);
            pcm.push(r);
        }
        let encoded = encode_ima_adpcm_stereo(&pcm);
        // 480 frames * 4 bytes = 1920 bytes PCM -> 487 bytes ADPCM (~4:1 compression)
        assert_eq!(encoded.len(), 8 + frames - 1);
        let decoded = decode_ima_adpcm_stereo(&encoded).unwrap();
        assert_eq!(decoded.len(), pcm.len());
        let max_err = pcm
            .iter()
            .zip(decoded.iter())
            .map(|(&a, &b)| (a as i32 - b as i32).abs())
            .max()
            .unwrap();
        assert!(max_err < 1200, "unexpectedly high ADPCM error: {max_err}");
    }

    #[test]
    fn audio_control_messages_round_trip() {
        let req = AudioClientMsg::SetHostMute { muted: true };
        let json = serde_json::to_string(&req).unwrap();
        assert_eq!(serde_json::from_str::<AudioClientMsg>(&json).unwrap(), req);

        let resp = AudioServerMsg::Ready {
            sample_rate: 48_000,
            channels: 2,
            codec: AudioCodec::Pcm16,
            host_muted: true,
            capture_mode: "process_loopback".to_string(),
        };
        let rjson = serde_json::to_string(&resp).unwrap();
        assert_eq!(serde_json::from_str::<AudioServerMsg>(&rjson).unwrap(), resp);
    }
}
