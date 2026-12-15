use std::mem::size_of;
use std::ptr::null_mut;

use freedesk_core::model::{DisplayItem, DisplayReport};
use windows_sys::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
    DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_TARGET_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
};
use windows_sys::Win32::Foundation::ERROR_SUCCESS;

fn utf16_z_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn format_output_technology(tech: i32) -> String {
    match tech {
        0 => "VGA".to_string(),
        4 => "DVI".to_string(),
        5 => "HDMI".to_string(),
        6 => "LVDS".to_string(),
        10 => "DISPLAYPORT_EXTERNAL".to_string(),
        11 => "DISPLAYPORT_EMBEDDED".to_string(),
        15 => "MIRACAST".to_string(),
        16 => "INDIRECT_WIRED".to_string(),
        17 => "INDIRECT_VIRTUAL".to_string(),
        t if t == -2147483648_i32 => "INTERNAL".to_string(),
        other => format!("OTHER_{}", other),
    }
}

pub fn probe_active_displays() -> Result<DisplayReport, String> {
    let mut path_count: u32 = 0;
    let mut mode_count: u32 = 0;

    let err = unsafe {
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
    };
    if err != ERROR_SUCCESS {
        return Err(format!("GetDisplayConfigBufferSizes failed: {err}"));
    }

    let mut paths: Vec<DISPLAYCONFIG_PATH_INFO> =
        unsafe { vec![std::mem::zeroed(); path_count as usize] };
    let mut modes: Vec<DISPLAYCONFIG_MODE_INFO> =
        unsafe { vec![std::mem::zeroed(); mode_count as usize] };

    if path_count > 0 {
        let err = unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                null_mut(),
            )
        };
        if err != ERROR_SUCCESS {
            return Err(format!("QueryDisplayConfig failed: {err}"));
        }
    }

    let mut displays = Vec::with_capacity(path_count as usize);
    for p in paths.into_iter().take(path_count as usize) {
        let mut target_name: DISPLAYCONFIG_TARGET_DEVICE_NAME = unsafe { std::mem::zeroed() };
        target_name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
        target_name.header.size = size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
        target_name.header.adapterId = p.targetInfo.adapterId;
        target_name.header.id = p.targetInfo.id;

        let mut friendly_name = String::new();
        let mut device_path = String::new();
        let rc = unsafe { DisplayConfigGetDeviceInfo(&mut target_name.header) };
        if rc == ERROR_SUCCESS as i32 {
            friendly_name = utf16_z_to_string(&target_name.monitorFriendlyDeviceName);
            device_path = utf16_z_to_string(&target_name.monitorDevicePath);
        }

        let tech = p.targetInfo.outputTechnology;
        let lower_name = friendly_name.to_ascii_lowercase();
        let lower_path = device_path.to_ascii_lowercase();
        let is_virtual = tech == 16
            || tech == 17
            || lower_name.contains("sudovda")
            || lower_name.contains("virtual")
            || lower_path.contains("sudovda");

        let denom = p.targetInfo.refreshRate.Denominator;
        let refresh_hz = if denom > 0 {
            let raw = f64::from(p.targetInfo.refreshRate.Numerator) / f64::from(denom);
            (raw * 100.0).round() / 100.0
        } else {
            0.0
        };

        displays.push(DisplayItem {
            source_id: p.sourceInfo.id,
            target_id: p.targetInfo.id,
            output_technology: format_output_technology(tech),
            is_virtual,
            target_available: p.targetInfo.targetAvailable != 0,
            refresh_hz,
            friendly_name,
            device_path,
        });
    }

    let physical_active_count = displays
        .iter()
        .filter(|d| !d.is_virtual && d.target_available)
        .count();
    let virtual_active_count = displays.iter().filter(|d| d.is_virtual).count();

    Ok(DisplayReport {
        active_path_count: displays.len(),
        physical_active_count,
        virtual_active_count,
        should_use_virtual_display: physical_active_count == 0,
        displays,
    })
}
