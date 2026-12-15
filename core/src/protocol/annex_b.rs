//! H.264 and HEVC bitstream handling, independent of the platform encoder.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VideoCodec {
    #[serde(rename = "HEVC")]
    Hevc,
    #[serde(rename = "H.264")]
    H264,
}

impl VideoCodec {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hevc => "HEVC",
            Self::H264 => "H.264",
        }
    }
}

pub struct EncodedFrame {
    pub data: Vec<u8>,
    pub is_keyframe: bool,
    pub codec_string: String,
}

/// One cache per encoder instance. Recreate it after changing resolution or codec.
pub struct AnnexBStream {
    codec: VideoCodec,
    cached_vps: Option<Vec<u8>>,
    cached_sps: Option<Vec<u8>>,
    cached_pps: Option<Vec<u8>>,
    codec_string: String,
}

impl AnnexBStream {
    pub fn new(codec: VideoCodec, width: u32, height: u32) -> Self {
        let codec_string = match codec {
            VideoCodec::Hevc => {
                if width > 1920 || height > 1080 {
                    "hev1.1.6.L150.B0".to_string()
                } else {
                    "hev1.1.6.L123.B0".to_string()
                }
            }
            VideoCodec::H264 => "avc1.4D0028".to_string(),
        };
        Self {
            codec,
            cached_vps: None,
            cached_sps: None,
            cached_pps: None,
            codec_string,
        }
    }

    pub fn codec(&self) -> VideoCodec {
        self.codec
    }

    pub fn codec_string(&self) -> &str {
        &self.codec_string
    }

    pub fn process(&mut self, raw: Vec<u8>) -> EncodedFrame {
        match self.codec {
            VideoCodec::Hevc => {
                let (final_bytes, is_keyframe, vps, sps, pps) = process_hevc_annex_b_packet(
                    &raw,
                    self.cached_vps.as_deref(),
                    self.cached_sps.as_deref(),
                    self.cached_pps.as_deref(),
                );
                if let Some(v) = vps {
                    self.cached_vps = Some(v);
                }
                if let Some(s) = sps {
                    if let Some(parsed) = parse_hevc_codec_string(&s) {
                        self.codec_string = parsed;
                    }
                    self.cached_sps = Some(s);
                }
                if let Some(p) = pps {
                    self.cached_pps = Some(p);
                }
                EncodedFrame {
                    data: final_bytes,
                    is_keyframe,
                    codec_string: self.codec_string.clone(),
                }
            }
            VideoCodec::H264 => {
                let (final_bytes, is_keyframe, sps, pps) = process_annex_b_packet(
                    &raw,
                    self.cached_sps.as_deref(),
                    self.cached_pps.as_deref(),
                );
                if let Some(s) = sps {
                    if s.len() >= 4 {
                        self.codec_string = format!("avc1.{:02X}{:02X}{:02X}", s[1], s[2], s[3]);
                    }
                    self.cached_sps = Some(s);
                }
                if let Some(p) = pps {
                    self.cached_pps = Some(p);
                }
                EncodedFrame {
                    data: final_bytes,
                    is_keyframe,
                    codec_string: self.codec_string.clone(),
                }
            }
        }
    }
}

/// Scans an Annex-B byte buffer for NAL units, extracts SPS/PPS, detects IDR keyframes (type 5),
/// and ensures SPS+PPS precede any IDR keyframe that lacks them inline.
pub fn process_annex_b_packet(
    raw: &[u8],
    cached_sps: Option<&[u8]>,
    cached_pps: Option<&[u8]>,
) -> (Vec<u8>, bool, Option<Vec<u8>>, Option<Vec<u8>>) {
    let mut sps: Option<Vec<u8>> = None;
    let mut pps: Option<Vec<u8>> = None;
    let mut is_keyframe = false;

    for nal in split_annex_b_nals(raw) {
        if nal.is_empty() {
            continue;
        }
        let nal_type = nal[0] & 0x1F;
        match nal_type {
            7 => sps = Some(nal.to_vec()),
            8 => pps = Some(nal.to_vec()),
            5 => is_keyframe = true,
            _ => {}
        }
    }

    if is_keyframe && (sps.is_none() || pps.is_none()) {
        let eff_sps = sps.as_deref().or(cached_sps);
        let eff_pps = pps.as_deref().or(cached_pps);
        if let (Some(s), Some(p)) = (eff_sps, eff_pps) {
            let mut out = Vec::with_capacity(8 + s.len() + p.len() + raw.len());
            if sps.is_none() {
                out.extend_from_slice(&[0, 0, 0, 1]);
                out.extend_from_slice(s);
            }
            if pps.is_none() {
                out.extend_from_slice(&[0, 0, 0, 1]);
                out.extend_from_slice(p);
            }
            out.extend_from_slice(raw);
            return (out, true, sps, pps);
        }
    }

    (raw.to_vec(), is_keyframe, sps, pps)
}

