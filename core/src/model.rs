//! Values shared across client and host platform boundaries.
use crate::adaptive::QualityTier;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisplayItem {
    pub source_id: u32,
    pub target_id: u32,
    pub output_technology: String,
    pub is_virtual: bool,
    pub target_available: bool,
    pub refresh_hz: f64,
    pub friendly_name: String,
    pub device_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisplayReport {
    pub active_path_count: usize,
    pub physical_active_count: usize,
    pub virtual_active_count: usize,
    pub should_use_virtual_display: bool,
    pub displays: Vec<DisplayItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeshPeerStatus {
    pub ipv4: String,
    pub hostname: String,
    pub is_p2p: bool,
    pub route_label: String,
    pub latency_ms: Option<f64>,
    pub loss_rate_pct: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteKind {
    Lan,
    #[default]
    P2p,
    Relay,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamConnectResult {
    pub target_ip: String,
    pub stream_port: u16,
    pub mesh_secret: String,
    pub target_name: String,
    pub app_name: String,
    pub tier: QualityTier,
    pub measured_mbps: f64,
    pub measured_rtt_ms: f64,
    pub is_p2p: bool,
    #[serde(default)]
    pub route: RouteKind,
    pub used_virtual_display: bool,
}
