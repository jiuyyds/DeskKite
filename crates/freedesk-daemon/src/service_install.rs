use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::Duration;

use crate::host_gateway::gateway_port;
use crate::runtime_paths::RuntimePaths;

const SERVICE_NAME: &str = "FreeDeskService";
const SERVICE_DISPLAY_NAME: &str = "FreeDesk Remote Service";
const SERVICE_DESCRIPTION: &str =
    "FreeDesk unattended remote control and virtual LAN service";

const FIREWALL_GATEWAY_RULE: &str = "FreeDesk Host Gateway";
const FIREWALL_EASYTIER_RULE: &str = "FreeDesk EasyTier";
const FIREWALL_MOONLIGHT_RULE: &str = "FreeDesk Moonlight";
const FIREWALL_SUNSHINE_RULE: &str = "FreeDesk Embedded Streamer";
const FIREWALL_SUNSHINE_TCP_RULE: &str = "FreeDesk Embedded Streamer TCP";
const FIREWALL_SUNSHINE_UDP_RULE: &str = "FreeDesk Embedded Streamer UDP";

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

pub fn build_service_bin_path(exe_path: &Path) -> String {
    format!("\"{}\"", exe_path.display())
}

pub fn firewall_rules(
    port: u16,
    easytier_exe: Option<&Path>,
    moonlight_exe: Option<&Path>,
    sunshine_exe: Option<&Path>,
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
                format!("localport={port}"),
            ],
        ),
        (
            FIREWALL_SUNSHINE_TCP_RULE.to_string(),
            vec![
                "advfirewall".into(),
                "firewall".into(),
                "add".into(),
                "rule".into(),
                format!("name={FIREWALL_SUNSHINE_TCP_RULE}"),
                "dir=in".into(),
                "action=allow".into(),
                "protocol=TCP".into(),
                "localport=48084,48089,48110".into(),
            ],
        ),
        (
            FIREWALL_SUNSHINE_UDP_RULE.to_string(),
            vec![
                "advfirewall".into(),
                "firewall".into(),
                "add".into(),
                "rule".into(),
                format!("name={FIREWALL_SUNSHINE_UDP_RULE}"),
                "dir=in".into(),
                "action=allow".into(),
                "protocol=UDP".into(),
                "localport=48098-48100".into(),
            ],
        ),
    ];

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

    if let Some(ml) = moonlight_exe.filter(|p| p.exists()) {
        rules.push((
            FIREWALL_MOONLIGHT_RULE.to_string(),
            vec![
                "advfirewall".into(),
                "firewall".into(),
                "add".into(),
                "rule".into(),
                format!("name={FIREWALL_MOONLIGHT_RULE}"),
                "dir=in".into(),
                "action=allow".into(),
                format!("program={}", ml.display()),
            ],
        ));
    }

    if let Some(ss) = sunshine_exe.filter(|p| p.exists()) {
        rules.push((
            FIREWALL_SUNSHINE_RULE.to_string(),
            vec![
                "advfirewall".into(),
                "firewall".into(),
                "add".into(),
                "rule".into(),
                format!("name={FIREWALL_SUNSHINE_RULE}"),
                "dir=in".into(),
                "action=allow".into(),
                format!("program={}", ss.display()),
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

    // Stop previous service if already present
    let _ = run_cmd("sc.exe", &["stop", SERVICE_NAME]);
    wait_service_stopped(5);

    let (exists, _) = run_cmd("sc.exe", &["query", SERVICE_NAME]);
    let bin_arg = format!("binPath={bin_path}");
    let display_arg = format!("DisplayName={SERVICE_DISPLAY_NAME}");

    let (ok, out) = if exists {
        run_cmd(
            "sc.exe",
            &[
                "config",
                SERVICE_NAME,
                &bin_arg,
                "start=",
                "auto",
                "obj=",
                "LocalSystem",
                &display_arg,
            ],
        )
    } else {
        run_cmd(
            "sc.exe",
            &[
                "create",
                SERVICE_NAME,
                &bin_arg,
                "start=",
                "auto",
                "obj=",
                "LocalSystem",
                &display_arg,
            ],
        )
    };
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

    // Refresh Windows Firewall rules idempotently
    for name in [
        FIREWALL_GATEWAY_RULE,
        FIREWALL_EASYTIER_RULE,
        FIREWALL_MOONLIGHT_RULE,
        FIREWALL_SUNSHINE_RULE,
        FIREWALL_SUNSHINE_TCP_RULE,
        FIREWALL_SUNSHINE_UDP_RULE,
    ] {
        delete_firewall_rule(name);
    }

    for (name, args) in firewall_rules(
        gateway_port(),
        Some(&paths.easytier_core),
        Some(&paths.moonlight_exe),
        Some(&paths.sunshine_exe),
    ) {
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let (fw_ok, fw_out) = run_cmd("netsh", &arg_refs);
        if !fw_ok {
            return Err(format!("failed to add firewall rule '{name}': {fw_out}"));
        }
    }

    let (start_ok, start_out) = run_cmd("sc.exe", &["start", SERVICE_NAME]);
    if !start_ok && !start_out.contains("1056") {
        return Err(format!("failed to start {SERVICE_NAME}: {start_out}"));
    }

    Ok(())
}

pub fn uninstall_service() -> Result<(), String> {
    let _ = run_cmd("sc.exe", &["stop", SERVICE_NAME]);
    wait_service_stopped(5);

    let _ = run_cmd("sc.exe", &["delete", SERVICE_NAME]);
    let _ = run_cmd("taskkill", &["/F", "/IM", "easytier-core.exe"]);

    for name in [
        FIREWALL_GATEWAY_RULE,
        FIREWALL_EASYTIER_RULE,
        FIREWALL_MOONLIGHT_RULE,
        FIREWALL_SUNSHINE_RULE,
        FIREWALL_SUNSHINE_TCP_RULE,
        FIREWALL_SUNSHINE_UDP_RULE,
    ] {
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
    fn builds_gateway_firewall_rule_without_existing_sidecars() {
        let rules = firewall_rules(48190, None, None, None);
        assert_eq!(rules.len(), 3);
        assert_eq!(rules[0].0, FIREWALL_GATEWAY_RULE);
        assert!(rules[0].1.contains(&"localport=48190".to_string()));
    }
}
