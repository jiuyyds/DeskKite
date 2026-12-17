mod hotkeys;
mod ocr;
mod pipe_client;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use freedesk_core::api::{
    ApiClient, ApiError, AuthSessionResponse, DeviceRecord, PatchDeviceRequest, PublicNode,
    RegisterDeviceRequest, TempPairingCreateResponse, TempPairingDestroyResponse,
    TempPairingJoinResponse, TempPairingStatusResponse, UserInfo,
};
use freedesk_core::connection::{
    cancel_lan_control, gateway_port as default_gateway_port, poll_lan_control,
    prepare_lan_stream_fast, prepare_native_stream_fast_with_candidates,
    probe_device_speed_with_candidates, request_lan_control as send_lan_control_request,
    ConnectCandidates, DeviceSpeedProbeResult, LanRequestSubmitResult,
};
use freedesk_core::lan::{compute_pairing_tag, LanConsentStatus};
use freedesk_core::model::{DisplayReport, StreamConnectResult};
use freedesk_core::session::{apply_pairing_status, ActiveTempPairing};
use freedesk_core::DEFAULT_API_BASE_URL;
use freedesk_windows_clipboard::sync_engine::{
    run_clipboard_sync, ClipboardCommand, ClipboardSyncConfig,
};
use freedesk_windows_clipboard::{
    default_controller_staging_dir, local_machine_fingerprint, ClipboardUiEvent,
};
use freedesk_windows_ipc::{DaemonStatus, IpcRequest, IpcResponse, RuntimeStatus, UpdateStatus};
use serde::{Deserialize, Serialize};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tokio::sync::{mpsc, RwLock};

#[derive(Debug, Clone, Serialize)]
pub struct AppBootstrapState {
    pub daemon_connected: bool,
    pub api_base_url: String,
    pub hostname: String,
    pub status: DaemonStatus,
    pub display: Option<DisplayReport>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OtpSentResult {
    pub expires_in: i64,
    pub retry_after: i64,
    pub dev_code: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum LoginOutcome {
    LoggedIn {
        status: DaemonStatus,
    },
    DeviceLimitReached {
        max_devices: u32,
        message: String,
        devices: Vec<DeviceRecord>,
    },
}

struct FallbackPendingAuth {
    auth: AuthSessionResponse,
    device_id: String,
    machine_id: String,
    device_name: String,
    hostname: String,
}

struct FallbackSession {
    access_token: String,
    refresh_token: String,
    user: UserInfo,
    device_id: String,
    allow_remote: bool,
    keep_awake: bool,
    prefer_virtual_display: bool,
}

const MAIN_TRAY_ID: &str = "main-tray";
const TRAY_ICON_STANDING: &[u8] = include_bytes!("../icons/tray-standing.png");
const TRAY_ICON_REARING: &[u8] = include_bytes!("../icons/tray-rearing.png");
const TRAY_ICON_GALLOPING: &[u8] = include_bytes!("../icons/tray-galloping.png");

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct UiPreferences {
    #[serde(default)]
    tray_hidden: bool,
    #[serde(default)]
    controlled_notice_hidden: bool,
    #[serde(default)]
    quick_connect_hotkeys: Vec<String>,
}

fn ui_prefs_path() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA")
        .or_else(|_| std::env::var("APPDATA"))
        .unwrap_or_else(|_| ".".to_string());
    PathBuf::from(base).join("SteedDesk").join("ui-prefs.json")
}

fn load_ui_prefs() -> UiPreferences {
    let path = ui_prefs_path();
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<UiPreferences>(&raw).ok())
        .unwrap_or_default()
}

fn save_ui_prefs(prefs: &UiPreferences) {
    let path = ui_prefs_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(prefs) {
        let _ = std::fs::write(path, json);
    }
}

pub struct AppState {
    api: ApiClient,
    fallback: Arc<RwLock<Option<FallbackSession>>>,
    fallback_pending_auth: Arc<RwLock<Option<FallbackPendingAuth>>>,
    active_pairing: Arc<RwLock<Option<ActiveTempPairing>>>,
    active_clipboard: Arc<RwLock<Option<ViewerClipboard>>>,
    last_tray_state: Mutex<String>,
    tray_hidden: Mutex<bool>,
    controlled_notice_hidden: Mutex<bool>,
    notice_anchor_right: Mutex<bool>,
    quick_connect_hotkeys: Mutex<Vec<String>>,
    hotkeys: hotkeys::GlobalHotkeyManager,
}

impl AppState {
    fn new() -> Self {
        let base = std::env::var("FREEDESK_API_URL")
            .unwrap_or_else(|_| DEFAULT_API_BASE_URL.to_string());
        let prefs = load_ui_prefs();
        let normalized_hotkeys = hotkeys::normalize_hotkey_slots(prefs.quick_connect_hotkeys);
        Self {
            api: ApiClient::new(base),
            fallback: Arc::new(RwLock::new(None)),
            fallback_pending_auth: Arc::new(RwLock::new(None)),
            active_pairing: Arc::new(RwLock::new(None)),
            active_clipboard: Arc::new(RwLock::new(None)),
            last_tray_state: Mutex::new("standing".to_string()),
            tray_hidden: Mutex::new(prefs.tray_hidden),
            controlled_notice_hidden: Mutex::new(prefs.controlled_notice_hidden),
            notice_anchor_right: Mutex::new(true),
            quick_connect_hotkeys: Mutex::new(normalized_hotkeys),
            hotkeys: hotkeys::GlobalHotkeyManager::new(),
        }
    }

    fn current_ui_prefs(&self) -> UiPreferences {
        UiPreferences {
            tray_hidden: self.tray_hidden.lock().map(|g| *g).unwrap_or(false),
            controlled_notice_hidden: self
                .controlled_notice_hidden
                .lock()
                .map(|g| *g)
                .unwrap_or(false),
            quick_connect_hotkeys: self
                .quick_connect_hotkeys
                .lock()
                .map(|g| g.clone())
                .unwrap_or_else(|_| vec![String::new(); hotkeys::HOTKEY_SLOT_COUNT]),
        }
    }

    async fn fallback_status(&self) -> DaemonStatus {
        let guard = self.fallback.read().await;
        match &*guard {
            Some(s) => DaemonStatus {
                logged_in: true,
                user: Some(s.user.clone()),
                device_id: Some(s.device_id.clone()),
                virtual_ip: None,
                lan_ips: Vec::new(),
                allow_remote: s.allow_remote,
                keep_awake: s.keep_awake,
                prefer_virtual_display: s.prefer_virtual_display,
                lan_discoverable: true,
                active_controlled_by: None,
                active_controlling: None,
                mesh_peers: Vec::new(),
                lan_peers: Vec::new(),
                pending_lan_request: None,
            },
            None => DaemonStatus {
                logged_in: false,
                user: None,
                device_id: None,
                virtual_ip: None,
                lan_ips: Vec::new(),
                allow_remote: true,
                keep_awake: true,
                prefer_virtual_display: false,
                lan_discoverable: true,
                active_controlled_by: None,
                active_controlling: None,
                mesh_peers: Vec::new(),
                lan_peers: Vec::new(),
                pending_lan_request: None,
            },
        }
    }

    async fn save_fallback_auth(
        &self,
        auth: AuthSessionResponse,
        device_id: String,
        machine_id: String,
        device_name: String,
        hostname: String,
        evict_device_id: Option<String>,
    ) -> Result<LoginOutcome, String> {
        let registered = match self
            .api
            .register_device(
                &auth.access_token,
                &RegisterDeviceRequest {
                    id: Some(device_id.clone()),
                    machine_id: Some(machine_id.clone()),
                    device_name: device_name.clone(),
                    hostname: hostname.clone(),
                    os: freedesk_core::api::PLATFORM.into(),
                    device_pubkey: None,
                    virtual_ip: None,
                    lan_ips: Vec::new(),
                    allow_remote: true,
                    prefer_virtual_display: false,
                    evict_device_id,
                },
            )
            .await
        {
            Ok(dev) => dev,
            Err(ApiError::DeviceLimitReached {
                max_devices,
                message,
                devices,
            }) => {
                let mut pending = self.fallback_pending_auth.write().await;
                *pending = Some(FallbackPendingAuth {
                    auth,
                    device_id,
                    machine_id,
                    device_name,
                    hostname,
                });
                return Ok(LoginOutcome::DeviceLimitReached {
                    max_devices,
                    message,
                    devices,
                });
            }
            Err(e) => return Err(e.to_string()),
        };

        {
            let mut pending = self.fallback_pending_auth.write().await;
            *pending = None;
        }
        let mut guard = self.fallback.write().await;
        *guard = Some(FallbackSession {
            access_token: auth.access_token,
            refresh_token: auth.refresh_token,
            user: auth.user,
            device_id: registered.id,
            allow_remote: true,
            keep_awake: true,
            prefer_virtual_display: false,
        });
        drop(guard);
        Ok(LoginOutcome::LoggedIn {
            status: self.fallback_status().await,
        })
    }
}

fn local_hostname() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "WINDOWS-PC".to_string())
}

fn url_encode_component(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{:02X}", b),
        })
        .collect()
}

