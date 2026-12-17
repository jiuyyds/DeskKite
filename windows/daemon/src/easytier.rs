#![allow(dead_code)]
use std::path::PathBuf;
use std::process::Stdio;

use freedesk_core::mesh::{parse_easytier_node_ipv4, parse_easytier_peer_json};
use freedesk_core::model::MeshPeerStatus;
use tokio::process::{Child, Command};

#[derive(Debug, Clone)]
pub struct EasyTierConfig {
    pub core_bin: PathBuf,
    pub cli_bin: PathBuf,
    pub network_name: String,
    pub network_secret: String,
    pub hostname: String,
    pub peer_uris: Vec<String>,
    pub rpc_portal: String,
    pub ipv4: Option<String>,
}

pub struct EasyTierProcess {
    child: Option<Child>,
}

impl EasyTierProcess {
    pub fn spawn(cfg: &EasyTierConfig) -> Result<Self, String> {
        if !cfg.core_bin.exists() {
            return Err(format!(
                "easytier-core binary not found at {}",
                cfg.core_bin.display()
            ));
        }
        let mut cmd = Command::new(&cfg.core_bin);
        cmd.arg("--network-name")
            .arg(&cfg.network_name)
            .arg("--network-secret")
            .arg(&cfg.network_secret)
            .arg("--hostname")
            .arg(&cfg.hostname);

        if let Some(ref ip_cidr) = cfg.ipv4 {
            cmd.arg("-i").arg(ip_cidr);
        } else {
            cmd.arg("-d");
        }

        cmd.arg("--rpc-portal")
            .arg(&cfg.rpc_portal)
            .arg("--latency-first=true")
            .arg("--multi-thread=true")
            .arg("--default-protocol")
            .arg("udp")
            .arg("--compression")
            .arg("none")
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        for uri in &cfg.peer_uris {
            cmd.arg("--peers").arg(uri);
        }

        let child = cmd
            .spawn()
            .map_err(|e| format!("failed to spawn easytier-core: {e}"))?;
        Ok(Self { child: Some(child) })
    }

    pub fn is_running(&mut self) -> bool {
        match self.child.as_mut() {
            Some(c) => matches!(c.try_wait(), Ok(None)),
            None => false,
        }
    }

    pub async fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
    }
}

pub struct EasyTierManager {
    pub core_bin: PathBuf,
    pub cli_bin: PathBuf,
    pub rpc_portal: String,
    process: Option<EasyTierProcess>,
    current_network_name: Option<String>,
    assigned_ipv4: Option<String>,
}

impl EasyTierManager {
    pub fn new(core_bin: PathBuf, cli_bin: PathBuf) -> Self {
        Self {
            core_bin,
            cli_bin,
            rpc_portal: "127.0.0.1:15888".to_string(),
            process: None,
            current_network_name: None,
            assigned_ipv4: None,
        }
    }

    pub fn is_active(&mut self) -> bool {
        self.process.as_mut().is_some_and(|p| p.is_running())
    }

    pub fn assigned_ipv4(&self) -> Option<String> {
        self.assigned_ipv4.clone()
    }

    pub async fn start(
        &mut self,
        network_name: String,
        network_secret: String,
        hostname: String,
        peer_uris: Vec<String>,
        ipv4: Option<String>,
    ) -> Result<(), String> {
        if self.current_network_name.as_deref() == Some(network_name.as_str()) && self.is_active()
        {
            return Ok(());
        }

        self.stop().await;

        let stripped_ip = ipv4
            .as_deref()
            .and_then(|s| s.split('/').next())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let cfg = EasyTierConfig {
            core_bin: self.core_bin.clone(),
            cli_bin: self.cli_bin.clone(),
            network_name: network_name.clone(),
            network_secret,
            hostname,
            peer_uris,
            rpc_portal: self.rpc_portal.clone(),
            ipv4,
        };
        let proc = EasyTierProcess::spawn(&cfg)?;
        self.process = Some(proc);
        self.current_network_name = Some(network_name);
        self.assigned_ipv4 = stripped_ip;
        Ok(())
    }

    pub async fn stop(&mut self) {
        if let Some(mut p) = self.process.take() {
            p.stop().await;
        }
        self.current_network_name = None;
        self.assigned_ipv4 = None;
    }

    pub async fn query_local_ipv4(&self) -> Result<Option<String>, String> {
        if !self.cli_bin.exists() {
            return Ok(None);
        }
        let out = Command::new(&self.cli_bin)
            .arg("-p")
            .arg(&self.rpc_portal)
            .arg("-o")
            .arg("json")
            .arg("node")
            .output()
            .await
            .map_err(|e| format!("easytier-cli node failed: {e}"))?;
        if !out.status.success() {
            return Ok(None);
        }
        let text = String::from_utf8_lossy(&out.stdout);
        Ok(parse_easytier_node_ipv4(&text))
    }

    pub async fn query_peers(&self) -> Result<Vec<MeshPeerStatus>, String> {
        if !self.cli_bin.exists() {
            return Ok(Vec::new());
        }
        let out = Command::new(&self.cli_bin)
            .arg("-p")
            .arg(&self.rpc_portal)
            .arg("-o")
            .arg("json")
            .arg("peer")
            .output()
            .await
            .map_err(|e| format!("easytier-cli peer failed: {e}"))?;
        if !out.status.success() {
            return Ok(Vec::new());
        }
        let text = String::from_utf8_lossy(&out.stdout);
        parse_easytier_peer_json(&text)
    }
}
