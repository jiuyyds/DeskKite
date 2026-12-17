//! JSON messages and WebSocket handshake settings shared by viewers and hosts.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use super::abr::{bitrate_ceiling, clamp_bitrate};
use super::annex_b::VideoCodec;
use super::scale::{clamp_max_height, clamp_max_width};

/// Client-to-host messages. Config updates can omit unchanged fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ControlCommand {
    RequestKeyframe,
    FallbackH264,
    Pong {
        ts_ms: u64,
    },
    ClientStats {
        decode_queue: u32,
        #[serde(skip_serializing_if = "Option::is_none")]
        recv_fps: Option<u32>,
    },
    SetPrivacyScreen {
        enabled: bool,
    },
    Config(StreamConfig),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bitrate_kbps: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_abr: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_res_locked: Option<bool>,
}

/// Host-to-client messages. The hello message is repeated after a codec or size change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    Hello(HelloPayload),
    Ping {
        ts_ms: u64,
    },
    Telemetry {
        target_kbps: u32,
        actual_kbps: u32,
        rtt_ms: u32,
        codec: VideoCodec,
        encoder: String,
        fps: u32,
    },
    Error {
        message: String,
    },
    PrivacyScreenState {
        active: bool,
        reason: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelloPayload {
    pub width: u32,
    pub height: u32,
    pub src_width: u32,
    pub src_height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub encoder: String,
    pub codec: String,
    pub codec_family: VideoCodec,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub supports_text_input: bool,
}

pub fn clamp_fps(fps: u32) -> u32 {
    fps.clamp(10, 120)
}

/// Initial stream preferences, excluding the credentials checked by the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamOptions {
    pub max_width: u32,
    pub max_height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub prefer_hevc: bool,
    pub auto_abr: bool,
    pub view_only: bool,
    pub res_locked: Option<bool>,
}

impl StreamOptions {
    pub fn from_query(params: &HashMap<String, String>) -> Self {
        let number = |key: &str, fallback: u32| {
            params
                .get(key)
                .and_then(|s| s.parse().ok())
                .unwrap_or(fallback)
        };
        Self {
            max_width: clamp_max_width(number("width", 0)),
            max_height: clamp_max_height(number("height", 0)),
            fps: clamp_fps(number("fps", 60)),
            bitrate_kbps: clamp_bitrate(number("bitrate", 10_000)),
            prefer_hevc: params
                .get("codecs")
                .is_some_and(|s| s.split(',').any(|c| c.trim().eq_ignore_ascii_case("hevc"))),
            auto_abr: params
                .get("abr")
                .map(|s| s != "0" && !s.eq_ignore_ascii_case("false"))
                .unwrap_or(true),
            view_only: params
                .get("view_only")
                .map(|s| s == "1" || s.eq_ignore_ascii_case("true"))
                .unwrap_or(false),
            res_locked: params.get("res_locked").map(|s| {
                s == "1" || s.eq_ignore_ascii_case("true")
            }),
        }
    }

    pub fn user_res_locked(&self) -> bool {
        if let Some(explicit) = self.res_locked {
            return explicit || !self.auto_abr;
        }
        (self.max_width > 0 && self.max_height > 0) || !self.auto_abr
    }

    pub fn max_bitrate_kbps(&self) -> u32 {
        bitrate_ceiling(self.bitrate_kbps, self.auto_abr)
    }
}

pub fn parse_query_params(query: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(k.to_string(), percent_decode(v));
        }
    }
    map
}