#[tauri::command]
async fn get_bootstrap(state: State<'_, AppState>) -> Result<AppBootstrapState, String> {
    let hostname = local_hostname();
    let api_base_url = state.api.base_url().to_string();

    if let Ok(IpcResponse::Status { status }) = pipe_client::send_request(&IpcRequest::GetStatus).await
    {
        let display = match pipe_client::send_request(&IpcRequest::GetDisplayStatus).await {
            Ok(IpcResponse::DisplayStatus { report }) => Some(report),
            _ => None,
        };
        return Ok(AppBootstrapState {
            daemon_connected: true,
            api_base_url,
            hostname,
            status,
            display,
        });
    }

    Ok(AppBootstrapState {
        daemon_connected: false,
        api_base_url,
        hostname,
        status: state.fallback_status().await,
        display: None,
    })
}

#[tauri::command]
async fn send_email_otp(email: String, state: State<'_, AppState>) -> Result<OtpSentResult, String> {
    match pipe_client::send_request(&IpcRequest::SendEmailOtp {
        email: email.clone(),
    })
    .await
    {
        Ok(IpcResponse::OtpSent {
            expires_in,
            retry_after,
            dev_code,
        }) => {
            return Ok(OtpSentResult {
                expires_in,
                retry_after,
                dev_code,
            });
        }
        Ok(IpcResponse::Error { message, .. }) => return Err(message),
        _ => {}
    }

    let res = state
        .api
        .send_email_otp(&email)
        .await
        .map_err(|e| e.to_string())?;
    Ok(OtpSentResult {
        expires_in: res.expires_in,
        retry_after: res.retry_after,
        dev_code: res.dev_code,
    })
}

#[tauri::command]
async fn login_with_otp(
    email: String,
    code: String,
    device_name: Option<String>,
    state: State<'_, AppState>,
) -> Result<LoginOutcome, String> {
    match pipe_client::send_request(&IpcRequest::LoginWithOtp {
        email: email.clone(),
        code: code.clone(),
        device_name: device_name.clone(),
    })
    .await
    {
        Ok(IpcResponse::Status { status }) => return Ok(LoginOutcome::LoggedIn { status }),
        Ok(IpcResponse::DeviceLimitReached {
            max_devices,
            message,
            devices,
        }) => {
            return Ok(LoginOutcome::DeviceLimitReached {
                max_devices,
                message,
                devices,
            });
        }
        Ok(IpcResponse::Error { message, .. }) => return Err(message),
        _ => {}
    }

    let hostname = local_hostname();
    let dev_name = device_name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| hostname.clone());
    let machine_id = local_machine_fingerprint();
    let device_id = freedesk_core::api::derive_stable_device_id(&machine_id, &email);
    let auth = state
        .api
        .verify_email_otp(&email, &code, Some(&device_id))
        .await
        .map_err(|e| e.to_string())?;
    state
        .save_fallback_auth(auth, device_id, machine_id, dev_name, hostname, None)
        .await
}

#[tauri::command]
async fn login_with_password(
    email: String,
    password: String,
    device_name: Option<String>,
    state: State<'_, AppState>,
) -> Result<LoginOutcome, String> {
    match pipe_client::send_request(&IpcRequest::Login {
        email: email.clone(),
        password: password.clone(),
        device_name: device_name.clone(),
    })
    .await
    {
        Ok(IpcResponse::Status { status }) => return Ok(LoginOutcome::LoggedIn { status }),
        Ok(IpcResponse::DeviceLimitReached {
            max_devices,
            message,
            devices,
        }) => {
            return Ok(LoginOutcome::DeviceLimitReached {
                max_devices,
                message,
                devices,
            });
        }
        Ok(IpcResponse::Error { message, .. }) => return Err(message),
        _ => {}
    }

    let hostname = local_hostname();
    let dev_name = device_name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| hostname.clone());
    let machine_id = local_machine_fingerprint();
    let device_id = freedesk_core::api::derive_stable_device_id(&machine_id, &email);
    let auth = state
        .api
        .login(&email, &password, Some(&device_id))
        .await
        .map_err(|e| e.to_string())?;
    state
        .save_fallback_auth(auth, device_id, machine_id, dev_name, hostname, None)
        .await
}

#[tauri::command]
async fn register_with_password(
    email: String,
    password: String,
    device_name: Option<String>,
    state: State<'_, AppState>,
) -> Result<LoginOutcome, String> {
    match pipe_client::send_request(&IpcRequest::Register {
        email: email.clone(),
        password: password.clone(),
        device_name: device_name.clone(),
    })
    .await
    {
        Ok(IpcResponse::Status { status }) => return Ok(LoginOutcome::LoggedIn { status }),
        Ok(IpcResponse::DeviceLimitReached {
            max_devices,
            message,
            devices,
        }) => {
            return Ok(LoginOutcome::DeviceLimitReached {
                max_devices,
                message,
                devices,
            });
        }
        Ok(IpcResponse::Error { message, .. }) => return Err(message),
        _ => {}
    }

    let hostname = local_hostname();
    let dev_name = device_name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| hostname.clone());
    let machine_id = local_machine_fingerprint();
    let device_id = freedesk_core::api::derive_stable_device_id(&machine_id, &email);
    let auth = state
        .api
        .register(&email, &password)
        .await
        .map_err(|e| e.to_string())?;
    state
        .save_fallback_auth(auth, device_id, machine_id, dev_name, hostname, None)
        .await
}

#[tauri::command]
async fn complete_login_with_eviction(
    evict_device_id: String,
    device_name: Option<String>,
    state: State<'_, AppState>,
) -> Result<DaemonStatus, String> {
    match pipe_client::send_request(&IpcRequest::CompletePendingLoginWithEviction {
        evict_device_id: evict_device_id.clone(),
        device_name: device_name.clone(),
    })
    .await
    {
        Ok(IpcResponse::Status { status }) => return Ok(status),
        Ok(IpcResponse::Error { message, .. }) => return Err(message),
        Ok(IpcResponse::DeviceLimitReached { message, .. }) => return Err(message),
        _ => {}
    }

    let pending = {
        let mut guard = state.fallback_pending_auth.write().await;
        guard.take()
    };
    let Some(p) = pending else {
        return Err("登录会话已过期，请重新登录".to_string());
    };
    let dev_name = device_name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(p.device_name);
    match state
        .save_fallback_auth(
            p.auth,
            p.device_id,
            p.machine_id,
            dev_name,
            p.hostname,
            Some(evict_device_id),
        )
        .await?
    {
        LoginOutcome::LoggedIn { status } => Ok(status),
        LoginOutcome::DeviceLimitReached { message, .. } => Err(message),
    }
}

#[tauri::command]
async fn cancel_pending_login(state: State<'_, AppState>) -> Result<(), String> {
    let _ = pipe_client::send_request(&IpcRequest::CancelPendingLogin).await;
    let pending = {
        let mut guard = state.fallback_pending_auth.write().await;
        guard.take()
    };
    if let Some(p) = pending {
        let _ = state.api.logout_device(&p.auth.refresh_token, None).await;
    }
    Ok(())
}

#[tauri::command]
async fn set_password_with_otp(
    code: String,
    new_password: String,
    state: State<'_, AppState>,
) -> Result<DaemonStatus, String> {
    match pipe_client::send_request(&IpcRequest::SetPasswordWithOtp {
        code: code.clone(),
        new_password: new_password.clone(),
    })
    .await
    {
        Ok(IpcResponse::Status { status }) => return Ok(status),
        Ok(IpcResponse::Error { message, .. }) => return Err(message),
        _ => {}
    }

    let token = {
        let guard = state.fallback.read().await;
        guard
            .as_ref()
            .map(|s| s.access_token.clone())
            .ok_or_else(|| "Not logged in".to_string())?
    };
    state
        .api
        .set_password_with_otp(&token, &code, &new_password)
        .await
        .map_err(|e| e.to_string())?;
    {
        let mut guard = state.fallback.write().await;
        if let Some(ref mut s) = *guard {
            s.user.has_password = true;
        }
    }
    Ok(state.fallback_status().await)
}

