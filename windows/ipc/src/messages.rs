use freedesk_core::adaptive::QualityTier;
use freedesk_core::api::{DeviceRecord, UserInfo};
use freedesk_core::lan::{LanPeer, PendingLanRequest};
use freedesk_core::model::{DisplayReport, MeshPeerStatus, StreamConnectResult};
use serde::{Deserialize, Serialize};

fn default_true() -> bool {
    true
}

fn default_p2p_wait_ms() -> u64 {
    3_000
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonStatus {
    pub logged_in: bool,
    pub user: Option<UserInfo>,
    pub device_id: Option<String>,
    pub virtual_ip: Option<String>,
    #[serde(default)]
    pub lan_ips: Vec<String>,
    pub allow_remote: bool,
    pub keep_awake: bool,
    pub prefer_virtual_display: bool,
    #[serde(default = "default_true")]
    pub lan_discoverable: bool,
    pub active_controlled_by: Option<String>,
    #[serde(default)]
    pub active_controlling: Option<String>,
    pub mesh_peers: Vec<MeshPeerStatus>,
    #[serde(default)]
    pub lan_peers: Vec<LanPeer>,
    #[serde(default)]
    pub pending_lan_request: Option<PendingLanRequest>,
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
    CompletePendingLoginWithEviction {
        evict_device_id: String,
        device_name: Option<String>,
    },
    CancelPendingLogin,
    SetPasswordWithOtp {
        code: String,
        new_password: String,
    },
    ChangePassword {
        old_password: String,
        new_password: String,
    },
    ResetPasswordWithOtp {
        email: String,
        code: String,
        new_password: String,
    },
    Logout,
    ListDevices,
    ReorderDevices {
        device_ids: Vec<String>,
    },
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
    SetLanDiscoverable {
        enabled: bool,
    },
    RefreshLanPeers,
    RespondLanRequest {
        request_id: String,
        approve: bool,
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
        #[serde(default)]
        pairing_code: Option<String>,
    },
    StopMesh,
    WaitP2pReady {
        target_ip: String,
        #[serde(default = "default_p2p_wait_ms")]
        timeout_ms: u64,
    },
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
    DeviceLimitReached {
        max_devices: u32,
        message: String,
        devices: Vec<DeviceRecord>,
    },
    RuntimeStatus {
        runtime: RuntimeStatus,
    },
    MeshSecret {
        secret: Option<String>,
    },
    P2pReady {
        peers: Vec<MeshPeerStatus>,
        is_p2p: bool,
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

impl IpcResponse {
    /// Commands without a return payload require an explicit daemon acknowledgement.
    pub fn into_ack(self) -> Result<(), String> {
        match self {
            Self::Ok => Ok(()),
            Self::Error { message, .. } => Err(message),
            _ => Err("守护服务返回了意外的响应".into()),
        }
    }
}
