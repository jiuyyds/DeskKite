pub mod adaptive;
pub mod api;
pub mod ipc;
pub mod pairing;

pub const DEFAULT_API_BASE_URL: &str = "https://freedesk-api.xiaojiu.men";
pub const NAMED_PIPE_PATH: &str = r"\\.\pipe\freedesk-daemon";