/// Scans an HEVC Annex-B byte buffer for NAL units, extracts VPS/SPS/PPS, detects IRAP keyframes
/// (IDR/CRA types 19..=21), and ensures VPS+SPS+PPS precede any keyframe missing them inline.
pub fn process_hevc_annex_b_packet(
    raw: &[u8],
    cached_vps: Option<&[u8]>,
    cached_sps: Option<&[u8]>,
    cached_pps: Option<&[u8]>,
) -> (
    Vec<u8>,
    bool,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
) {
    let mut vps: Option<Vec<u8>> = None;
    let mut sps: Option<Vec<u8>> = None;
    let mut pps: Option<Vec<u8>> = None;
    let mut is_keyframe = false;

    for nal in split_annex_b_nals(raw) {
        if nal.is_empty() {
            continue;
        }
        let nal_type = (nal[0] >> 1) & 0x3F;
        match nal_type {
            32 => vps = Some(nal.to_vec()),
            33 => sps = Some(nal.to_vec()),
            34 => pps = Some(nal.to_vec()),
            19..=21 => is_keyframe = true,
            _ => {}
        }
    }

    if is_keyframe && (vps.is_none() || sps.is_none() || pps.is_none()) {
        let eff_vps = vps.as_deref().or(cached_vps);
        let eff_sps = sps.as_deref().or(cached_sps);
        let eff_pps = pps.as_deref().or(cached_pps);
        if let (Some(v), Some(s), Some(p)) = (eff_vps, eff_sps, eff_pps) {
            let mut out = Vec::with_capacity(12 + v.len() + s.len() + p.len() + raw.len());
            if vps.is_none() {
                out.extend_from_slice(&[0, 0, 0, 1]);
                out.extend_from_slice(v);
            }
            if sps.is_none() {
                out.extend_from_slice(&[0, 0, 0, 1]);
                out.extend_from_slice(s);
            }
            if pps.is_none() {
                out.extend_from_slice(&[0, 0, 0, 1]);
                out.extend_from_slice(p);
            }
            out.extend_from_slice(raw);
            return (out, true, vps, sps, pps);
        }
    }

    (raw.to_vec(), is_keyframe, vps, sps, pps)
}

/// Extracts RFC 6381 `hev1.<profile>.<compat>.<tier><level>.B0` codec string from an HEVC SPS NAL
/// (excluding start code, starting at the 2-byte HEVC NAL header).
pub fn parse_hevc_codec_string(sps_nal: &[u8]) -> Option<String> {
    if sps_nal.len() < 15 {
        return None;
    }
    // Strip emulation prevention bytes (00 00 03 -> 00 00) from RBSP starting after 2-byte NAL header
    let mut rbsp = Vec::with_capacity(sps_nal.len());
    let mut i = 2usize;
    while i < sps_nal.len() && rbsp.len() < 16 {
        if i + 2 < sps_nal.len() && sps_nal[i] == 0 && sps_nal[i + 1] == 0 && sps_nal[i + 2] == 3 {
            rbsp.push(0);
            rbsp.push(0);
            i += 3;
        } else {
            rbsp.push(sps_nal[i]);
            i += 1;
        }
    }
    // Byte 0: vps_id(4) | max_sub_layers_minus1(3) | temporal_id_nesting(1)
    // Byte 1: profile_space(2) | tier_flag(1) | profile_idc(5)
    // Bytes 2..6: general_profile_compatibility_flags (32 bits, bit-reversed in RFC 6381 hex)
    // Bytes 6..12: general_constraint_indicator_flags (48 bits)
    // Byte 12: general_level_idc (8 bits)
    if rbsp.len() < 13 {
        return None;
    }
    let tier = if (rbsp[1] & 0x20) != 0 { 'H' } else { 'L' };
    let profile_idc = rbsp[1] & 0x1F;
    let level_idc = rbsp[12];
    if profile_idc == 0 || level_idc == 0 {
        return None;
    }
    let compat_be = u32::from_be_bytes([rbsp[2], rbsp[3], rbsp[4], rbsp[5]]);
    let compat_rev = compat_be.reverse_bits();
    let compat_hex = if compat_rev == 0 {
        "6".to_string()
    } else {
        format!("{compat_rev:X}")
    };
    Some(format!(
        "hev1.{profile_idc}.{compat_hex}.{tier}{level_idc}.B0"
    ))
}

