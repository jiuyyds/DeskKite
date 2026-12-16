//! Windows bidirectional shared clipboard engine (Win32 listener, DIB<->PNG codec, and chunked WebSocket file sync).

pub mod image_codec;
pub mod sync_engine;
pub mod transport;
#[cfg(windows)]
pub mod win32;

pub use freedesk_core::protocol::clipboard::*;

use std::path::PathBuf;

pub fn default_host_staging_dir() -> PathBuf {
    let pd = std::env::var("ProgramData").unwrap_or_else(|_| r"C:\ProgramData".to_string());
    PathBuf::from(pd).join("FreeDesk").join("clipboard")
}

pub fn default_controller_staging_dir() -> PathBuf {
    std::env::temp_dir().join("SteedDesk").join("clipboard")
}
