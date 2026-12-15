use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::DEFAULT_API_BASE_URL;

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
    #[error("unexpected api response: {0}")]
    InvalidResponse(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserInfo {
    pub id: String,
    pub email: String,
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
    pub virtual_ip: Option<String>,
    pub allow_remote: bool,
    pub prefer_virtual_display: bool,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub virtual_ip: Option<String>,
    pub allow_remote: bool,
    pub prefer_virtual_display: bool,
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

    async fn parse_json<T: for<'de> Deserialize<'de>>(res: reqwest::Response) -> Result<T, ApiError> {
        let status = res.status();
        let text = res.text().await?;
        if !status.is_success() {
            if let Ok(env) = serde_json::from_str::<ApiErrorEnvelope>(&text) {
                if let Some(err) = env.error {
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
        let res = self.http.get(format!("{}/api/health", self.base_url)).send().await?;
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
        Ok(env.release)
    }

    pub async fn register(&self, email: &str, password: &str) -> Result<AuthSessionResponse, ApiError> {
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
        let res = self
            .http
            .post(format!("{}/api/auth/logout", self.base_url))
            .json(&serde_json::json!({ "refresh_token": refresh_token }))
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
        let res = self
            .http
            .post(format!("{}/api/devices/{}/heartbeat", self.base_url, device_id))
            .bearer_auth(access_token)
            .json(&serde_json::json!({ "virtual_ip": virtual_ip, "os": "windows" }))
            .send()
            .await?;
        Self::parse_json(res).await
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
        let res = self
            .http
            .post(format!("{}/api/pairing/create", self.base_url))
            .json(&serde_json::json!({
                "host_name": host_name,
                "prefer_virtual_display": prefer_virtual_display,
            }))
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
        let res = self
            .http
            .post(format!("{}/api/pairing/status", self.base_url))
            .json(&serde_json::json!({
                "code": code,
                "session_token": session_token,
                "virtual_ip": virtual_ip,
            }))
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
