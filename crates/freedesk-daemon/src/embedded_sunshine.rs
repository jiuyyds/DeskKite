use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::process::Stdio;

use tokio::process::{Child, Command};
use tracing::{info, warn};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, STILL_ACTIVE};
use windows_sys::Win32::Security::{
    DuplicateTokenEx, SecurityIdentification, TokenPrimary, TOKEN_ALL_ACCESS, TOKEN_ASSIGN_PRIMARY,
    TOKEN_DUPLICATE, TOKEN_QUERY,
};
use windows_sys::Win32::System::RemoteDesktop::WTSGetActiveConsoleSessionId;
use windows_sys::Win32::System::Threading::{
    CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess, OpenProcessToken,
    TerminateProcess, CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION,
    STARTUPINFOW,
};

use windows_sys::Win32::Security::{SetTokenInformation, TokenSessionId};

use crate::credentials::{
    default_embedded_sunshine_auth_path, load_sunshine_auth, save_sunshine_auth, SunshineAuth,
};

pub const EMBEDDED_SUNSHINE_HTTP_PORT: u16 = 48089;
pub const EMBEDDED_SUNSHINE_HTTPS_PORT: u16 = 48084;
pub const EMBEDDED_SUNSHINE_WEBUI_PORT: u16 = 48090;

pub fn embedded_sunshine_data_dir() -> PathBuf {
    let base = std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("FreeDesk").join("sunshine")
}

