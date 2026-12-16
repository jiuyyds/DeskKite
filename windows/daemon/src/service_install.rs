use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::Duration;

use crate::host_gateway::gateway_port;
use crate::lan_discovery::lan_discovery_port;
use crate::native_stream::server::stream_port;
use crate::runtime_paths::RuntimePaths;

const SERVICE_NAME: &str = "FreeDeskService";
const SERVICE_DISPLAY_NAME: &str = "FreeDesk Remote Service";
const SERVICE_DESCRIPTION: &str =
    "FreeDesk unattended native remote control and virtual LAN service";

const FIREWALL_GATEWAY_RULE: &str = "FreeDesk Host Gateway";
const FIREWALL_STREAM_RULE: &str = "FreeDesk Native Stream";
const FIREWALL_LAN_DISCOVERY_RULE: &str = "FreeDesk LAN Discovery";
const FIREWALL_EASYTIER_RULE: &str = "FreeDesk EasyTier";
const FIREWALL_DAEMON_RULE: &str = "FreeDesk Daemon";

// Legacy rules cleaned up automatically on upgrade/uninstall
const LEGACY_FIREWALL_RULES: &[&str] = &[
    "FreeDesk Moonlight",
    "FreeDesk Embedded Streamer",
    "FreeDesk Embedded Streamer TCP",
    "FreeDesk Embedded Streamer UDP",
];

fn run_cmd(program: &str, args: &[&str]) -> (bool, String) {
    match Command::new(program).args(args).output() {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let combined = match (stdout.is_empty(), stderr.is_empty()) {
                (false, false) => format!("{stdout}\n{stderr}"),
                (false, true) => stdout,
                (true, false) => stderr,
                (true, true) => String::new(),
            };
            (out.status.success(), combined)
        }
        Err(e) => (false, format!("failed to run {program}: {e}")),
    }
}

fn append_install_log(msg: &str) {
    let dir = Path::new(r"C:\ProgramData\FreeDesk");
    let _ = fs::create_dir_all(dir);
    if let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("service-install.log"))
    {
        let _ = writeln!(f, "{msg}");
    }
}

pub fn build_service_bin_path(exe_path: &Path) -> String {
    format!("\"{}\"", exe_path.display())
}

pub fn build_sc_service_args(exists: bool, bin_path: &str) -> Vec<String> {
    vec![
        if exists { "config" } else { "create" }.to_string(),
        SERVICE_NAME.to_string(),
        "binPath=".to_string(),
        bin_path.to_string(),
        "start=".to_string(),
        "auto".to_string(),
        "obj=".to_string(),
        "LocalSystem".to_string(),
        "DisplayName=".to_string(),
        SERVICE_DISPLAY_NAME.to_string(),
    ]
}

pub fn firewall_rules(
    gw_port: u16,
    ws_port: u16,
    daemon_exe: Option<&Path>,
    easytier_exe: Option<&Path>,
) -> Vec<(String, Vec<String>)> {
    let mut rules = vec![
        (
            FIREWALL_GATEWAY_RULE.to_string(),
            vec![
                "advfirewall".into(),
                "firewall".into(),
                "add".into(),
                "rule".into(),
                format!("name={FIREWALL_GATEWAY_RULE}"),
                "dir=in".into(),
                "action=allow".into(),
                "protocol=TCP".into(),
                format!("localport={gw_port}"),
            ],
        ),
        (
            FIREWALL_STREAM_RULE.to_string(),
            vec![
                "advfirewall".into(),
                "firewall".into(),
                "add".into(),
                "rule".into(),
                format!("name={FIREWALL_STREAM_RULE}"),
                "dir=in".into(),
                "action=allow".into(),
                "protocol=TCP".into(),
                format!("localport={ws_port}"),
            ],
        ),
        (
            FIREWALL_LAN_DISCOVERY_RULE.to_string(),
            vec![
                "advfirewall".into(),
                "firewall".into(),
                "add".into(),
                "rule".into(),
                format!("name={FIREWALL_LAN_DISCOVERY_RULE}"),
                "dir=in".into(),
                "action=allow".into(),
                "protocol=UDP".into(),
                format!("localport={}", lan_discovery_port()),
            ],
        ),
    ];

    if let Some(d) = daemon_exe.filter(|p| p.exists()) {
        rules.push((
            FIREWALL_DAEMON_RULE.to_string(),
            vec![
                "advfirewall".into(),
                "firewall".into(),
                "add".into(),
                "rule".into(),
                format!("name={FIREWALL_DAEMON_RULE}"),
                "dir=in".into(),
                "action=allow".into(),
                format!("program={}", d.display()),
            ],
        ));
    }

    if let Some(et) = easytier_exe.filter(|p| p.exists()) {
        rules.push((
            FIREWALL_EASYTIER_RULE.to_string(),
            vec![
                "advfirewall".into(),
                "firewall".into(),
                "add".into(),
                "rule".into(),
                format!("name={FIREWALL_EASYTIER_RULE}"),
                "dir=in".into(),
                "action=allow".into(),
                format!("program={}", et.display()),
            ],
        ));
    }

    rules
}