#[tauri::command]
async fn change_password(
    old_password: String,
    new_password: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    match pipe_client::send_request(&IpcRequest::ChangePassword {
        old_password: old_password.clone(),
        new_password: new_password.clone(),
    })
    .await
    {
        Ok(IpcResponse::Ok) => return Ok(()),
        Ok(IpcResponse::Error { message, .. }) => return Err(message),
        _ => {}
    }

    let token = {
        let guard = state.fallback.read().await;
        guard
            .as_ref()
            .map(|s| s.access_token.clone())
            .ok_or_else(|| "Not logged in".to_string())?
    };
    state
        .api
        .change_password(&token, &old_password, &new_password)
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn reset_password_with_otp(
    email: String,
    code: String,
    new_password: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    match pipe_client::send_request(&IpcRequest::ResetPasswordWithOtp {
        email: email.clone(),
        code: code.clone(),
        new_password: new_password.clone(),
    })
    .await
    {
        Ok(IpcResponse::Ok) => return Ok(()),
        Ok(IpcResponse::Error { message, .. }) => return Err(message),
        _ => {}
    }

    state
        .api
        .reset_password_with_otp(&email, &code, &new_password)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn logout(state: State<'_, AppState>) -> Result<(), String> {
    if let Ok(IpcResponse::Ok) = pipe_client::send_request(&IpcRequest::Logout).await {
        return Ok(());
    }
    let fb = {
        let mut guard = state.fallback.write().await;
        guard.take()
    };
    if let Some(s) = fb {
        let _ = state.api.device_offline(&s.access_token, &s.device_id).await;
        let _ = state
            .api
            .logout_device(&s.refresh_token, Some(&s.device_id))
            .await;
    }
    Ok(())
}

#[tauri::command]
async fn list_devices(state: State<'_, AppState>) -> Result<Vec<DeviceRecord>, String> {
    match pipe_client::send_request(&IpcRequest::ListDevices).await {
        Ok(IpcResponse::Devices { devices }) => return Ok(devices),
        Ok(IpcResponse::Error { message, .. }) => return Err(message),
        _ => {}
    }

    let token = {
        let guard = state.fallback.read().await;
        guard
            .as_ref()
            .map(|s| s.access_token.clone())
            .ok_or_else(|| "Not logged in".to_string())?
    };
    state
        .api
        .list_devices(&token)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn reorder_devices(
    device_ids: Vec<String>,
    state: State<'_, AppState>,
) -> Result<Vec<DeviceRecord>, String> {
    match pipe_client::send_request(&IpcRequest::ReorderDevices {
        device_ids: device_ids.clone(),
    })
    .await
    {
        Ok(IpcResponse::Devices { devices }) => return Ok(devices),
        Ok(IpcResponse::Error { message, .. }) => return Err(message),
        _ => {}
    }

    let token = {
        let guard = state.fallback.read().await;
        guard
            .as_ref()
            .map(|s| s.access_token.clone())
            .ok_or_else(|| "Not logged in".to_string())?
    };
    state
        .api
        .reorder_devices(&token, &device_ids)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn rename_device(
    device_id: String,
    device_name: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    match pipe_client::send_request(&IpcRequest::RenameDevice {
        device_id: device_id.clone(),
        device_name: device_name.clone(),
    })
    .await
    {
        Ok(IpcResponse::Ok) => return Ok(()),
        Ok(IpcResponse::Error { message, .. }) => return Err(message),
        _ => {}
    }

    let token = {
        let guard = state.fallback.read().await;
        guard
            .as_ref()
            .map(|s| s.access_token.clone())
            .ok_or_else(|| "Not logged in".to_string())?
    };
    state
        .api
        .patch_device(
            &token,
            &device_id,
            &PatchDeviceRequest {
                device_name: Some(device_name),
                ..Default::default()
            },
        )
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn delete_device(device_id: String, state: State<'_, AppState>) -> Result<(), String> {
    match pipe_client::send_request(&IpcRequest::DeleteDevice {
        device_id: device_id.clone(),
    })
    .await
    {
        Ok(IpcResponse::Ok) => return Ok(()),
        Ok(IpcResponse::Error { message, .. }) => return Err(message),
        _ => {}
    }

    let token = {
        let guard = state.fallback.read().await;
        guard
            .as_ref()
            .map(|s| s.access_token.clone())
            .ok_or_else(|| "Not logged in".to_string())?
    };
    state
        .api
        .delete_device(&token, &device_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_allow_remote(allow: bool, state: State<'_, AppState>) -> Result<(), String> {
    if let Ok(IpcResponse::Ok) =
        pipe_client::send_request(&IpcRequest::SetAllowRemote { allow }).await
    {
        return Ok(());
    }
    let (token, dev_id) = {
        let mut guard = state.fallback.write().await;
        let Some(ref mut s) = *guard else {
            return Err("Not logged in".to_string());
        };
        s.allow_remote = allow;
        (s.access_token.clone(), s.device_id.clone())
    };
    let _ = state
        .api
        .patch_device(
            &token,
            &dev_id,
            &PatchDeviceRequest {
                allow_remote: Some(allow),
                ..Default::default()
            },
        )
        .await;
    Ok(())
}

#[tauri::command]
async fn set_keep_awake(enabled: bool, state: State<'_, AppState>) -> Result<(), String> {
    if let Ok(IpcResponse::Ok) =
        pipe_client::send_request(&IpcRequest::SetKeepAwake { enabled }).await
    {
        return Ok(());
    }
    let mut guard = state.fallback.write().await;
    if let Some(ref mut s) = *guard {
        s.keep_awake = enabled;
    }
    Ok(())
}

#[tauri::command]
async fn set_prefer_virtual_display(
    prefer: bool,
    state: State<'_, AppState>,
) -> Result<(), String> {
    if let Ok(IpcResponse::Ok) =
        pipe_client::send_request(&IpcRequest::SetPreferVirtualDisplay { prefer }).await
    {
        return Ok(());
    }
    let (token, dev_id) = {
        let mut guard = state.fallback.write().await;
        let Some(ref mut s) = *guard else {
            return Err("Not logged in".to_string());
        };
        s.prefer_virtual_display = prefer;
        (s.access_token.clone(), s.device_id.clone())
    };
    let _ = state
        .api
        .patch_device(
            &token,
            &dev_id,
            &PatchDeviceRequest {
                prefer_virtual_display: Some(prefer),
                ..Default::default()
            },
        )
        .await;
    Ok(())
}

#[tauri::command]
async fn get_display_status() -> Result<DisplayReport, String> {
    match pipe_client::send_request(&IpcRequest::GetDisplayStatus).await? {
        IpcResponse::DisplayStatus { report } => Ok(report),
        IpcResponse::Error { message, .. } => Err(message),
        _ => Err("Unexpected display status response".to_string()),
    }
}

#[tauri::command]
async fn get_runtime_status() -> Result<RuntimeStatus, String> {
    match pipe_client::send_request(&IpcRequest::GetRuntimeStatus).await {
        Ok(IpcResponse::RuntimeStatus { runtime }) => Ok(runtime),
        Ok(IpcResponse::Error { message, .. }) => Err(message),
        Err(_) => Ok(RuntimeStatus {
            easytier_ready: false,
            capture_ready: false,
            encoder_name: None,
            is_elevated_or_service: false,
            active_stream_target: None,
            active_quality_tier: None,
            last_probe_mbps: None,
            last_probe_rtt_ms: None,
            easytier_error: Some("本地守护服务未启动".to_string()),
        }),
        _ => Err("Unexpected runtime status response".to_string()),
    }
}

#[tauri::command]
async fn get_update_status() -> Result<UpdateStatus, String> {
    match pipe_client::send_request(&IpcRequest::GetUpdateStatus).await {
        Ok(IpcResponse::UpdateStatus { update }) => Ok(update),
        Ok(IpcResponse::Error { code, message }) if code != "BAD_REQUEST" => Err(message),
        _ => Ok(UpdateStatus {
            current_version: env!("CARGO_PKG_VERSION").to_string(),
            current_build: 0,
            auto_update_enabled: false,
            push_connected: false,
            state: "idle".to_string(),
            latest_version: None,
            latest_build: None,
            latest_notes: None,
            last_checked_at: None,
            last_error: None,
        }),
    }
}

#[tauri::command]
async fn check_update_now(state: State<'_, AppState>) -> Result<UpdateStatus, String> {
    match pipe_client::send_request(&IpcRequest::CheckUpdateNow).await {
        Ok(IpcResponse::UpdateStatus { update }) => return Ok(update),
        Ok(IpcResponse::Error { code, message }) if code != "BAD_REQUEST" => return Err(message),
        _ => {}
    }

    match state.api.fetch_latest_release(freedesk_core::api::PLATFORM, freedesk_core::api::ARCH).await {
        Ok(Some(rel)) => Ok(UpdateStatus {
            current_version: env!("CARGO_PKG_VERSION").to_string(),
            current_build: 0,
            auto_update_enabled: false,
            push_connected: false,
            state: if rel.version == env!("CARGO_PKG_VERSION") {
                "up_to_date".to_string()
            } else {
                "available_manual".to_string()
            },
            latest_version: Some(rel.version),
            latest_build: Some(rel.build),
            latest_notes: if rel.notes.trim().is_empty() {
                None
            } else {
                Some(rel.notes)
            },
            last_checked_at: Some(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0),
            ),
            last_error: None,
        }),
        Ok(None) => Ok(UpdateStatus {
            current_version: env!("CARGO_PKG_VERSION").to_string(),
            current_build: 0,
            auto_update_enabled: false,
            push_connected: false,
            state: "up_to_date".to_string(),
            latest_version: None,
            latest_build: None,
            latest_notes: None,
            last_checked_at: None,
            last_error: None,
        }),
        Err(e) => Err(e.to_string()),
    }
}

#[tauri::command]
async fn set_lan_discoverable(enabled: bool) -> Result<(), String> {
    match pipe_client::send_request(&IpcRequest::SetLanDiscoverable { enabled }).await {
        Ok(resp) => resp.into_ack(),
        Err(e) => Err(e),
    }
}

#[tauri::command]
async fn refresh_lan_peers() -> Result<(), String> {
    match pipe_client::send_request(&IpcRequest::RefreshLanPeers).await {
        Ok(resp) => resp.into_ack(),
        Err(e) => Err(e),
    }
}

#[tauri::command]
async fn request_lan_control(
    target_ip: String,
    gateway_port: Option<u16>,
    controller_name: Option<String>,
) -> Result<LanRequestSubmitResult, String> {
    let port = gateway_port.unwrap_or_else(default_gateway_port);
    let name = controller_name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(local_hostname);
    let controller_device_id = match pipe_client::send_request(&IpcRequest::GetStatus).await {
        Ok(IpcResponse::Status { status }) => status.device_id,
        _ => None,
    };
    send_lan_control_request(&target_ip, port, &name, controller_device_id.as_deref()).await
}

#[tauri::command]
async fn poll_lan_control_request(
    target_ip: String,
    gateway_port: Option<u16>,
    request_id: String,
) -> Result<LanConsentStatus, String> {
    let port = gateway_port.unwrap_or_else(default_gateway_port);
    poll_lan_control(&target_ip, port, &request_id).await
}

#[tauri::command]
async fn cancel_lan_control_request(
    target_ip: String,
    gateway_port: Option<u16>,
    request_id: String,
) -> Result<(), String> {
    let port = gateway_port.unwrap_or_else(default_gateway_port);
    cancel_lan_control(&target_ip, port, &request_id).await
}

#[tauri::command]
async fn respond_lan_request(request_id: String, approve: bool) -> Result<(), String> {
    match pipe_client::send_request(&IpcRequest::RespondLanRequest {
        request_id,
        approve,
    })
    .await
    {
        Ok(resp) => resp.into_ack(),
        Err(e) => Err(e),
    }
}

#[tauri::command]
async fn start_remote_control(
    target_ip: Option<String>,
    lan_ips: Option<Vec<String>>,
    expected_device_id: Option<String>,
    expected_pairing_code: Option<String>,
    gateway_port: Option<u16>,
    target_name: String,
    mesh_secret: Option<String>,
    quality_mode: String,
    force_virtual_display: bool,
    state: State<'_, AppState>,
) -> Result<StreamConnectResult, String> {
    let explicit_secret = mesh_secret.filter(|s| !s.trim().is_empty());
    let is_same_account_connect = explicit_secret.is_none()
        && expected_device_id.is_some()
        && state.active_pairing.read().await.is_none();

    let secret = match explicit_secret {
        Some(s) => s,
        None => {
            let active = state.active_pairing.read().await;
            if let Some(ref p) = *active {
                if expected_device_id.is_some() && expected_pairing_code.is_none() {
                    return Err("请先结束临时协助，再连接同账号设备".to_string());
                }
                p.mesh_network_secret.clone()
            } else {
                drop(active);
                if let Ok(IpcResponse::MeshSecret { secret: Some(s) }) =
                    pipe_client::send_request(&IpcRequest::GetActiveMeshSecret).await
                {
                    s
                } else {
                    let fb = state.fallback.read().await;
                    if let Some(ref s) = *fb {
                        let (_, mesh) = state
                            .api
                            .me(&s.access_token)
                            .await
                            .map_err(|e| e.to_string())?;
                        mesh.network_secret
                    } else {
                        String::new()
                    }
                }
            }
        }
    };

    if secret.trim().is_empty() {
        return Err("未找到安全组网密钥，请先登录或加入配对码会话".to_string());
    }

    let mut merged_lan_ips = lan_ips.unwrap_or_default();
    let mut virtual_ip = target_ip.filter(|s| !s.trim().is_empty());

    let (peers, controlled_by) = match pipe_client::send_request(&IpcRequest::GetStatus).await {
        Ok(IpcResponse::Status { status }) => {
            let is_loopback_target = virtual_ip.as_deref() == Some("127.0.0.1");
            if is_same_account_connect && !is_loopback_target {
                if !status.logged_in {
                    return Err("当前设备登录状态已失效，请重新登录".to_string());
                }
                if let Some(ref self_id) = status.device_id {
                    match pipe_client::send_request(&IpcRequest::ListDevices).await {
                        Ok(IpcResponse::Devices { devices }) => {
                            if !devices.iter().any(|d| &d.id == self_id) {
                                let _ = pipe_client::send_request(&IpcRequest::Logout).await;
                                return Err(
                                    "当前设备已被账号移除，已自动退出登录，请重新登录".to_string(),
                                );
                            }
                        }
                        Ok(IpcResponse::Error { code, .. })
                            if code == "UNAUTHORIZED" || code == "NOT_LOGGED_IN" =>
                        {
                            return Err(
                                "当前设备登录状态已失效，请重新登录".to_string(),
                            );
                        }
                        _ => {}
                    }
                }
            }
            if !is_loopback_target {
                if let (Some(ref exp_id), Some(ref self_id)) = (&expected_device_id, &status.device_id) {
                    if exp_id == self_id {
                        return Err("不能远程控制当前本机设备".to_string());
                    }
                }
                if let (Some(ref vip), Some(ref self_vip)) = (&virtual_ip, &status.virtual_ip) {
                    if vip.trim() == self_vip.trim() {
                        virtual_ip = None;
                    }
                }
                merged_lan_ips.retain(|ip| !status.lan_ips.iter().any(|local| local.trim() == ip.trim()));
                if virtual_ip.is_none() && merged_lan_ips.is_empty() {
                    return Err("不能远程控制当前本机设备".to_string());
                }
            }
            // Account cards already supply their filtered addresses. An approved
            // request must stay on the exact IP that returned its one-time key.
            if let Some(ref code) = expected_pairing_code {
                let tag = compute_pairing_tag(code);
                if let Some(p) = status
                    .lan_peers
                    .iter()
                    .find(|p| p.pairing_code_tag.as_deref() == Some(tag.as_str()))
                {
                    if !status.lan_ips.iter().any(|local| local.trim() == p.lan_ip.trim())
                        && !merged_lan_ips.contains(&p.lan_ip)
                    {
                        merged_lan_ips.insert(0, p.lan_ip.clone());
                    }
                }
            }
            if status.virtual_ip.is_none() && merged_lan_ips.is_empty() && !is_loopback_target {
                return Err(
                    "本机虚拟局域网 (EasyTier) 尚未就绪，请等待 3 秒并刷新设备列表后再试"
                        .to_string(),
                );
            }
            (status.mesh_peers, status.active_controlled_by)
        }
        Ok(_) => (Vec::new(), None),
        Err(_) => {
            let is_loopback_target = virtual_ip.as_deref() == Some("127.0.0.1");
            if merged_lan_ips.is_empty() && !is_loopback_target {
                return Err(
                    "本机 FreeDeskService 守护服务未运行，无法接入虚拟局域网 (10.144.x.x)。请启动 FreeDeskService 系统服务或重新安装 FreeDesk 后重试"
                        .to_string(),
                );
            }
            (Vec::new(), None)
        }
    };
    if let Some(name) = controlled_by {
        return Err(format!(
            "本机正在被「{name}」远程控制，被控期间不能再控制其他电脑"
        ));
    }

    let candidates = ConnectCandidates {
        lan_ips: merged_lan_ips,
        virtual_ip,
        expected_device_id,
        expected_pairing_code,
        gateway_port,
    };

    // Prefer physical LAN immediately without running a slow bandwidth burst.
    if let Some(plan) = prepare_lan_stream_fast(
        &candidates,
        &target_name,
        &secret,
        &quality_mode,
        force_virtual_display,
    )
    .await?
    {
        return Ok(plan);
    }

    // Trigger EasyTier P2P warmup with a short budget so users enter control quickly
    // at remote host's native highest resolution (live ABR adapts if network is weak).
    let mut fresh_peers = peers;
    if let Some(ref vip) = candidates.virtual_ip {
        if vip != "127.0.0.1" {
            if let Ok(IpcResponse::P2pReady { peers: updated, .. }) = pipe_client::send_request(
                &IpcRequest::WaitP2pReady {
                    target_ip: vip.clone(),
                    timeout_ms: 800,
                },
            )
            .await
            {
                if !updated.is_empty() {
                    fresh_peers = updated;
                }
            }
        }
    }

    prepare_native_stream_fast_with_candidates(
        ConnectCandidates {
            lan_ips: Vec::new(),
            ..candidates
        },
        target_name,
        secret,
        quality_mode,
        force_virtual_display,
        &fresh_peers,
    )
    .await
}

#[tauri::command]
async fn probe_device_speed(
    target_ip: Option<String>,
    lan_ips: Option<Vec<String>>,
    expected_device_id: Option<String>,
    expected_pairing_code: Option<String>,
    gateway_port: Option<u16>,
    mesh_secret: Option<String>,
    state: State<'_, AppState>,
) -> Result<DeviceSpeedProbeResult, String> {
    let explicit_secret = mesh_secret.filter(|s| !s.trim().is_empty());
    let secret = match explicit_secret {
        Some(s) => s,
        None => {
            let active = state.active_pairing.read().await;
            if let Some(ref p) = *active {
                p.mesh_network_secret.clone()
            } else {
                drop(active);
                if let Ok(IpcResponse::MeshSecret { secret: Some(s) }) =
                    pipe_client::send_request(&IpcRequest::GetActiveMeshSecret).await
                {
                    s
                } else {
                    let fb = state.fallback.read().await;
                    if let Some(ref s) = *fb {
                        let (_, mesh) = state
                            .api
                            .me(&s.access_token)
                            .await
                            .map_err(|e| e.to_string())?;
                        mesh.network_secret
                    } else {
                        String::new()
                    }
                }
            }
        }
    };

    if secret.trim().is_empty() {
        return Err("未找到安全组网密钥，请先登录".to_string());
    }

    let mut merged_lan_ips = lan_ips.unwrap_or_default();
    let mut virtual_ip = target_ip.filter(|s| !s.trim().is_empty());
    let peers = match pipe_client::send_request(&IpcRequest::GetStatus).await {
        Ok(IpcResponse::Status { status }) => {
            if let (Some(ref vip), Some(ref self_vip)) = (&virtual_ip, &status.virtual_ip) {
                if vip.trim() == self_vip.trim() {
                    virtual_ip = None;
                }
            }
            merged_lan_ips.retain(|ip| !status.lan_ips.iter().any(|local| local.trim() == ip.trim()));
            status.mesh_peers
        }
        _ => Vec::new(),
    };

    let candidates = ConnectCandidates {
        lan_ips: merged_lan_ips,
        virtual_ip,
        expected_device_id,
        expected_pairing_code,
        gateway_port,
    };

    // If LAN succeeds, probe_device_speed_with_candidates measures LAN speed immediately.
    // Otherwise wait briefly for EasyTier P2P hole-punching before measuring WAN throughput.
    if let Ok(Some(_)) = prepare_lan_stream_fast(&candidates, "Probe", &secret, "auto", false).await {
        return probe_device_speed_with_candidates(candidates, secret, &peers).await;
    }

    let mut fresh_peers = peers;
    if let Some(ref vip) = candidates.virtual_ip {
        if vip != "127.0.0.1" {
            if let Ok(IpcResponse::P2pReady { peers: updated, .. }) = pipe_client::send_request(
                &IpcRequest::WaitP2pReady {
                    target_ip: vip.clone(),
                    timeout_ms: 3_000,
                },
            )
            .await
            {
                if !updated.is_empty() {
                    fresh_peers = updated;
                }
            }
        }
    }

    probe_device_speed_with_candidates(
        ConnectCandidates {
            lan_ips: Vec::new(),
            ..candidates
        },
        secret,
        &fresh_peers,
    )
    .await
}

// A viewer owns the endpoint. Never let an IPC message from a closing
// webview control the next viewer, even though both use the same window label.
struct ViewerClipboard {
    id: String,
    // View-only windows need an ID for cleanup but cannot sync the clipboard.
    endpoint: Option<String>,
    revision: u64,
    commands: Option<mpsc::UnboundedSender<ClipboardCommand>>,
}

impl ViewerClipboard {
    fn stop(&mut self) {
        if let Some(tx) = self.commands.take() {
            let _ = tx.send(ClipboardCommand::Stop);
        }
    }
}

impl Drop for ViewerClipboard {
    fn drop(&mut self) {
        self.stop();
    }
}

// The video view awaits one connection and schedules the next attempt only
// while video is still active. A concurrent disable cancels even the handshake.
#[tauri::command]
async fn set_clipboard_sync_enabled(
    app: AppHandle,
    viewer_id: String,
    enabled: bool,
    revision: u64,
    state: State<'_, AppState>,
) -> Result<bool, String> {
    let (endpoint, mut commands) = {
        let mut slot = state.active_clipboard.write().await;
        let Some(viewer) = slot.as_mut() else {
            return Ok(false);
        };
        if viewer.id != viewer_id || revision <= viewer.revision {
            return Ok(false);
        }
        viewer.revision = revision;
        viewer.stop();
        if !enabled {
            return Ok(false);
        }
        let Some(endpoint) = viewer.endpoint.clone() else {
            return Ok(false);
        };
        let (tx, rx) = mpsc::unbounded_channel();
        viewer.commands = Some(tx);
        (endpoint, rx)
    };

    let config = freedesk_windows_clipboard::transport::clipboard_config();
    let connect = tokio::time::timeout(
        std::time::Duration::from_secs(8),
        tokio_tungstenite::connect_async_with_config(&endpoint, Some(config), false),
    );
    tokio::pin!(connect);
    let socket = loop {
        tokio::select! {
            biased;
            command = commands.recv() => {
                if matches!(command, Some(ClipboardCommand::Stop) | None) {
                    return Ok(false);
                }
            }
            result = &mut connect => break result,
        }
    };
    // A host may reject /clipboard while sharing is off. Do not log the
    // endpoint or error, since the request URL contains the mesh secret.
    if let Ok(Ok((ws, _))) = socket {
        let (ui_tx, mut ui_rx) = mpsc::unbounded_channel::<ClipboardUiEvent>();
        let event = format!("clipboard-event-{viewer_id}");
        let emit_task = tauri::async_runtime::spawn(async move {
            while let Some(ev) = ui_rx.recv().await {
                let _ = app.emit_to("viewer", &event, &ev);
            }
        });
        let _ = run_clipboard_sync(
            ws,
            ClipboardSyncConfig {
                role: "controller".to_string(),
                machine_id: local_machine_fingerprint(),
                staging_root: default_controller_staging_dir(),
                initial_enabled: true,
            },
            Some(ui_tx),
            commands,
        )
        .await;
        emit_task.abort();
    }
    let mut slot = state.active_clipboard.write().await;
    if let Some(current) = slot.as_mut() {
        if current.id == viewer_id && current.revision == revision {
            current.commands = None;
            return Ok(true);
        }
    }
    Ok(false)
}

#[tauri::command]
async fn accept_clipboard_offer(
    offer_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let slot = state.active_clipboard.read().await;
    if let Some(tx) = slot.as_ref().and_then(|viewer| viewer.commands.as_ref()) {
        let _ = tx.send(ClipboardCommand::AcceptOffer(offer_id));
    }
    Ok(())
}

#[tauri::command]
async fn dismiss_clipboard_offer(
    offer_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let slot = state.active_clipboard.read().await;
    if let Some(tx) = slot.as_ref().and_then(|viewer| viewer.commands.as_ref()) {
        let _ = tx.send(ClipboardCommand::DismissOffer(offer_id));
    }
    Ok(())
}

#[tauri::command]
async fn recognize_image_ocr(png_bytes: Vec<u8>) -> Result<ocr::OcrRecognitionResult, String> {
    tokio::task::spawn_blocking(move || ocr::recognize_png_bytes(&png_bytes))
        .await
        .map_err(|e| format!("OCR task join error: {e}"))?
}

#[tauri::command]
async fn open_remote_viewer(
    app: AppHandle,
    state: State<'_, AppState>,
    target_ip: String,
    stream_port: u16,
    mesh_secret: String,
    target_name: String,
    width: u32,
    height: u32,
    fps: u32,
    bitrate_kbps: u32,
    quality_mode: String,
    measured_mbps: f64,
    measured_rtt_ms: f64,
    route: Option<String>,
    view_only: Option<bool>,
) -> Result<(), String> {
    if let Ok(IpcResponse::Status { status }) = pipe_client::send_request(&IpcRequest::GetStatus).await
    {
        if let Some(name) = status.active_controlled_by {
            return Err(format!(
                "本机正在被「{name}」远程控制，被控期间不能再控制其他电脑"
            ));
        }
    }
    let clip_slot = Arc::clone(&state.active_clipboard);
    let mut current = clip_slot.write().await;
    if let Some(prev) = app.get_webview_window("viewer") {
        let _ = prev.close();
    }
    if let Some(notice) = app.get_webview_window("controlled-notice") {
        let _ = notice.close();
    }
    let is_view_only = view_only.unwrap_or(false);
    let base_controller = local_hostname();
    let controller = if is_view_only {
        format!("{base_controller} (仅观看)")
    } else {
        base_controller
    };
    let route_str = route
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "p2p".to_string());
    let viewer_id = uuid::Uuid::new_v4().to_string();
    let url = format!(
        "index.html#viewer?viewerId={viewer_id}&ip={}&port={}&secret={}&target={}&controller={}&width={}&height={}&fps={}&bitrate={}&mode={}&mbps={}&rtt={}&route={}&viewOnly={}",
        url_encode_component(&target_ip),
        stream_port,
        url_encode_component(&mesh_secret),
        url_encode_component(&target_name),
        url_encode_component(&controller),
        width,
        height,
        fps,
        bitrate_kbps,
        url_encode_component(&quality_mode),
        measured_mbps,
        measured_rtt_ms,
        url_encode_component(&route_str),
        if is_view_only { 1 } else { 0 },
    );
    let title = if is_view_only {
        format!("SteedDesk (仅观看) — {target_name}")
    } else {
        format!("SteedDesk — {target_name}")
    };
    let window = WebviewWindowBuilder::new(&app, "viewer", WebviewUrl::App(url.into()))
        .title(title)
        .inner_size(1280.0, 760.0)
        .min_inner_size(640.0, 400.0)
        .resizable(true)
        .center()
        .build()
        .map_err(|e| e.to_string())?;

    *current = Some(ViewerClipboard {
        id: viewer_id.clone(),
        endpoint: (!is_view_only).then(|| {
            format!(
                "ws://{target_ip}:{stream_port}/clipboard?secret={}",
                url_encode_component(&mesh_secret)
            )
        }),
        revision: 0,
        commands: None,
    });
    let cleanup_slot = Arc::clone(&clip_slot);
    window.on_window_event(move |event| {
        if let tauri::WindowEvent::Destroyed = event {
            let cleanup = Arc::clone(&cleanup_slot);
            let id = viewer_id.clone();
            tauri::async_runtime::spawn(async move {
                let mut slot = cleanup.write().await;
                if slot.as_ref().is_some_and(|viewer| viewer.id == id) {
                    *slot = None;
                    let _ = pipe_client::send_request(&IpcRequest::SetControllingTarget {
                        target: None,
                    })
                    .await;
                }
            });
        }
    });
    let _ = pipe_client::send_request(&IpcRequest::SetControllingTarget {
        target: Some(target_name),
    })
    .await;
    Ok(())
}

/// Sizes the viewer so remote pixels map 1:1 onto local physical pixels when they fit,
/// otherwise switches the viewer to fullscreen (fit-to-screen).
#[tauri::command]
async fn fit_viewer_window(
    window: tauri::WebviewWindow,
    content_width: u32,
    content_height: u32,
    chrome_height: f64,
) -> Result<String, String> {
    let monitor = window
        .current_monitor()
        .map_err(|e| e.to_string())?
        .or(window.primary_monitor().map_err(|e| e.to_string())?)
        .ok_or_else(|| "no monitor detected".to_string())?;
    let scale = monitor.scale_factor();
    let work = monitor.work_area();
    let chrome_px = (chrome_height * scale).ceil() as u32;

    let inner = window.inner_size().map_err(|e| e.to_string())?;
    let outer = window.outer_size().map_err(|e| e.to_string())?;
    let frame_w = outer.width.saturating_sub(inner.width);
    let frame_h = outer.height.saturating_sub(inner.height);

    let need_w = content_width + frame_w;
    let need_h = content_height + chrome_px + frame_h;
    if need_w <= work.size.width && need_h <= work.size.height {
        let _ = window.set_fullscreen(false);
        let _ = window.unmaximize();
        window
            .set_size(tauri::PhysicalSize::new(content_width, content_height + chrome_px))
            .map_err(|e| e.to_string())?;
        let x = work.position.x + ((work.size.width - need_w) / 2) as i32;
        let y = work.position.y + ((work.size.height - need_h) / 2) as i32;
        let _ = window.set_position(tauri::PhysicalPosition::new(x, y));
        Ok("native".to_string())
    } else {
        window.set_fullscreen(true).map_err(|e| e.to_string())?;
        Ok("fullscreen".to_string())
    }
}

#[tauri::command]
async fn set_viewer_fullscreen(window: tauri::WebviewWindow, fullscreen: bool) -> Result<(), String> {
    window.set_fullscreen(fullscreen).map_err(|e| e.to_string())
}

#[tauri::command]
async fn disconnect_session(
    app: AppHandle,
    state: State<'_, AppState>,
    viewer_id: Option<String>,
) -> Result<(), String> {
    let mut current = state.active_clipboard.write().await;
    if let Some(id) = viewer_id {
        if !current.as_ref().is_some_and(|viewer| viewer.id == id) {
            return Ok(());
        }
    }
    *current = None;
    if let Some(w) = app.get_webview_window("viewer") {
        let _ = w.close();
    }
    let _ = pipe_client::send_request(&IpcRequest::SetControllingTarget { target: None }).await;
    let _ = pipe_client::send_request(&IpcRequest::DisconnectSession).await;
    drop(current);
    let active = {
        let mut guard = state.active_pairing.write().await;
        guard.take()
    };
    if let Some(p) = active {
        let _ = pipe_client::send_request(&IpcRequest::StopMesh).await;
        let _ = state
            .api
            .destroy_temp_pairing(&p.code, &p.session_token)
            .await;
    }
    if let Some(w) = app.get_webview_window("toolbar") {
        let _ = w.close();
    }
    if let Some(w) = app.get_webview_window("controlled-notice") {
        let _ = w.close();
    }
    Ok(())
}

async fn activate_pairing(
    state: &AppState,
    name: String,
    pairing: ActiveTempPairing,
    nodes: &[PublicNode],
    pairing_code: Option<String>,
    allow_lan_fallback: bool,
) -> Result<(), String> {
    let started = pipe_client::send_request(&IpcRequest::StartMesh {
        network_name: pairing.mesh_network_name.clone(),
        network_secret: pairing.mesh_network_secret.clone(),
        peer_uris: nodes.iter().map(|n| n.uri.clone()).collect(),
        hostname: Some(name),
        ipv4: Some(pairing.role.ipv4_cidr().into()),
        pairing_code,
    })
    .await
    .and_then(IpcResponse::into_ack);
    if let Err(message) = started {
        if !allow_lan_fallback {
            // Starting a temporary mesh may already have stopped the account mesh.
            let _ = pipe_client::send_request(&IpcRequest::StopMesh).await;
            let _ = state
                .api
                .destroy_temp_pairing(&pairing.code, &pairing.session_token)
                .await;
            return Err(message);
        }
    }
    *state.active_pairing.write().await = Some(pairing);
    Ok(())
}

#[tauri::command]
async fn create_temp_pairing(
    host_name: String,
    prefer_virtual_display: bool,
    state: State<'_, AppState>,
) -> Result<TempPairingCreateResponse, String> {
    let name = if host_name.trim().is_empty() {
        local_hostname()
    } else {
        host_name.trim().to_string()
    };
    let local_lan_ips = match pipe_client::send_request(&IpcRequest::GetStatus).await {
        Ok(IpcResponse::Status { status }) => status.lan_ips,
        _ => Vec::new(),
    };
    let resp = state
        .api
        .create_temp_pairing_with_lan(&name, prefer_virtual_display, &local_lan_ips)
        .await
        .map_err(|e| e.to_string())?;

    activate_pairing(
        &state,
        name,
        ActiveTempPairing::from(&resp),
        &resp.public_nodes,
        Some(resp.code.clone()),
        !local_lan_ips.is_empty(),
    )
    .await?;
    Ok(resp)
}

#[tauri::command]
async fn join_temp_pairing(
    code: String,
    controller_name: String,
    state: State<'_, AppState>,
) -> Result<TempPairingJoinResponse, String> {
    if let Ok(IpcResponse::Status { status }) = pipe_client::send_request(&IpcRequest::GetStatus).await
    {
        if let Some(name) = status.active_controlled_by {
            return Err(format!(
                "本机正在被「{name}」远程控制，被控期间不能再控制其他电脑"
            ));
        }
    }
    let name = if controller_name.trim().is_empty() {
        local_hostname()
    } else {
        controller_name.trim().to_string()
    };
    let resp = state
        .api
        .join_temp_pairing(&code, &name)
        .await
        .map_err(|e| e.to_string())?;

    let has_lan = !resp.host.host_lan_ips.is_empty();
    activate_pairing(
        &state,
        name,
        ActiveTempPairing::from(&resp),
        &resp.public_nodes,
        None,
        has_lan,
    )
    .await?;
    Ok(resp)
}

#[tauri::command]
async fn get_temp_pairing_status(
    code: String,
    session_token: String,
    state: State<'_, AppState>,
) -> Result<TempPairingStatusResponse, String> {
    let (local_vip, local_lan_ips) = match pipe_client::send_request(&IpcRequest::GetStatus).await {
        Ok(IpcResponse::Status { status }) => (status.virtual_ip, status.lan_ips),
        _ => (None, Vec::new()),
    };

    let resp = state
        .api
        .get_temp_pairing_status_with_lan(&code, &session_token, local_vip.as_deref(), &local_lan_ips)
        .await
        .map_err(|e| e.to_string())?;
    let ended = apply_pairing_status(&mut *state.active_pairing.write().await, &resp);
    if ended {
        let _ = pipe_client::send_request(&IpcRequest::DisconnectSession).await;
        let _ = pipe_client::send_request(&IpcRequest::StopMesh).await;
    }
    Ok(resp)
}

#[tauri::command]
async fn destroy_temp_pairing(
    code: String,
    session_token: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<TempPairingDestroyResponse, String> {
    let _ = pipe_client::send_request(&IpcRequest::DisconnectSession).await;
    let _ = pipe_client::send_request(&IpcRequest::StopMesh).await;
    let resp = state
        .api
        .destroy_temp_pairing(&code, &session_token)
        .await
        .map_err(|e| e.to_string())?;
    {
        let mut guard = state.active_pairing.write().await;
        if guard.as_ref().is_some_and(|p| p.code == code) {
            *guard = None;
        }
    }
    if let Some(w) = app.get_webview_window("viewer") {
        let _ = w.close();
    }
    if let Some(w) = app.get_webview_window("toolbar") {
        let _ = w.close();
    }
    if let Some(w) = app.get_webview_window("controlled-notice") {
        let _ = w.close();
    }
    Ok(resp)
}

#[tauri::command]
async fn get_active_temp_pairing(
    state: State<'_, AppState>,
) -> Result<Option<ActiveTempPairing>, String> {
    let guard = state.active_pairing.read().await;
    Ok(guard.clone())
}

#[tauri::command]
async fn open_control_toolbar(app: AppHandle, target_name: String) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("toolbar") {
        let _ = win.show();
        let _ = win.set_focus();
        return Ok(());
    }
    let url = format!("index.html#toolbar?target={}", url_encode_component(&target_name));
    WebviewWindowBuilder::new(&app, "toolbar", WebviewUrl::App(url.into()))
        .title("SteedDesk 工具条")
        .inner_size(520.0, 44.0)
        .decorations(false)
        .always_on_top(true)
        .resizable(false)
        .skip_taskbar(true)
        .center()
        .build()
        .map_err(|e| e.to_string())?;
    Ok(())
}

const NOTICE_ORB_SIZE: f64 = 52.0;
const NOTICE_EXPANDED_WIDTH: f64 = 276.0;
const NOTICE_HEIGHT: f64 = 52.0;

#[tauri::command]
async fn open_controlled_notice(
    app: AppHandle,
    state: State<'_, AppState>,
    controller_name: String,
) -> Result<(), String> {
    let is_hidden = state
        .controlled_notice_hidden
        .lock()
        .map(|g| *g)
        .unwrap_or(false);
    if is_hidden {
        if let Some(win) = app.get_webview_window("controlled-notice") {
            let _ = win.close();
        }
        return Ok(());
    }
    if let Ok(IpcResponse::Status { status }) = pipe_client::send_request(&IpcRequest::GetStatus).await
    {
        if status.active_controlling.is_some() {
            if let Some(win) = app.get_webview_window("controlled-notice") {
                let _ = win.close();
            }
            return Ok(());
        }
    }
    if let Some(win) = app.get_webview_window("controlled-notice") {
        let _ = win.show();
        return Ok(());
    }
    let url = format!(
        "index.html#controlled-notice?controller={}",
        url_encode_component(&controller_name)
    );
    let mut builder = WebviewWindowBuilder::new(&app, "controlled-notice", WebviewUrl::App(url.into()))
        .title("SteedDesk 被控提示")
        .inner_size(NOTICE_ORB_SIZE, NOTICE_HEIGHT)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .resizable(false)
        .skip_taskbar(true);

    if let Ok(Some(mon)) = app.primary_monitor() {
        let sf = mon.scale_factor();
        let pos = mon.position();
        let size = mon.size();
        let right_x = (pos.x as f64 / sf) + (size.width as f64 / sf) - NOTICE_ORB_SIZE - 24.0;
        let bottom_y = (pos.y as f64 / sf) + (size.height as f64 / sf) - NOTICE_HEIGHT - 68.0;
        builder = builder.position(right_x.max(16.0), bottom_y.max(16.0));
    }

    builder.build().map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
async fn close_controlled_notice(app: AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("controlled-notice") {
        let _ = win.close();
    }
    Ok(())
}

#[tauri::command]
fn set_controlled_notice_expanded(
    app: AppHandle,
    state: State<'_, AppState>,
    expanded: bool,
) -> Result<(), String> {
    let Some(win) = app.get_webview_window("controlled-notice") else {
        return Ok(());
    };
    let sf = win.scale_factor().unwrap_or(1.0);
    let current_pos = win.outer_position().ok();
    let current_size = win.outer_size().ok();
    let delta_phys = ((NOTICE_EXPANDED_WIDTH - NOTICE_ORB_SIZE) * sf).round() as i32;

    if expanded {
        let mut anchor_right = false;
        if let (Some(pos), Ok(Some(mon))) = (current_pos, win.current_monitor()) {
            let mon_right = mon.position().x + mon.size().width as i32;
            let expanded_right = pos.x + (NOTICE_EXPANDED_WIDTH * sf).round() as i32;
            if expanded_right > mon_right - (12.0 * sf) as i32 {
                anchor_right = true;
            }
        }
        if let Ok(mut g) = state.notice_anchor_right.lock() {
            *g = anchor_right;
        }
        let already_expanded = current_size
            .map(|s| (s.width as f64 / sf) > (NOTICE_ORB_SIZE + 20.0))
            .unwrap_or(false);
        if anchor_right && !already_expanded {
            if let Some(pos) = current_pos {
                let _ = win.set_position(tauri::Position::Physical(tauri::PhysicalPosition {
                    x: (pos.x - delta_phys).max(0),
                    y: pos.y,
                }));
            }
        }
        win.set_size(tauri::Size::Logical(tauri::LogicalSize {
            width: NOTICE_EXPANDED_WIDTH,
            height: NOTICE_HEIGHT,
        }))
        .map_err(|e| e.to_string())?;
    } else {
        let anchor_right = state.notice_anchor_right.lock().map(|g| *g).unwrap_or(false);
        let currently_expanded = current_size
            .map(|s| (s.width as f64 / sf) > (NOTICE_ORB_SIZE + 20.0))
            .unwrap_or(false);
        win.set_size(tauri::Size::Logical(tauri::LogicalSize {
            width: NOTICE_ORB_SIZE,
            height: NOTICE_HEIGHT,
        }))
        .map_err(|e| e.to_string())?;
        if anchor_right && currently_expanded {
            if let Some(pos) = current_pos {
                let _ = win.set_position(tauri::Position::Physical(tauri::PhysicalPosition {
                    x: pos.x + delta_phys,
                    y: pos.y,
                }));
            }
        }
    }
    Ok(())
}

#[tauri::command]
fn get_controlled_notice_hidden(state: State<'_, AppState>) -> bool {
    state
        .controlled_notice_hidden
        .lock()
        .map(|g| *g)
        .unwrap_or(false)
}

#[tauri::command]
async fn set_controlled_notice_hidden(
    app: AppHandle,
    state: State<'_, AppState>,
    hidden: bool,
) -> Result<bool, String> {
    if let Ok(mut guard) = state.controlled_notice_hidden.lock() {
        *guard = hidden;
    }
    save_ui_prefs(&state.current_ui_prefs());
    let _ = app.emit("controlled-notice-hidden-changed", hidden);
    if hidden {
        if let Some(win) = app.get_webview_window("controlled-notice") {
            let _ = win.close();
        }
    } else if let Ok(IpcResponse::Status { status }) =
        pipe_client::send_request(&IpcRequest::GetStatus).await
    {
        if let Some(controller) = status.active_controlled_by {
            if status.active_controlling.is_none() {
                let _ = open_controlled_notice(app, state, controller).await;
            }
        }
    }
    Ok(hidden)
}

#[tauri::command]
fn popup_controlled_notice_menu(app: AppHandle) -> Result<(), String> {
    let Some(win) = app.get_webview_window("controlled-notice") else {
        return Ok(());
    };
    let hide_item = MenuItem::with_id(
        &app,
        "hide_controlled_notice",
        "隐藏被控悬浮球",
        true,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;
    let menu = Menu::with_items(&app, &[&hide_item]).map_err(|e| e.to_string())?;
    win.popup_menu(&menu).map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
async fn open_lan_consent_window(
    app: AppHandle,
    request_id: String,
    controller_name: String,
    controller_ip: String,
    expires_at_ms: u64,
) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("lan-consent") {
        let _ = win.close();
    }
    let url = format!(
        "index.html#lan-consent?requestId={}&name={}&ip={}&expiresAt={}",
        url_encode_component(&request_id),
        url_encode_component(&controller_name),
        url_encode_component(&controller_ip),
        expires_at_ms,
    );
    WebviewWindowBuilder::new(&app, "lan-consent", WebviewUrl::App(url.into()))
        .title("SteedDesk 局域网连接请求")
        .inner_size(440.0, 260.0)
        .decorations(false)
        .always_on_top(true)
        .resizable(false)
        .center()
        .build()
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
async fn close_lan_consent_window(app: AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("lan-consent") {
        let _ = win.close();
    }
    Ok(())
}

#[tauri::command]
async fn close_current_window(window: tauri::Window) -> Result<(), String> {
    window.close().map_err(|e| e.to_string())
}

#[tauri::command]
fn get_install_language() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let raw = std::fs::read_to_string(dir.join("install-lang.txt")).ok()?;
    let mapped = match raw.trim() {
        "2052" => "zh-CN",
        "1028" => "zh-TW",
        "1033" => "en",
        "1041" => "ja",
        "1042" => "ko",
        "1031" => "de",
        "1036" => "fr",
        "1034" => "es",
        _ => return None,
    };
    Some(mapped.to_string())
}

#[cfg(windows)]
mod single_instance {
    use std::ffi::c_void;
    use std::ptr::null_mut;

    const ERROR_ALREADY_EXISTS: u32 = 183;
    const INFINITE: u32 = 0xFFFF_FFFF;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(attrs: *mut c_void, initial_owner: i32, name: *const u16) -> *mut c_void;
        fn CreateEventW(
            attrs: *mut c_void,
            manual_reset: i32,
            initial_state: i32,
            name: *const u16,
        ) -> *mut c_void;
        fn SetEvent(handle: *mut c_void) -> i32;
        fn WaitForSingleObject(handle: *mut c_void, millis: u32) -> u32;
        fn GetLastError() -> u32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub struct SingleInstanceGuard {
        mutex: *mut c_void,
        event: *mut c_void,
    }

    unsafe impl Send for SingleInstanceGuard {}
    unsafe impl Sync for SingleInstanceGuard {}

    impl SingleInstanceGuard {
        pub fn event_raw(&self) -> usize {
            self.event as usize
        }
    }

    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            unsafe {
                if !self.event.is_null() {
                    CloseHandle(self.event);
                }
                if !self.mutex.is_null() {
                    CloseHandle(self.mutex);
                }
            }
        }
    }

    /// Acquires a per-user Windows named mutex. Returns `None` if another SteedDesk UI instance
    /// is already running (after signaling it to restore and focus its main window).
    pub fn acquire_or_signal_existing() -> Option<SingleInstanceGuard> {
        let mutex_name = to_wide("Local\\SteedDesk_SingleInstance_Mutex_v1");
        let event_name = to_wide("Local\\SteedDesk_Activate_Event_v1");
        unsafe {
            let mutex = CreateMutexW(null_mut(), 0, mutex_name.as_ptr());
            let already_exists = GetLastError() == ERROR_ALREADY_EXISTS;
            let event = CreateEventW(null_mut(), 0, 0, event_name.as_ptr());

            if already_exists {
                if !event.is_null() {
                    let _ = SetEvent(event);
                    CloseHandle(event);
                }
                if !mutex.is_null() {
                    CloseHandle(mutex);
                }
                return None;
            }
            Some(SingleInstanceGuard { mutex, event })
        }
    }

    pub fn spawn_activation_listener(event_raw: usize, on_activate: impl Fn() + Send + 'static) {
        if event_raw == 0 {
            return;
        }
        std::thread::spawn(move || loop {
            let res = unsafe { WaitForSingleObject(event_raw as *mut c_void, INFINITE) };
            if res != 0 {
                break;
            }
            on_activate();
        });
    }
}

#[tauri::command]
fn set_tray_state(
    app: AppHandle,
    state: State<'_, AppState>,
    tray_state: String,
) -> Result<(), String> {
    let normalized = match tray_state.as_str() {
        "rearing" => "rearing",
        "galloping" => "galloping",
        _ => "standing",
    };

    if let Ok(guard) = state.last_tray_state.lock() {
        if *guard == normalized {
            return Ok(());
        }
    }

    let (bytes, tooltip) = match normalized {
        "rearing" => (TRAY_ICON_REARING, "SteedDesk 千里马桌面 · 有可控设备在线"),
        "galloping" => (TRAY_ICON_GALLOPING, "SteedDesk 千里马桌面 · 远控连接中"),
        _ => (TRAY_ICON_STANDING, "SteedDesk 千里马桌面 · 待机中"),
    };

    if let Some(tray) = app.tray_by_id(MAIN_TRAY_ID) {
        let img = tauri::image::Image::from_bytes(bytes).map_err(|e| e.to_string())?;
        tray.set_icon(Some(img)).map_err(|e| e.to_string())?;
        let _ = tray.set_tooltip(Some(tooltip));
    }

    if let Ok(mut guard) = state.last_tray_state.lock() {
        *guard = normalized.to_string();
    }
    Ok(())
}

fn apply_tray_visibility(app: &AppHandle, hidden: bool) -> Result<(), String> {
    if let Some(tray) = app.tray_by_id(MAIN_TRAY_ID) {
        tray.set_visible(!hidden).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn get_tray_hidden(state: State<'_, AppState>) -> bool {
    state.tray_hidden.lock().map(|g| *g).unwrap_or(false)
}

#[tauri::command]
fn set_tray_hidden(
    app: AppHandle,
    state: State<'_, AppState>,
    hidden: bool,
) -> Result<bool, String> {
    if let Ok(mut guard) = state.tray_hidden.lock() {
        *guard = hidden;
    }
    save_ui_prefs(&state.current_ui_prefs());
    apply_tray_visibility(&app, hidden)?;
    let _ = app.emit("tray-hidden-changed", hidden);
    Ok(hidden)
}

#[tauri::command]
fn get_quick_connect_hotkeys(state: State<'_, AppState>) -> Vec<String> {
    state
        .quick_connect_hotkeys
        .lock()
        .map(|g| g.clone())
        .unwrap_or_else(|_| vec![String::new(); hotkeys::HOTKEY_SLOT_COUNT])
}

#[tauri::command]
fn set_quick_connect_hotkeys(
    app: AppHandle,
    state: State<'_, AppState>,
    hotkeys_list: Vec<String>,
) -> Result<Vec<String>, String> {
    let prev = state
        .quick_connect_hotkeys
        .lock()
        .map(|g| g.clone())
        .unwrap_or_else(|_| vec![String::new(); hotkeys::HOTKEY_SLOT_COUNT]);

    match state.hotkeys.update_slots(hotkeys_list) {
        Ok(normalized) => {
            if let Ok(mut guard) = state.quick_connect_hotkeys.lock() {
                *guard = normalized.clone();
            }
            save_ui_prefs(&state.current_ui_prefs());
            let _ = app.emit("quick-connect-hotkeys-changed", &normalized);
            Ok(normalized)
        }
        Err(err) => {
            let _ = state.hotkeys.update_slots(prev);
            Err(err)
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(windows)]
    let single_instance_guard = match single_instance::acquire_or_signal_existing() {
        Some(g) => g,
        None => std::process::exit(0),
    };
    #[cfg(windows)]
    let activate_event_raw = single_instance_guard.event_raw();

    tauri::Builder::default()
        .manage(AppState::new())
        .setup(move |app| {
            #[cfg(windows)]
            {
                let handle = app.handle().clone();
                single_instance::spawn_activation_listener(activate_event_raw, move || {
                    if let Some(w) = handle.get_webview_window("main") {
                        let _ = w.unminimize();
                        let _ = w.show();
                        let _ = w.set_focus();
                    }
                });
            }

            let show_item = MenuItem::with_id(app, "show", "打开 SteedDesk", true, None::<&str>)?;
            let hide_tray_item = MenuItem::with_id(app, "hide_tray", "隐藏托盘图标", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_item, &hide_tray_item, &quit_item])?;

            let mut tray_builder = TrayIconBuilder::with_id(MAIN_TRAY_ID)
                .menu(&menu)
                .tooltip("SteedDesk 千里马桌面 · 待机中")
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => {
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.unminimize();
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                    "hide_tray" => {
                        let st = app.state::<AppState>();
                        if let Ok(mut guard) = st.tray_hidden.lock() {
                            *guard = true;
                        }
                        save_ui_prefs(&st.current_ui_prefs());
                        let _ = apply_tray_visibility(app, true);
                        let _ = app.emit("tray-hidden-changed", true);
                    }
                    "quit" => {
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        if let Some(w) = tray.app_handle().get_webview_window("main") {
                            let _ = w.unminimize();
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                });

            if let Ok(img) = tauri::image::Image::from_bytes(TRAY_ICON_STANDING) {
                tray_builder = tray_builder.icon(img);
            } else if let Some(icon) = app.default_window_icon().cloned() {
                tray_builder = tray_builder.icon(icon);
            }
            let tray = tray_builder.build(app)?;
            let initial_hidden = app
                .state::<AppState>()
                .tray_hidden
                .lock()
                .map(|g| *g)
                .unwrap_or(false);
            if initial_hidden {
                let _ = tray.set_visible(false);
            }

            if std::env::args().any(|a| a == "--tray") {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.hide();
                }
            }

            {
                let initial_hotkeys = app
                    .state::<AppState>()
                    .quick_connect_hotkeys
                    .lock()
                    .map(|g| g.clone())
                    .unwrap_or_else(|_| vec![String::new(); hotkeys::HOTKEY_SLOT_COUNT]);
                let hk_handle = app.handle().clone();
                app.state::<AppState>().hotkeys.init(initial_hotkeys, move |slot| {
                    let _ = hk_handle.emit_to("main", "quick-connect-slot", slot);
                });
            }
            Ok(())
        })
        .on_menu_event(|app, event| {
            if event.id.as_ref() == "hide_controlled_notice" {
                let st = app.state::<AppState>();
                if let Ok(mut guard) = st.controlled_notice_hidden.lock() {
                    *guard = true;
                }
                save_ui_prefs(&st.current_ui_prefs());
                if let Some(win) = app.get_webview_window("controlled-notice") {
                    let _ = win.close();
                }
                let _ = app.emit("controlled-notice-hidden-changed", true);
            }
        })
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    let _ = window.hide();
                    api.prevent_close();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_bootstrap,
            send_email_otp,
            login_with_otp,
            login_with_password,
            register_with_password,
            complete_login_with_eviction,
            cancel_pending_login,
            set_password_with_otp,
            change_password,
            reset_password_with_otp,
            logout,
            list_devices,
            reorder_devices,
            rename_device,
            delete_device,
            set_allow_remote,
            set_keep_awake,
            set_prefer_virtual_display,
            set_lan_discoverable,
            refresh_lan_peers,
            request_lan_control,
            poll_lan_control_request,
            cancel_lan_control_request,
            respond_lan_request,
            get_display_status,
            get_runtime_status,
            get_update_status,
            check_update_now,
            start_remote_control,
            probe_device_speed,
            open_remote_viewer,
            set_clipboard_sync_enabled,
            accept_clipboard_offer,
            dismiss_clipboard_offer,
            recognize_image_ocr,
            fit_viewer_window,
            set_viewer_fullscreen,
            disconnect_session,
            create_temp_pairing,
            join_temp_pairing,
            get_temp_pairing_status,
            destroy_temp_pairing,
            get_active_temp_pairing,
            open_control_toolbar,
            open_controlled_notice,
            close_controlled_notice,
            set_controlled_notice_expanded,
            get_controlled_notice_hidden,
            set_controlled_notice_hidden,
            popup_controlled_notice_menu,
            open_lan_consent_window,
            close_lan_consent_window,
            close_current_window,
            get_install_language,
            set_tray_state,
            get_tray_hidden,
            set_tray_hidden,
            get_quick_connect_hotkeys,
            set_quick_connect_hotkeys,
        ])
        .run(tauri::generate_context!())
        .expect("error while running SteedDesk application");

    #[cfg(windows)]
    drop(single_instance_guard);
}
