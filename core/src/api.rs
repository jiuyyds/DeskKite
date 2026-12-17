use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::DEFAULT_API_BASE_URL;

fn default_true() -> bool {
    true
}

/// Derives a deterministic UUID-formatted `device_id` from a stable hardware machine fingerprint
/// (e.g. Windows `MachineGuid`) and an account identifier (email or user_id).
/// Ensures the same physical PC under the same account always maps to the same device record
/// even when the user changes `device_name`, switches Wi-Fi/Ethernet, or changes IP.
pub fn derive_stable_device_id(machine_fingerprint: &str, account_key: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"steeddesk-device-v1:");
    hasher.update(machine_fingerprint.trim().to_ascii_lowercase().as_bytes());
    hasher.update(b":");
    hasher.update(account_key.trim().to_ascii_lowercase().as_bytes());
    let digest = hasher.finalize();
    let mut b = [0u8; 16];
    b.copy_from_slice(&digest[..16]);
    b[6] = (b[6] & 0x0f) | 0x50; // version 5 style
    b[8] = (b[8] & 0x3f) | 0x80; // RFC 4122 variant
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

pub const PLATFORM: &str = std::env::consts::OS;
pub const ARCH: &str = if cfg!(target_arch = "x86_64") {
    "x64"
} else if cfg!(target_arch = "aarch64") {
    "arm64"
} else {
    std::env::consts::ARCH
};