fn delete_firewall_rule(name: &str) {
    let name_arg = format!("name={name}");
    let _ = run_cmd(
        "netsh",
        &["advfirewall", "firewall", "delete", "rule", &name_arg],
    );
}

fn wait_service_stopped(max_wait_secs: u64) {
    for _ in 0..max_wait_secs * 2 {
        let (_, output) = run_cmd("sc.exe", &["query", SERVICE_NAME]);
        if output.contains("STOPPED") || output.contains("1060") {
            return;
        }
        thread::sleep(Duration::from_millis(500));
    }
}

pub fn install_service() -> Result<(), String> {
    let exe_path = std::env::current_exe()
        .map_err(|e| format!("failed to locate current daemon executable: {e}"))?;
    let bin_path = build_service_bin_path(&exe_path);
    let paths = RuntimePaths::discover();

    let _ = run_cmd("sc.exe", &["stop", SERVICE_NAME]);
    wait_service_stopped(5);

    let (exists, _) = run_cmd("sc.exe", &["query", SERVICE_NAME]);
    let sc_args = build_sc_service_args(exists, &bin_path);
    let sc_arg_refs: Vec<&str> = sc_args.iter().map(String::as_str).collect();
    let (ok, out) = run_cmd("sc.exe", &sc_arg_refs);
    append_install_log(&format!(
        "install_service(exists={exists}, bin={bin_path}): ok={ok} out={out}"
    ));
    if !ok {
        return Err(format!("sc.exe service registration failed: {out}"));
    }

    let _ = run_cmd("sc.exe", &["description", SERVICE_NAME, SERVICE_DESCRIPTION]);
    let _ = run_cmd(
        "sc.exe",
        &[
            "failure",
            SERVICE_NAME,
            "reset=",
            "86400",
            "actions=",
            "restart/5000/restart/10000/restart/30000",
        ],
    );

    for name in [
        FIREWALL_GATEWAY_RULE,
        FIREWALL_STREAM_RULE,
        FIREWALL_LAN_DISCOVERY_RULE,
        FIREWALL_DAEMON_RULE,
        FIREWALL_EASYTIER_RULE,
    ]
    .iter()
    .chain(LEGACY_FIREWALL_RULES.iter())
    {
        delete_firewall_rule(name);
    }

    for (name, args) in firewall_rules(
        gateway_port(),
        stream_port(),
        Some(&exe_path),
        Some(&paths.easytier_core),
    ) {
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let (fw_ok, fw_out) = run_cmd("netsh", &arg_refs);
        if !fw_ok {
            append_install_log(&format!("firewall rule '{name}' failed: {fw_out}"));
            return Err(format!("failed to add firewall rule '{name}': {fw_out}"));
        }
    }
    append_install_log("firewall rules configured");

    let (start_ok, start_out) = run_cmd("sc.exe", &["start", SERVICE_NAME]);
    append_install_log(&format!("sc.exe start {SERVICE_NAME}: ok={start_ok} out={start_out}"));
    if !start_ok && !start_out.contains("1056") {
        return Err(format!("failed to start {SERVICE_NAME}: {start_out}"));
    }

    Ok(())
}

pub fn parse_sc_qc_binary_path(qc_output: &str) -> Option<String> {
    for line in qc_output.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("BINARY_PATH_NAME") {
            if let Some((_, val)) = rest.split_once(':') {
                let raw = val.trim();
                if raw.is_empty() {
                    return None;
                }
                let cleaned = if let Some(after_quote) = raw.strip_prefix('"') {
                    after_quote
                        .split_once('"')
                        .map(|(p, _)| p)
                        .unwrap_or(after_quote)
                } else {
                    raw.split_whitespace().next().unwrap_or(raw)
                };
                if !cleaned.is_empty() {
                    return Some(cleaned.to_string());
                }
            }
        }
    }
    None
}

fn normalize_windows_path(p: &str) -> String {
    p.trim()
        .trim_matches('"')
        .replace('/', "\\")
        .to_ascii_lowercase()
}

pub fn should_uninstall_service_for_current_exe(
    configured_bin: Option<&str>,
    current_exe: &Path,
    configured_exists: bool,
) -> bool {
    let Some(bin) = configured_bin else {
        return true;
    };
    let configured_norm = normalize_windows_path(bin);
    let current_norm = normalize_windows_path(&current_exe.to_string_lossy());
    if configured_norm == current_norm {
        return true;
    }
    !configured_exists
}