fn percent_decode(input: &str) -> String {
    let mut bytes = Vec::with_capacity(input.len());
    let raw = input.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'+' {
            bytes.push(b' ');
            i += 1;
        } else if raw[i] == b'%' && i + 2 < raw.len() {
            if let Ok(hex_str) = std::str::from_utf8(&raw[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    bytes.push(val);
                    i += 3;
                    continue;
                }
            }
            bytes.push(raw[i]);
            i += 1;
        } else {
            bytes.push(raw[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&bytes).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn viewer_recognizes_hello_with_source_resolution_and_codec() {
        let json = json!({
            "type": "hello", "width": 1920, "height": 1080,
            "src_width": 2560, "src_height": 1440,
            "fps": 60, "bitrate_kbps": 6000, "encoder": "MFT",
            "codec": "avc1.4D0028", "codec_family": "H.264"
        });
        let hello = ServerMessage::Hello(HelloPayload {
            width: 1920,
            height: 1080,
            src_width: 2560,
            src_height: 1440,
            fps: 60,
            bitrate_kbps: 6000,
            encoder: "MFT".into(),
            codec: "avc1.4D0028".into(),
            codec_family: VideoCodec::H264,
            supports_text_input: false,
        });
        assert_eq!(serde_json::to_value(&hello).unwrap(), json);
        assert_eq!(
            serde_json::from_value::<ServerMessage>(json.clone()).unwrap(),
            hello
        );
        let mut upgraded = json;
        upgraded["supports_text_input"] = json!(true);
        let message: ServerMessage = serde_json::from_value(upgraded.clone()).unwrap();
        assert_eq!(serde_json::to_value(message).unwrap(), upgraded);
    }

    #[test]
    fn status_and_control_messages_round_trip_without_null_fields() {
        for json in [
            json!({"type":"ping","ts_ms":8000}),
            json!({"type":"telemetry","actual_kbps":1203,"target_kbps":1600,
                "rtt_ms":28,"codec":"HEVC","encoder":"MFT","fps":30}),
            json!({"type":"error","message":"disconnected"}),
            json!({"type":"privacy_screen_state","active":true,"reason":"enabled"}),
            json!({"type":"privacy_screen_state","active":false,"reason":"error","message":"failed"}),
        ] {
            let msg = serde_json::from_value::<ServerMessage>(json.clone()).unwrap();
            assert_eq!(serde_json::to_value(msg).unwrap(), json);
        }
        for json in [
            json!({"type":"pong","ts_ms":8000}),
            json!({"type":"client_stats","decode_queue":1,"recv_fps":31}),
            json!({"type":"request_keyframe"}),
            json!({"type":"fallback_h264"}),
            json!({"type":"set_privacy_screen","enabled":true}),
            json!({"type":"config","auto_abr":false}),
            json!({"type":"config","max_width":0,"max_height":0,"bitrate_kbps":6000,
                "fps":60,"auto_abr":true,"user_res_locked":false}),
        ] {
            let cmd = serde_json::from_value::<ControlCommand>(json.clone()).unwrap();
            assert_eq!(serde_json::to_value(cmd).unwrap(), json);
        }
        assert!(serde_json::from_value::<ControlCommand>(json!({
            "type":"config","max_width":-1
        }))
        .is_err());
    }

    #[test]
    fn stream_query_decodes_percent_escapes_and_limits_viewer_settings() {
        let params = parse_query_params(
            "controller=%E6%A1%8C%E9%9D%A2+A&secret=a%2Bb%3D&width=1&height=9000&fps=200&bitrate=100&codecs=h264%2CHeVc&abr=0",
        );
        assert_eq!(params["controller"], "桌面 A");
        assert_eq!(params["secret"], "a+b=");
        let options = StreamOptions::from_query(&params);
        assert_eq!((options.max_width, options.max_height), (640, 4320));
        assert_eq!(options.fps, 120);
        assert_eq!(options.bitrate_kbps, 400);
        assert_eq!(options.max_bitrate_kbps(), 400);
        assert!(!options.auto_abr);
        assert!(options.user_res_locked());
        assert!(options.prefer_hevc);
    }

    #[test]
    fn missing_settings_use_native_size_and_adaptive_bitrate() {
        let options = StreamOptions::from_query(&parse_query_params("fps=bad&width=0&height=0"));
        assert_eq!((options.max_width, options.max_height), (0, 0));
        assert_eq!((options.fps, options.bitrate_kbps), (60, 10000));
        assert_eq!(options.max_bitrate_kbps(), 16000);
        assert!(options.auto_abr);
        assert!(!options.user_res_locked());
        assert!(!options.prefer_hevc);
        assert!(!options.view_only);
    }

    #[test]
    fn parses_view_only_flag_from_query() {
        assert!(StreamOptions::from_query(&parse_query_params("view_only=1")).view_only);
        assert!(StreamOptions::from_query(&parse_query_params("view_only=TRUE")).view_only);
        assert!(!StreamOptions::from_query(&parse_query_params("view_only=0")).view_only);
    }

    #[test]
    fn explicit_res_locked_zero_allows_auto_abr_to_recover_native_resolution() {
        let auto_low_start = StreamOptions::from_query(&parse_query_params(
            "width=1920&height=1080&abr=1&res_locked=0",
        ));
        assert!(auto_low_start.auto_abr);
        assert!(!auto_low_start.user_res_locked());

        let manual_locked = StreamOptions::from_query(&parse_query_params(
            "width=1920&height=1080&abr=1&res_locked=1",
        ));
        assert!(manual_locked.user_res_locked());
    }
}