pub fn split_annex_b_nals(data: &[u8]) -> Vec<&[u8]> {
    let mut starts: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i + 2 < data.len() {
        if i + 3 < data.len()
            && data[i] == 0
            && data[i + 1] == 0
            && data[i + 2] == 0
            && data[i + 3] == 1
        {
            starts.push((i, 4));
            i += 4;
        } else if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push((i, 3));
            i += 3;
        } else {
            i += 1;
        }
    }

    let mut out = Vec::with_capacity(starts.len());
    for idx in 0..starts.len() {
        let content_start = starts[idx].0 + starts[idx].1;
        let content_end = if idx + 1 < starts.len() {
            starts[idx + 1].0
        } else {
            data.len()
        };
        if content_start <= content_end {
            out.push(&data[content_start..content_end]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_sps_pps_and_prepends_before_idr_when_missing() {
        let sps_bytes = [0x67u8, 0x4D, 0x00, 0x28, 0xAB];
        let pps_bytes = [0x68u8, 0xEE, 0x3C, 0x80];
        let idr_only = [0x00u8, 0x00, 0x00, 0x01, 0x65, 0x88, 0x84];

        let (out, is_kf, _, _) =
            process_annex_b_packet(&idr_only, Some(&sps_bytes), Some(&pps_bytes));
        assert!(is_kf);
        let nals = split_annex_b_nals(&out);
        assert_eq!(nals.len(), 3);
        assert_eq!(nals[0], &sps_bytes);
        assert_eq!(nals[1], &pps_bytes);
        assert_eq!(nals[2], &[0x65, 0x88, 0x84]);
    }

    #[test]
    fn detects_delta_frame_without_prepending() {
        let p_frame = [0x00u8, 0x00, 0x01, 0x41, 0x9A, 0x11];
        let (out, is_kf, sps, pps) = process_annex_b_packet(&p_frame, None, None);
        assert!(!is_kf);
        assert!(sps.is_none());
        assert!(pps.is_none());
        assert_eq!(out, p_frame);
    }

    #[test]
    fn extracts_hevc_vps_sps_pps_and_prepends_before_idr() {
        let vps_bytes = [0x40u8, 0x01, 0x0C, 0x01];
        let sps_bytes = [0x42u8, 0x01, 0x01, 0x01];
        let pps_bytes = [0x44u8, 0x01, 0xC1, 0x72];
        let idr_only = [0x00u8, 0x00, 0x00, 0x01, 0x26, 0x01, 0xAF];

        let (out, is_kf, _, _, _) = process_hevc_annex_b_packet(
            &idr_only,
            Some(&vps_bytes),
            Some(&sps_bytes),
            Some(&pps_bytes),
        );
        assert!(is_kf);
        let nals = split_annex_b_nals(&out);
        assert_eq!(nals.len(), 4);
        assert_eq!(nals[0], &vps_bytes);
        assert_eq!(nals[1], &sps_bytes);
        assert_eq!(nals[2], &pps_bytes);
        assert_eq!(nals[3], &[0x26, 0x01, 0xAF]);
    }

    #[test]
    fn leaves_hevc_trail_frame_untouched() {
        let trail = [0x00u8, 0x00, 0x00, 0x01, 0x02, 0x01, 0xD0];
        let (out, is_kf, vps, sps, pps) = process_hevc_annex_b_packet(&trail, None, None, None);
        assert!(!is_kf);
        assert!(vps.is_none());
        assert!(sps.is_none());
        assert!(pps.is_none());
        assert_eq!(out, trail);
    }

    #[test]
    fn parses_hevc_sps_profile_and_level_to_rfc6381_string() {
        // NAL header (0x42, 0x01), RBSP: byte0=0x01, byte1=0x01 (Main, Low tier),
        // compat=0x60000000 (bit-reversed -> 0x6), constraints=6 bytes, level=123 (L4.1)
        let sps = [
            0x42u8, 0x01, 0x01, 0x01, 0x60, 0x00, 0x00, 0x03, 0x00, 0x90, 0x00, 0x00, 0x03, 0x00,
            0x00, 0x03, 0x00, 0x7B,
        ];
        assert_eq!(
            parse_hevc_codec_string(&sps).as_deref(),
            Some("hev1.1.6.L123.B0")
        );
    }

    #[test]
    fn h264_state_reuses_parameter_sets_and_updates_codec_label() {
        let mut stream = AnnexBStream::new(VideoCodec::H264, 1920, 1080);
        assert_eq!(stream.codec_string(), "avc1.4D0028");
        let raw = vec![
            0, 0, 1, 0x67, 0x64, 0, 0x29, 0, 0, 0, 1, 0x68, 0xaa, 0, 0, 1, 0x65,
        ];
        let inline = stream.process(raw.clone());
        assert_eq!(inline.data, raw);
        assert_eq!(inline.codec_string, "avc1.640029");
        let next = stream.process(vec![0, 0, 1, 0x65, 0x12]);
        assert!(next.is_keyframe);
        assert_eq!(
            next.data,
            [0, 0, 0, 1, 0x67, 0x64, 0, 0x29, 0, 0, 0, 1, 0x68, 0xaa, 0, 0, 1, 0x65, 0x12]
        );
    }

    #[test]
    fn hevc_codec_fallback_survives_incomplete_sps() {
        let mut stream = AnnexBStream::new(VideoCodec::Hevc, 3840, 2160);
        let frame = stream.process(vec![0, 0, 1, 0x42, 1, 1]);
        assert_eq!(frame.codec_string, "hev1.1.6.L150.B0");
        assert!(!frame.is_keyframe);
    }
}
