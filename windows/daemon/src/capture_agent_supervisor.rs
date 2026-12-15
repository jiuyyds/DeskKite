use std::ffi::c_void;
use std::path::Path;
use std::ptr::{null, null_mut};

use tracing::{info, warn};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, STILL_ACTIVE};
use windows_sys::Win32::Security::{
    DuplicateTokenEx, SecurityIdentification, SecurityImpersonation, SetTokenInformation,
    TokenPrimary, TokenSessionId, TOKEN_ALL_ACCESS, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE,
    TOKEN_QUERY,
};
use windows_sys::Win32::System::RemoteDesktop::WTSGetActiveConsoleSessionId;
use windows_sys::Win32::System::Threading::{
    CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess, OpenProcessToken,
    TerminateProcess, CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION,
    STARTUPINFOW,
};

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

/// Runs in `FreeDeskService` (`LocalSystem` / Session 0) to keep a single `--capture-agent`
/// child alive inside the active interactive/lockscreen Windows console session so DXGI
/// Desktop Duplication and hardware H.264 encoding have full desktop access.
pub struct CaptureAgentSupervisor {
    handle: Option<OwnedProcessHandle>,
    last_session_id: Option<u32>,
}

impl CaptureAgentSupervisor {
    pub fn new() -> Self {
        Self {
            handle: None,
            last_session_id: None,
        }
    }

    pub fn ensure_running(&mut self) -> Result<(), String> {
        let sid = unsafe { WTSGetActiveConsoleSessionId() };
        if sid == 0xFFFF_FFFF {
            return Ok(());
        }

        if let Some(ref h) = self.handle {
            if h.is_running() {
                if self.last_session_id == Some(sid) {
                    return Ok(());
                }
                info!("Console session changed ({:?} -> {}); restarting capture agent", self.last_session_id, sid);
                self.stop();
            } else {
                self.stop();
            }
        }

        let exe_path = std::env::current_exe()
            .map_err(|e| format!("failed to resolve current exe for capture agent: {e}"))?;
        let working_dir = exe_path.parent().unwrap_or_else(|| Path::new("."));
        let h = spawn_capture_agent_in_session(&exe_path, working_dir, sid)?;
        self.handle = Some(h);
        self.last_session_id = Some(sid);
        info!("Started native capture agent in console session {}", sid);
        Ok(())
    }

    pub fn stop(&mut self) {
        if let Some(h) = self.handle.take() {
            h.terminate_and_close();
        }
        self.last_session_id = None;
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn spawn_capture_agent_in_session(
    exe_path: &Path,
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
    let cmd_str = format!("\"{}\" --capture-agent", exe_path.display());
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
        warn!("CreateProcessAsUserW --capture-agent failed ({err}) for session {session_id}");
        return Err(format!("CreateProcessAsUserW failed ({err})"));
    }

    unsafe {
        let _ = CloseHandle(pi.hThread);
    }
    Ok(OwnedProcessHandle(pi.hProcess))
}

#[link(name = "wtsapi32")]
extern "system" {
    fn WTSQueryUserToken(session_id: u32, ph_token: *mut HANDLE) -> i32;
}

#[link(name = "userenv")]
extern "system" {
    fn CreateEnvironmentBlock(
        lp_environment: *mut *mut c_void,
        h_token: HANDLE,
        b_inherit: i32,
    ) -> i32;
    fn DestroyEnvironmentBlock(lp_environment: *mut c_void) -> i32;
}

/// Launches the interactive desktop UI (`SteedDesk.exe`) inside the active Windows console user
/// session as the logged-in user (never as `SYSTEM`). Intended to be called from `FreeDeskService`
/// or a LocalSystem silent-update helper via `freedesk-daemon.exe --launch-ui [--tray]`.
pub fn launch_ui_in_active_session(ui_exe: &Path, start_in_tray: bool) -> Result<(), String> {
    if !ui_exe.is_file() {
        return Err(format!("UI executable not found: {}", ui_exe.display()));
    }

    let sid = unsafe { WTSGetActiveConsoleSessionId() };
    if sid == 0xFFFF_FFFF {
        return Err("no active Windows console session".to_string());
    }

    let mut user_token: HANDLE = null_mut();
    let ok_query = unsafe { WTSQueryUserToken(sid, &mut user_token) };
    if ok_query == 0 || user_token.is_null() {
        return Err(format!(
            "WTSQueryUserToken(session={sid}) failed ({})",
            unsafe { GetLastError() }
        ));
    }

    let mut primary_token: HANDLE = null_mut();
    let ok_dup = unsafe {
        DuplicateTokenEx(
            user_token,
            TOKEN_ALL_ACCESS,
            null(),
            SecurityImpersonation,
            TokenPrimary,
            &mut primary_token,
        )
    };
    unsafe {
        let _ = CloseHandle(user_token);
    }
    if ok_dup == 0 || primary_token.is_null() {
        return Err(format!("DuplicateTokenEx(user) failed ({})", unsafe {
            GetLastError()
        }));
    }

    let mut env_block: *mut c_void = null_mut();
    let has_env = unsafe { CreateEnvironmentBlock(&mut env_block, primary_token, 0) } != 0;

    let mut desktop = to_wide_null("winsta0\\default");
    let mut si: STARTUPINFOW = unsafe { std::mem::zeroed() };
    si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
    si.lpDesktop = desktop.as_mut_ptr();

    let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    let cmd_str = if start_in_tray {
        format!("\"{}\" --tray", ui_exe.display())
    } else {
        format!("\"{}\"", ui_exe.display())
    };
    let mut cmd_wide = to_wide_null(&cmd_str);
    let working_dir = ui_exe.parent().unwrap_or_else(|| Path::new("."));
    let cwd_wide = to_wide_null(&working_dir.to_string_lossy());

    let flags = if has_env {
        CREATE_UNICODE_ENVIRONMENT
    } else {
        0
    };

    let ok_create = unsafe {
        CreateProcessAsUserW(
            primary_token,
            null(),
            cmd_wide.as_mut_ptr(),
            null(),
            null(),
            0,
            flags,
            if has_env { env_block as *const c_void } else { null() },
            cwd_wide.as_ptr(),
            &si,
            &mut pi,
        )
    };

    if has_env && !env_block.is_null() {
        unsafe {
            let _ = DestroyEnvironmentBlock(env_block);
        }
    }
    unsafe {
        let _ = CloseHandle(primary_token);
    }

    if ok_create == 0 {
        return Err(format!(
            "CreateProcessAsUserW(UI) failed ({}) for session {sid}",
            unsafe { GetLastError() }
        ));
    }

    unsafe {
        let _ = CloseHandle(pi.hThread);
        let _ = CloseHandle(pi.hProcess);
    }
    info!(
        "Launched UI {} in active console session {} (tray={})",
        ui_exe.display(),
        sid,
        start_in_tray
    );
    Ok(())
}
