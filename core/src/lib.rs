//! Portable SteedDesk client and host logic. OS integration lives in the platform projects.
pub mod adaptive;
pub mod api;
pub mod connection;
pub mod lan;
pub mod mesh;
pub mod model;
pub mod pairing;
pub mod protocol;
pub mod session;

pub const DEFAULT_API_BASE_URL: &str = "https://freedesk-api.xiaojiu.men";