pub fn uninstall_service() -> Result<(), String> {
    if let Ok(current_exe) = std::env::current_exe() {
        let (qc_ok, qc_out) = run_cmd("sc.exe", &["qc", SERVICE_NAME]);
        if qc_ok {
            let configured_bin = parse_sc_qc_binary_path(&qc_out);
            let configured_exists = configured_bin
                .as_deref()
                .map(|p| Path::new(p).exists())
                .unwrap_or(false);
            if !should_uninstall_service_for_current_exe(
                configured_bin.as_deref(),
                &current_exe,
                configured_exists,
            ) {
                append_install_log(&format!(
                    "uninstall_service skipped: {SERVICE_NAME} is owned by another active installation ({:?}), current_exe={}",
                    configured_bin,
                    current_exe.display()
                ));
                return Ok(());
            }
        }
    }

    let _ = run_cmd("sc.exe", &["stop", SERVICE_NAME]);
    wait_service_stopped(5);

    let _ = run_cmd("sc.exe", &["delete", SERVICE_NAME]);
    let _ = run_cmd("taskkill", &["/F", "/IM", "easytier-core.exe"]);

    for name in [
        FIREWALL_GATEWAY_RULE,
        FIREWALL_STREAM_RULE,
        FIREWALL_LAN_DISCOVERY_RULE,
        FIREWALL_DAEMON_RULE,
        FIREWALL_EASYTIER_RULE,
    ]
    .iter()
    .chain(LEGACY_FIREWALL_RULES.iter())
    {
        delete_firewall_rule(name);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn quotes_service_bin_path() {
        let path = PathBuf::from(r"C:\Program Files\FreeDesk\freedesk-daemon.exe");
        assert_eq!(
            build_service_bin_path(&path),
            r#""C:\Program Files\FreeDesk\freedesk-daemon.exe""#
        );
    }

    #[test]
    fn builds_gateway_and_stream_firewall_rules() {
        let rules = firewall_rules(48190, 48191, None, None);
        assert_eq!(rules.len(), 3);
        assert_eq!(rules[0].0, FIREWALL_GATEWAY_RULE);
        assert!(rules[0].1.contains(&"localport=48190".to_string()));
        assert_eq!(rules[1].0, FIREWALL_STREAM_RULE);
        assert!(rules[1].1.contains(&"localport=48191".to_string()));
        assert_eq!(rules[2].0, FIREWALL_LAN_DISCOVERY_RULE);
        assert!(rules[2].1.contains(&"protocol=UDP".to_string()));
    }

    #[test]
    fn builds_sc_service_args_with_space_separated_options() {
        let create_args = build_sc_service_args(false, r#""C:\Program Files\SteedDesk\freedesk-daemon.exe""#);
        assert_eq!(create_args[0], "create");
        assert_eq!(create_args[1], SERVICE_NAME);
        assert_eq!(create_args[2], "binPath=");
        assert_eq!(create_args[3], r#""C:\Program Files\SteedDesk\freedesk-daemon.exe""#);
        assert_eq!(create_args[8], "DisplayName=");
        assert_eq!(create_args[9], SERVICE_DISPLAY_NAME);

        let config_args = build_sc_service_args(true, r#""C:\Program Files\SteedDesk\freedesk-daemon.exe""#);
        assert_eq!(config_args[0], "config");
        assert_eq!(config_args[2], "binPath=");
        assert_eq!(config_args[8], "DisplayName=");
    }

    #[test]
    fn parses_sc_qc_binary_path_and_protects_other_active_install() {
        let sample = r#"
[SC] QueryServiceConfig SUCCESS

SERVICE_NAME: FreeDeskService
        TYPE               : 10  WIN32_OWN_PROCESS
        START_TYPE         : 2   AUTO_START
        BINARY_PATH_NAME   : "C:\Program Files\SteedDesk\freedesk-daemon.exe"
        DISPLAY_NAME       : FreeDesk Remote Desktop Service
"#;
        let parsed = parse_sc_qc_binary_path(sample);
        assert_eq!(
            parsed.as_deref(),
            Some(r"C:\Program Files\SteedDesk\freedesk-daemon.exe")
        );

        let old_deskkite = PathBuf::from(r"C:\Program Files\DeskKite\freedesk-daemon.exe");
        let new_steeddesk = PathBuf::from(r"C:\Program Files\SteedDesk\freedesk-daemon.exe");

        assert!(!should_uninstall_service_for_current_exe(
            parsed.as_deref(),
            &old_deskkite,
            true
        ));
        assert!(should_uninstall_service_for_current_exe(
            parsed.as_deref(),
            &old_deskkite,
            false
        ));
        assert!(should_uninstall_service_for_current_exe(
            parsed.as_deref(),
            &new_steeddesk,
            true
        ));
    }
}
