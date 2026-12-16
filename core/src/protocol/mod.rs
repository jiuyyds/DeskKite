//! SteedDesk WebSocket streaming protocol and platform-independent video helpers.
//! Authentication, transport, capture and input injection belong to each host.

pub mod abr;
pub mod annex_b;
pub mod audio;
pub mod clipboard;
pub mod control;
pub mod input;
pub mod scale;
pub mod terminal;
pub mod video;

pub use abr::{AbrController, AbrStepOutcome};
pub use annex_b::{AnnexBStream, EncodedFrame, VideoCodec};
pub use audio::{AudioClientMsg, AudioCodec, AudioPacket, AudioServerMsg, AUDIO_HEADER_LEN};
pub use control::{ControlCommand, HelloPayload, ServerMessage, StreamConfig, StreamOptions};
pub use input::{encode_input_packet, parse_input_packet, InputCommand};
pub use terminal::{TerminalClientMsg, TerminalServerMsg};
pub use video::{VideoPacket, VIDEO_HEADER_LEN};

pub const DEFAULT_STREAM_PORT: u16 = 48191;