fn slash_path(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

pub fn build_embedded_sunshine_conf(data_dir: &Path, hostname: &str) -> String {
    let creds_dir = data_dir.join("credentials");
    let apps_file = data_dir.join("apps.json");
    let state_file = data_dir.join("sunshine_state.json");
    let pkey_file = creds_dir.join("cakey.pem");
    let cert_file = creds_dir.join("cacert.pem");
    let log_file = data_dir.join("sunshine.log");

    format!(
        "sunshine_name = FreeDesk-{hostname}\n\
port = {EMBEDDED_SUNSHINE_HTTP_PORT}\n\
file_apps = {}\n\
file_state = {}\n\
credentials_file = {}\n\
pkey = {}\n\
cert = {}\n\
log_path = {}\n\
upnp = disabled\n\
system_tray = disabled\n\
origin_web_ui_allowed = pc\n\
min_log_level = info\n",
        slash_path(&apps_file),
        slash_path(&state_file),
        slash_path(&state_file),
        slash_path(&pkey_file),
        slash_path(&cert_file),
        slash_path(&log_file),
    )
}

pub fn default_apps_json() -> String {
    serde_json::json!({
        "env": {
            "PATH": "$(PATH);$(HOME)/.local/bin"
        },
        "apps": [
            {
                "name": "Desktop",
                "image-path": "desktop.png",
                "detached": []
            },
            {
                "name": "Desktop-Virtual",
                "image-path": "desktop-alt.png",
                "detached": []
            }
        ]
    })
    .to_string()
}

struct OwnedProcessHandle(HANDLE);
unsafe impl Send for OwnedProcessHandle {}

impl OwnedProcessHandle {
    fn is_running(&self) -> bool {
        let mut exit_code: u32 = 0;
        let ok = unsafe { GetExitCodeProcess(self.0, &mut exit_code) };
        ok != 0 && exit_code == STILL_ACTIVE as u32
    }

    fn terminate_and_close(self) {
        unsafe {
            let _ = TerminateProcess(self.0, 0);
            let _ = CloseHandle(self.0);
        }
    }
}

enum EmbeddedProcess {
    TokioChild(Child),
    SessionProcess(OwnedProcessHandle),
}

pub struct EmbeddedSunshineManager {
    pub sunshine_exe: PathBuf,
    is_service_mode: bool,
    process: Option<EmbeddedProcess>,
    last_session_id: Option<u32>,
}

impl EmbeddedSunshineManager {
    pub fn new(sunshine_exe: PathBuf, is_service_mode: bool) -> Self {
        Self {
            sunshine_exe,
            is_service_mode,
            process: None,
            last_session_id: None,
        }
    }

    pub fn is_bundled(&self) -> bool {
        self.sunshine_exe.exists()
    }

    pub fn is_running(&mut self) -> bool {
        match &mut self.process {
            Some(EmbeddedProcess::TokioChild(c)) => matches!(c.try_wait(), Ok(None)),
            Some(EmbeddedProcess::SessionProcess(h)) => h.is_running(),
            None => false,
        }
    }

    pub async fn ensure_running(&mut self) -> Result<(), String> {
        if !self.is_bundled() {
            return Ok(());
        }

        let current_session = if self.is_service_mode {
            let sid = unsafe { WTSGetActiveConsoleSessionId() };
            if sid == 0xFFFF_FFFF {
                return Ok(());
            }
            Some(sid)
        } else {
            None
        };

        if self.is_running() {
            if self.is_service_mode && current_session != self.last_session_id {
                info!("Active console session changed; restarting embedded Sunshine in new session");
                self.stop().await;
            } else {
                return Ok(());
            }
        }

        let data_dir = embedded_sunshine_data_dir();
        let creds_dir = data_dir.join("credentials");
        fs::create_dir_all(&creds_dir)
            .map_err(|e| format!("failed to create {}: {e}", creds_dir.display()))?;

        let hostname = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "WINDOWS-PC".to_string());
        let conf_path = data_dir.join("sunshine.conf");
        fs::write(&conf_path, build_embedded_sunshine_conf(&data_dir, &hostname))
            .map_err(|e| format!("failed to write sunshine.conf: {e}"))?;

        let apps_path = data_dir.join("apps.json");
        if !apps_path.exists() {
            fs::write(&apps_path, default_apps_json())
                .map_err(|e| format!("failed to write apps.json: {e}"))?;
        }

        let state_file = data_dir.join("sunshine_state.json");
        let auth_path = default_embedded_sunshine_auth_path();
        let existing_auth = load_sunshine_auth(&auth_path).ok().flatten();
        if !state_file.exists() || existing_auth.is_none() {
            let password = format!(
                "{}{}",
                uuid::Uuid::new_v4().simple(),
                uuid::Uuid::new_v4().simple()
            );
            let short_pw: String = password.chars().take(24).collect();
            let working_dir = self
                .sunshine_exe
                .parent()
                .unwrap_or_else(|| Path::new("."));

            let out = Command::new(&self.sunshine_exe)
                .current_dir(working_dir)
                .arg(&conf_path)
                .arg("--creds")
                .arg("freedesk")
                .arg(&short_pw)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output()
                .await
                .map_err(|e| format!("failed to configure embedded Sunshine creds: {e}"))?;

            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr);
                let stdout = String::from_utf8_lossy(&out.stdout);
                return Err(format!(
                    "embedded sunshine --creds failed ({:?}): {} {}",
                    out.status.code(),
                    stdout.trim(),
                    stderr.trim()
                ));
            }

            save_sunshine_auth(
                &auth_path,
                &SunshineAuth {
                    username: "freedesk".to_string(),
                    password: short_pw,
                },
            )?;
            info!("Initialized zero-config embedded Sunshine credentials");
        }

        let working_dir = self
            .sunshine_exe
            .parent()
            .unwrap_or_else(|| Path::new("."));

        if self.is_service_mode {
            let sid = current_session.unwrap();
            let handle = spawn_in_console_session(&self.sunshine_exe, &conf_path, working_dir, sid)?;
            self.process = Some(EmbeddedProcess::SessionProcess(handle));
            self.last_session_id = Some(sid);
            info!(
                "Started embedded Sunshine on port {} in console session {}",
                EMBEDDED_SUNSHINE_HTTP_PORT, sid
            );
        } else {
            let child = Command::new(&self.sunshine_exe)
                .current_dir(working_dir)
                .arg(&conf_path)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("failed to spawn embedded sunshine: {e}"))?;
            self.process = Some(EmbeddedProcess::TokioChild(child));
            self.last_session_id = None;
            info!(
                "Started embedded Sunshine on port {} (console mode)",
                EMBEDDED_SUNSHINE_HTTP_PORT
            );
        }

        Ok(())
    }

    pub async fn stop(&mut self) {
        match self.process.take() {
            Some(EmbeddedProcess::TokioChild(mut child)) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
            }
            Some(EmbeddedProcess::SessionProcess(handle)) => {
                handle.terminate_and_close();
            }
            None => {}
        }
        self.last_session_id = None;
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn spawn_in_console_session(
    exe_path: &Path,
    conf_path: &Path,
    working_dir: &Path,
    session_id: u32,
) -> Result<OwnedProcessHandle, String> {
    let mut current_token: HANDLE = null_mut();
    let ok_open = unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY | TOKEN_ALL_ACCESS,
            &mut current_token,
        )
    };
    if ok_open == 0 || current_token.is_null() {
        return Err(format!("OpenProcessToken failed ({})", unsafe { GetLastError() }));
    }

    let mut dup_token: HANDLE = null_mut();
    let ok_dup = unsafe {
        DuplicateTokenEx(
            current_token,
            TOKEN_ALL_ACCESS,
            null(),
            SecurityIdentification,
            TokenPrimary,
            &mut dup_token,
        )
    };
    unsafe {
        let _ = CloseHandle(current_token);
    }
    if ok_dup == 0 || dup_token.is_null() {
        return Err(format!("DuplicateTokenEx failed ({})", unsafe { GetLastError() }));
    }

    let sid_copy = session_id;
    let ok_set = unsafe {
        SetTokenInformation(
            dup_token,
            TokenSessionId,
            &sid_copy as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        )
    };
    if ok_set == 0 {
        let err = unsafe { GetLastError() };
        unsafe {
            let _ = CloseHandle(dup_token);
        }
        return Err(format!("SetTokenInformation(TokenSessionId={session_id}) failed ({err})"));
    }

    let mut desktop = to_wide_null("winsta0\\default");
    let mut si: STARTUPINFOW = unsafe { std::mem::zeroed() };
    si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
    si.lpDesktop = desktop.as_mut_ptr();

    let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    let cmd_str = format!("\"{}\" \"{}\"", exe_path.display(), conf_path.display());
    let mut cmd_wide = to_wide_null(&cmd_str);
    let cwd_wide = to_wide_null(&working_dir.to_string_lossy());

    let ok_create = unsafe {
        CreateProcessAsUserW(
            dup_token,
            null(),
            cmd_wide.as_mut_ptr(),
            null(),
            null(),
            0,
            CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
            null(),
            cwd_wide.as_ptr(),
            &si,
            &mut pi,
        )
    };

    unsafe {
        let _ = CloseHandle(dup_token);
    }

    if ok_create == 0 {
        let err = unsafe { GetLastError() };
        warn!("CreateProcessAsUserW failed ({err}) for session {session_id}");
        return Err(format!("CreateProcessAsUserW failed ({err})"));
    }

    unsafe {
        let _ = CloseHandle(pi.hThread);
    }
    Ok(OwnedProcessHandle(pi.hProcess))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_isolated_sunshine_conf() {
        let conf = build_embedded_sunshine_conf(Path::new(r"C:\ProgramData\FreeDesk\sunshine"), "MYPC");
        assert!(conf.contains("port = 48089"));
        assert!(conf.contains("sunshine_name = FreeDesk-MYPC"));
        assert!(conf.contains("C:/ProgramData/FreeDesk/sunshine/apps.json"));
        assert!(conf.contains("upnp = disabled"));
    }
}
