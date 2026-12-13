use windows_sys::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED,
};

/// Prevents the system from entering automatic sleep while allowing the monitor to turn off.
pub fn set_keep_awake(enabled: bool) -> bool {
    let flags = if enabled {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    let prev = unsafe { SetThreadExecutionState(flags) };
    prev != 0
}
