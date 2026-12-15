use serde::{Deserialize, Serialize};

use crate::adaptive::QualityTier;
use crate::api::{DeviceRecord, UserInfo};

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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonStatus {
    pub logged_in: bool,
    pub user: Option<UserInfo>,
    pub device_id: Option<String>,
    pub virtual_ip: Option<String>,
    pub allow_remote: bool,
    pub keep_awake: bool,
    pub prefer_virtual_display: bool,
    pub active_controlled_by: Option<String>,
    #[serde(default)]
    pub active_controlling: Option<String>,
    pub mesh_peers: Vec<MeshPeerStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeStatus {
    pub easytier_ready: bool,
    pub capture_ready: bool,
    pub encoder_name: Option<String>,
    pub is_elevated_or_service: bool,
    pub active_stream_target: Option<String>,
    pub active_quality_tier: Option<QualityTier>,
    pub last_probe_mbps: Option<f64>,
    pub last_probe_rtt_ms: Option<f64>,
    pub easytier_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateStatus {
    pub current_version: String,
    pub current_build: u64,
    pub auto_update_enabled: bool,
    pub push_connected: bool,
    pub state: String,
    pub latest_version: Option<String>,
    pub latest_build: Option<u64>,
    pub latest_notes: Option<String>,
    pub last_checked_at: Option<i64>,
    pub last_error: Option<String>,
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
    pub used_virtual_display: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum IpcRequest {
    Ping,
    GetStatus,
    GetDisplayStatus,
    SendEmailOtp {
        email: String,
    },
    LoginWithOtp {
        email: String,
        code: String,
        device_name: Option<String>,
    },
    Register {
        email: String,
        password: String,
        device_name: Option<String>,
    },
    Login {
        email: String,
        password: String,
        device_name: Option<String>,
    },
    Logout,
    ListDevices,
    RenameDevice {
        device_id: String,
        device_name: String,
    },
    DeleteDevice {
        device_id: String,
    },
    SetAllowRemote {
        allow: bool,
    },
    SetKeepAwake {
        enabled: bool,
    },
    SetPreferVirtualDisplay {
        prefer: bool,
    },
    GetRuntimeStatus,
    GetActiveMeshSecret,
    StartMesh {
        network_name: String,
        network_secret: String,
        peer_uris: Vec<String>,
        hostname: Option<String>,
        #[serde(default)]
        ipv4: Option<String>,
    },
    StopMesh,
    StartRemoteControl {
        target_ip: String,
        target_name: String,
        mesh_secret: String,
        quality_mode: String,
        force_virtual_display: bool,
    },
    SwitchStreamQuality {
        quality_mode: String,
    },
    DisconnectSession,
    /// Marks that this machine is (or stops) actively controlling another device.
    SetControllingTarget {
        target: Option<String>,
    },
    GetUpdateStatus,
    CheckUpdateNow,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcResponse {
    Pong,
    OtpSent {
        expires_in: i64,
        retry_after: i64,
        dev_code: Option<String>,
    },
    Status {
        status: DaemonStatus,
    },
    RuntimeStatus {
        runtime: RuntimeStatus,
    },
    MeshSecret {
        secret: Option<String>,
    },
    StreamConnected {
        result: StreamConnectResult,
    },
    DisplayStatus {
        report: DisplayReport,
    },
    Devices {
        devices: Vec<DeviceRecord>,
    },
    QualityRecommendation {
        tier: QualityTier,
    },
    UpdateStatus {
        update: UpdateStatus,
    },
    Ok,
    Error {
        code: String,
        message: String,
    },
}