#[derive(Debug, Error)]
pub enum ApiError {
    #[error("http transport error: {0}")]
    Transport(#[from] reqwest::Error),
    #[error("api error ({status}) {code}: {message}")]
    Remote {
        status: u16,
        code: String,
        message: String,
    },
    #[error("{message}")]
    DeviceLimitReached {
        max_devices: u32,
        message: String,
        devices: Vec<DeviceRecord>,
    },
    #[error("unexpected api response: {0}")]
    InvalidResponse(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserInfo {
    pub id: String,
    pub email: String,
    #[serde(default = "default_true")]
    pub has_password: bool,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MeshCredentials {
    pub network_name: String,
    pub network_secret: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthSessionResponse {
    pub ok: bool,
    pub access_token: String,
    pub refresh_token: String,
    pub token_type: String,
    pub expires_in: i64,
    pub user: UserInfo,
    pub mesh: MeshCredentials,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicNode {
    pub uri: String,
    pub region: String,
    pub priority: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkBootstrapResponse {
    pub ok: bool,
    pub mesh: MeshCredentials,
    pub public_nodes: Vec<PublicNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceRecord {
    pub id: String,
    pub user_id: String,
    pub device_name: String,
    pub hostname: String,
    pub os: String,
    pub device_pubkey: Option<String>,
    #[serde(default)]
    pub machine_id: Option<String>,
    pub virtual_ip: Option<String>,
    #[serde(default)]
    pub lan_ips: Vec<String>,
    pub allow_remote: bool,
    pub prefer_virtual_display: bool,
    #[serde(default)]
    pub is_offline: bool,
    #[serde(default)]
    pub sort_order: i64,
    pub last_seen_at: i64,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterDeviceRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub device_name: String,
    pub hostname: String,
    pub os: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_pubkey: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub virtual_ip: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lan_ips: Vec<String>,
    pub allow_remote: bool,
    pub prefer_virtual_display: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evict_device_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PatchDeviceRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allow_remote: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prefer_virtual_display: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub virtual_ip: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_pubkey: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lan_ips: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppReleaseInfo {
    pub version: String,
    pub build: u64,
    pub platform: String,
    pub arch: String,
    pub kind: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub notes: String,
    pub mandatory: bool,
    pub published_at: i64,
    pub download_url: String,
}

impl AppReleaseInfo {
    fn matches_target(&self, platform: &str, arch: &str) -> bool {
        self.platform.eq_ignore_ascii_case(platform) && self.arch.eq_ignore_ascii_case(arch)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeartbeatResponse {
    pub ok: bool,
    pub device_id: String,
    pub last_seen_at: i64,
    #[serde(default)]
    pub latest_release: Option<AppReleaseInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OtpSendResponse {
    pub ok: bool,
    pub expires_in: i64,
    pub retry_after: i64,
    pub dev_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TempPairingHostInfo {
    pub host_name: String,
    pub host_virtual_ip: Option<String>,
    #[serde(default)]
    pub host_lan_ips: Vec<String>,
    pub prefer_virtual_display: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TempPairingCreateResponse {
    pub ok: bool,
    pub code: String,
    pub status: String,
    pub host_token: String,
    pub expires_in: i64,
    pub expires_at: i64,
    pub mesh: MeshCredentials,
    pub public_nodes: Vec<PublicNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TempPairingJoinResponse {
    pub ok: bool,
    pub code: String,
    pub status: String,
    pub controller_token: String,
    pub expires_at: i64,
    pub host: TempPairingHostInfo,
    pub mesh: MeshCredentials,
    pub public_nodes: Vec<PublicNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TempPairingStatusResponse {
    pub ok: bool,
    pub code: String,
    pub role: String,
    pub status: String,
    pub host_name: String,
    pub host_virtual_ip: Option<String>,
    #[serde(default)]
    pub host_lan_ips: Vec<String>,
    pub host_prefer_virtual_display: bool,
    pub controller_name: Option<String>,
    pub controller_virtual_ip: Option<String>,
    pub expires_at: i64,
    pub paired_at: Option<i64>,
    pub destroyed_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TempPairingDestroyResponse {
    pub ok: bool,
    pub code: String,
    pub status: String,
    pub destroyed_at: i64,
}

#[derive(Debug, Deserialize)]
struct ApiErrorEnvelope {
    error: Option<ApiErrorBody>,
}

#[derive(Debug, Deserialize)]
struct ApiErrorBody {
    code: String,
    message: String,
    #[serde(default)]
    max_devices: Option<u32>,
    #[serde(default)]
    devices: Option<Vec<DeviceRecord>>,
}

#[derive(Debug, Deserialize)]
struct DevicesEnvelope {
    devices: Vec<DeviceRecord>,
}

#[derive(Debug, Deserialize)]
struct DeviceEnvelope {
    device: DeviceRecord,
}

#[derive(Debug, Deserialize)]
struct MeEnvelope {
    user: UserInfo,
    mesh: MeshCredentials,
}

#[derive(Debug, Deserialize)]
struct UserEnvelope {
    user: UserInfo,
}

#[derive(Debug, Deserialize)]
struct LatestReleaseEnvelope {
    release: Option<AppReleaseInfo>,
}

#[derive(Debug, Clone)]
pub struct ApiClient {
    base_url: String,
    http: reqwest::Client,
}

impl Default for ApiClient {
    fn default() -> Self {
        Self::new(DEFAULT_API_BASE_URL)
    }
}

impl ApiClient {
    pub fn new(base_url: impl Into<String>) -> Self {
        let base_url = base_url.into().trim_end_matches('/').to_string();
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(15))
            .build()
            .expect("reqwest client build must succeed");
        Self { base_url, http }
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    async fn parse_json<T: for<'de> Deserialize<'de>>(
        res: reqwest::Response,
    ) -> Result<T, ApiError> {
        let status = res.status();
        let text = res.text().await?;
        if !status.is_success() {
            if let Ok(env) = serde_json::from_str::<ApiErrorEnvelope>(&text) {
                if let Some(err) = env.error {
                    if err.code == "DEVICE_LIMIT_REACHED" {
                        return Err(ApiError::DeviceLimitReached {
                            max_devices: err.max_devices.unwrap_or(6),
                            message: err.message,
                            devices: err.devices.unwrap_or_default(),
                        });
                    }
                    return Err(ApiError::Remote {
                        status: status.as_u16(),
                        code: err.code,
                        message: err.message,
                    });
                }
            }
            return Err(ApiError::Remote {
                status: status.as_u16(),
                code: "HTTP_ERROR".to_string(),
                message: text,
            });
        }
        serde_json::from_str::<T>(&text).map_err(|e| ApiError::InvalidResponse(e.to_string()))
    }

    pub async fn health(&self) -> Result<serde_json::Value, ApiError> {
        let res = self
            .http
            .get(format!("{}/api/health", self.base_url))
            .send()
            .await?;
        Self::parse_json(res).await
    }

    pub async fn fetch_latest_release(
        &self,
        platform: &str,
        arch: &str,
    ) -> Result<Option<AppReleaseInfo>, ApiError> {
        let res = self
            .http
            .get(format!(
                "{}/api/updates/latest?platform={}&arch={}",
                self.base_url, platform, arch
            ))
            .send()
            .await?;
        let env: LatestReleaseEnvelope = Self::parse_json(res).await?;
        Ok(env.release.filter(|r| r.matches_target(platform, arch)))
    }

    pub async fn register(
        &self,
        email: &str,
        password: &str,
    ) -> Result<AuthSessionResponse, ApiError> {
        let res = self
            .http
            .post(format!("{}/api/auth/register", self.base_url))
            .json(&serde_json::json!({ "email": email, "password": password }))
            .send()
            .await?;
        Self::parse_json(res).await
    }

    pub async fn login(
        &self,
        email: &str,
        password: &str,
        device_id: Option<&str>,
    ) -> Result<AuthSessionResponse, ApiError> {
        let res = self
            .http
            .post(format!("{}/api/auth/login", self.base_url))
            .json(&serde_json::json!({
                "email": email,
                "password": password,
                "device_id": device_id,
            }))
            .send()
            .await?;
        Self::parse_json(res).await
    }

    pub async fn send_email_otp(&self, email: &str) -> Result<OtpSendResponse, ApiError> {
        let res = self
            .http
            .post(format!("{}/api/auth/otp/send", self.base_url))
            .json(&serde_json::json!({ "email": email }))
            .send()
            .await?;
        Self::parse_json(res).await
    }

    pub async fn verify_email_otp(
        &self,
        email: &str,
        code: &str,
        device_id: Option<&str>,
    ) -> Result<AuthSessionResponse, ApiError> {
        let res = self
            .http
            .post(format!("{}/api/auth/otp/verify", self.base_url))
            .json(&serde_json::json!({
                "email": email,
                "code": code,
                "device_id": device_id,
            }))
            .send()
            .await?;
        Self::parse_json(res).await
    }

    pub async fn refresh(&self, refresh_token: &str) -> Result<AuthSessionResponse, ApiError> {
        let res = self
            .http
            .post(format!("{}/api/auth/refresh", self.base_url))
            .json(&serde_json::json!({ "refresh_token": refresh_token }))
            .send()
            .await?;
        Self::parse_json(res).await
    }

    pub async fn logout(&self, refresh_token: &str) -> Result<(), ApiError> {
        self.logout_device(refresh_token, None).await
    }

    pub async fn logout_device(
        &self,
        refresh_token: &str,
        device_id: Option<&str>,
    ) -> Result<(), ApiError> {
        let res = self
            .http
            .post(format!("{}/api/auth/logout", self.base_url))
            .json(&serde_json::json!({
                "refresh_token": refresh_token,
                "device_id": device_id,
            }))
            .send()
            .await?;
        let _: serde_json::Value = Self::parse_json(res).await?;
        Ok(())
    }

    pub async fn set_password_with_otp(
        &self,
        access_token: &str,
        code: &str,
        new_password: &str,
    ) -> Result<UserInfo, ApiError> {
        let res = self
            .http
            .post(format!("{}/api/auth/password/set", self.base_url))
            .bearer_auth(access_token)
            .json(&serde_json::json!({
                "code": code,
                "new_password": new_password,
            }))
            .send()
            .await?;
        let env: UserEnvelope = Self::parse_json(res).await?;
        Ok(env.user)
    }

    pub async fn change_password(
        &self,
        access_token: &str,
        old_password: &str,
        new_password: &str,
    ) -> Result<UserInfo, ApiError> {
        let res = self
            .http
            .post(format!("{}/api/auth/password/change", self.base_url))
            .bearer_auth(access_token)
            .json(&serde_json::json!({
                "old_password": old_password,
                "new_password": new_password,
            }))
            .send()
            .await?;
        let env: UserEnvelope = Self::parse_json(res).await?;
        Ok(env.user)
    }

    pub async fn reset_password_with_otp(
        &self,
        email: &str,
        code: &str,
        new_password: &str,
    ) -> Result<(), ApiError> {
        let res = self
            .http
            .post(format!("{}/api/auth/password/reset", self.base_url))
            .json(&serde_json::json!({
                "email": email,
                "code": code,
                "new_password": new_password,
            }))
            .send()
            .await?;
        let _: serde_json::Value = Self::parse_json(res).await?;
        Ok(())
    }

    pub async fn device_offline(&self, access_token: &str, device_id: &str) -> Result<(), ApiError> {
        let res = self
            .http
            .post(format!(
                "{}/api/devices/{}/offline",
                self.base_url, device_id
            ))
            .bearer_auth(access_token)
            .send()
            .await?;
        let _: serde_json::Value = Self::parse_json(res).await?;
        Ok(())
    }

    pub async fn me(&self, access_token: &str) -> Result<(UserInfo, MeshCredentials), ApiError> {
        let res = self
            .http
            .get(format!("{}/api/me", self.base_url))
            .bearer_auth(access_token)
            .send()
            .await?;
        let env: MeEnvelope = Self::parse_json(res).await?;
        Ok((env.user, env.mesh))
    }

    pub async fn register_device(
        &self,
        access_token: &str,
        req: &RegisterDeviceRequest,
    ) -> Result<DeviceRecord, ApiError> {
        let res = self
            .http
            .post(format!("{}/api/devices/register", self.base_url))
            .bearer_auth(access_token)
            .json(req)
            .send()
            .await?;
        let env: DeviceEnvelope = Self::parse_json(res).await?;
        Ok(env.device)
    }

    pub async fn list_devices(&self, access_token: &str) -> Result<Vec<DeviceRecord>, ApiError> {
        let res = self
            .http
            .get(format!("{}/api/devices", self.base_url))
            .bearer_auth(access_token)
            .send()
            .await?;
        let env: DevicesEnvelope = Self::parse_json(res).await?;
        Ok(env.devices)
    }

    pub async fn reorder_devices(
        &self,
        access_token: &str,
        device_ids: &[String],
    ) -> Result<Vec<DeviceRecord>, ApiError> {
        let res = self
            .http
            .put(format!("{}/api/devices/reorder", self.base_url))
            .bearer_auth(access_token)
            .json(&serde_json::json!({ "device_ids": device_ids }))
            .send()
            .await?;
        let env: DevicesEnvelope = Self::parse_json(res).await?;
        Ok(env.devices)
    }

    pub async fn patch_device(
        &self,
        access_token: &str,
        device_id: &str,
        req: &PatchDeviceRequest,
    ) -> Result<DeviceRecord, ApiError> {
        let res = self
            .http
            .patch(format!("{}/api/devices/{}", self.base_url, device_id))
            .bearer_auth(access_token)
            .json(req)
            .send()
            .await?;
        let env: DeviceEnvelope = Self::parse_json(res).await?;
        Ok(env.device)
    }

    pub async fn delete_device(&self, access_token: &str, device_id: &str) -> Result<(), ApiError> {
        let res = self
            .http
            .delete(format!("{}/api/devices/{}", self.base_url, device_id))
            .bearer_auth(access_token)
            .send()
            .await?;
        let _: serde_json::Value = Self::parse_json(res).await?;
        Ok(())
    }

    pub async fn heartbeat(
        &self,
        access_token: &str,
        device_id: &str,
        virtual_ip: Option<&str>,
    ) -> Result<HeartbeatResponse, ApiError> {
        self.heartbeat_request(access_token, device_id, virtual_ip, None)
            .await
    }

    pub async fn heartbeat_with_lan(
        &self,
        access_token: &str,
        device_id: &str,
        virtual_ip: Option<&str>,
        lan_ips: &[String],
    ) -> Result<HeartbeatResponse, ApiError> {
        self.heartbeat_request(access_token, device_id, virtual_ip, Some(lan_ips))
            .await
    }

    async fn heartbeat_request(
        &self,
        access_token: &str,
        device_id: &str,
        virtual_ip: Option<&str>,
        lan_ips: Option<&[String]>,
    ) -> Result<HeartbeatResponse, ApiError> {
        let mut body = serde_json::json!({
            "virtual_ip": virtual_ip,
            "os": PLATFORM,
            "arch": ARCH,
        });
        // An explicit empty list clears addresses from the previous network.
        if let Some(lan_ips) = lan_ips {
            body["lan_ips"] = serde_json::json!(lan_ips);
        }
        let res = self
            .http
            .post(format!(
                "{}/api/devices/{}/heartbeat",
                self.base_url, device_id
            ))
            .bearer_auth(access_token)
            .json(&body)
            .send()
            .await?;
        let mut response: HeartbeatResponse = Self::parse_json(res).await?;
        // Older servers return the latest Windows x64 release for every device.
        response.latest_release = response
            .latest_release
            .filter(|r| r.matches_target(PLATFORM, ARCH));
        Ok(response)
    }

    pub async fn network_bootstrap(
        &self,
        access_token: &str,
    ) -> Result<NetworkBootstrapResponse, ApiError> {
        let res = self
            .http
            .get(format!("{}/api/network/bootstrap", self.base_url))
            .bearer_auth(access_token)
            .send()
            .await?;
        Self::parse_json(res).await
    }

    pub async fn create_temp_pairing(
        &self,
        host_name: &str,
        prefer_virtual_display: bool,
    ) -> Result<TempPairingCreateResponse, ApiError> {
        self.create_temp_pairing_with_lan(host_name, prefer_virtual_display, &[])
            .await
    }

    pub async fn create_temp_pairing_with_lan(
        &self,
        host_name: &str,
        prefer_virtual_display: bool,
        lan_ips: &[String],
    ) -> Result<TempPairingCreateResponse, ApiError> {
        let mut body = serde_json::json!({
            "host_name": host_name,
            "prefer_virtual_display": prefer_virtual_display,
        });
        if !lan_ips.is_empty() {
            body["lan_ips"] = serde_json::json!(lan_ips);
        }
        let res = self
            .http
            .post(format!("{}/api/pairing/create", self.base_url))
            .json(&body)
            .send()
            .await?;
        Self::parse_json(res).await
    }

    pub async fn join_temp_pairing(
        &self,
        code: &str,
        controller_name: &str,
    ) -> Result<TempPairingJoinResponse, ApiError> {
        let res = self
            .http
            .post(format!("{}/api/pairing/join", self.base_url))
            .json(&serde_json::json!({
                "code": code,
                "controller_name": controller_name,
            }))
            .send()
            .await?;
        Self::parse_json(res).await
    }

    pub async fn get_temp_pairing_status(
        &self,
        code: &str,
        session_token: &str,
        virtual_ip: Option<&str>,
    ) -> Result<TempPairingStatusResponse, ApiError> {
        self.get_temp_pairing_status_request(code, session_token, virtual_ip, None)
            .await
    }

    pub async fn get_temp_pairing_status_with_lan(
        &self,
        code: &str,
        session_token: &str,
        virtual_ip: Option<&str>,
        lan_ips: &[String],
    ) -> Result<TempPairingStatusResponse, ApiError> {
        self.get_temp_pairing_status_request(code, session_token, virtual_ip, Some(lan_ips))
            .await
    }

    async fn get_temp_pairing_status_request(
        &self,
        code: &str,
        session_token: &str,
        virtual_ip: Option<&str>,
        lan_ips: Option<&[String]>,
    ) -> Result<TempPairingStatusResponse, ApiError> {
        let mut body = serde_json::json!({
            "code": code,
            "session_token": session_token,
            "virtual_ip": virtual_ip,
        });
        // An explicit empty list clears addresses from the previous network.
        if let Some(lan_ips) = lan_ips {
            body["lan_ips"] = serde_json::json!(lan_ips);
        }
        let res = self
            .http
            .post(format!("{}/api/pairing/status", self.base_url))
            .json(&body)
            .send()
            .await?;
        Self::parse_json(res).await
    }

    pub async fn destroy_temp_pairing(
        &self,
        code: &str,
        session_token: &str,
    ) -> Result<TempPairingDestroyResponse, ApiError> {
        let res = self
            .http
            .post(format!("{}/api/pairing/destroy", self.base_url))
            .json(&serde_json::json!({
                "code": code,
                "session_token": session_token,
            }))
            .send()
            .await?;
        Self::parse_json(res).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    #[test]
    fn derive_stable_device_id_is_deterministic_and_account_scoped() {
        let a1 = derive_stable_device_id("win-1234-ABCD", "User@Example.com");
        let a2 = derive_stable_device_id("  win-1234-abcd ", "user@example.com ");
        let b1 = derive_stable_device_id("win-1234-abcd", "other@example.com");
        let c1 = derive_stable_device_id("win-9999-zzzz", "user@example.com");
        assert_eq!(a1, a2);
        assert_ne!(a1, b1);
        assert_ne!(a1, c1);
        assert_eq!(a1.len(), 36);
        assert_eq!(&a1[14..15], "5");
    }

    #[tokio::test]
    async fn heartbeat_reports_target_and_ignores_mismatched_updates_from_old_servers() {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = ApiClient {
            base_url: format!("http://{}", server.local_addr().unwrap()),
            http: reqwest::Client::builder().no_proxy().build().unwrap(),
        };
        let os = std::env::consts::OS;
        let arch = match std::env::consts::ARCH {
            "x86_64" => "x64",
            "aarch64" => "arm64",
            other => other,
        };
        let other_os = if os == "windows" { "macos" } else { "windows" };
        for (platform, cpu, accept, report_lan) in [
            (other_os, arch, false, false),
            (os, "other", false, true),
            (os, arch, true, false),
        ] {
            let serve = async {
                let (stream, _) = server.accept().await.unwrap();
                let mut conn = BufReader::new(stream);
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    assert!(conn.read_line(&mut line).await.unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                conn.read_exact(&mut body).await.unwrap();
                let payload: serde_json::Value = serde_json::from_slice(&body).unwrap();
                let mut expected = json!({"os": os, "arch": arch, "virtual_ip": "10.0.0.1"});
                if report_lan {
                    expected["lan_ips"] = json!([]);
                }
                assert_eq!(payload, expected);
                let reply = json!({
                    "ok": true, "device_id": "id", "last_seen_at": 1,
                    "latest_release": {
                        "version": "1.0.0", "build": 1, "platform": platform, "arch": cpu,
                        "kind": "patch", "sha256": "00", "size_bytes": 1, "notes": "",
                        "mandatory": false, "published_at": 1, "download_url": "/patch"
                    }
                })
                .to_string();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{reply}",
                    reply.len()
                );
                conn.write_all(response.as_bytes()).await.unwrap();
            };
            let send = async {
                if report_lan {
                    client.heartbeat_with_lan("token", "id", Some("10.0.0.1"), &[]).await
                } else {
                    client.heartbeat("token", "id", Some("10.0.0.1")).await
                }
            };
            let (result, ()) = tokio::join!(send, serve);
            assert_eq!(result.unwrap().latest_release.is_some(), accept);
        }
    }
}
