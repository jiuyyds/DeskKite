use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use freedesk_core::adaptive::{
    AdaptiveQualityController, NetworkSample, QualityTier, QualityTierId, QUALITY_TIERS,
};
use freedesk_core::ipc::{MeshPeerStatus, StreamConnectResult};
use freedesk_core::pairing::build_moonlight_stream_args;
use tokio::process::{Child, Command};
use tracing::{info, warn};

use crate::host_gateway::{gateway_port, HostCapabilities};

#[derive(Debug, Clone)]
pub struct ProbeMetrics {
    pub rtt_ms: f64,
    pub throughput_mbps: f64,
}

pub struct ActiveStream {
    pub target_ip: String,
    pub target_name: String,
    pub app_name: String,
    pub mesh_secret: String,
    pub quality_mode: String,
    pub current_tier: QualityTier,
    pub controller: AdaptiveQualityController,
    pub last_probe_mbps: f64,
    pub last_probe_rtt_ms: f64,
    child: Child,
}

pub struct StreamManager {
    pub moonlight_exe: PathBuf,
    pub active: Option<ActiveStream>,
}

impl StreamManager {
    pub fn new(moonlight_exe: PathBuf) -> Self {
        Self {
            moonlight_exe,
            active: None,
        }
    }

    pub async fn connect(
        &mut self,
        target_ip: String,
        target_name: String,
        mesh_secret: String,
        quality_mode: String,
        force_virtual_display: bool,
        peers: &[MeshPeerStatus],
    ) -> Result<StreamConnectResult, String> {
        if !self.moonlight_exe.exists() {
            return Err(format!(
                "Moonlight-Qt 可执行文件不存在：{}",
                self.moonlight_exe.display()
            ));
        }

        let port = gateway_port();
        let probe = probe_remote_bandwidth(&target_ip, port).await?;
        let caps = fetch_host_capabilities(&target_ip, port, &mesh_secret).await.ok();

        if let Some(ref c) = caps {
            if !c.allow_remote {
                return Err("对方已关闭「允许本机被远程控制」开关".to_string());
            }
        }

        let is_p2p = peers
            .iter()
            .find(|p| p.ipv4 == target_ip)
            .map(|p| p.is_p2p)
            .unwrap_or_else(|| target_ip == "127.0.0.1");

        let sample = NetworkSample {
            is_p2p,
            throughput_mbps: probe.throughput_mbps,
            rtt_ms: probe.rtt_ms,
            packet_loss_pct: 0.0,
        };

        let controller = AdaptiveQualityController::new(sample, now_ms());
        let tier = resolve_tier_for_mode(&quality_mode, &controller);

        let used_virtual_display = force_virtual_display
            || caps
                .as_ref()
                .map(|c| c.used_virtual_display)
                .unwrap_or(false);
        let app_name = if force_virtual_display {
            "Desktop-Virtual".to_string()
        } else {
            caps.as_ref()
                .map(|c| c.recommended_app.clone())
                .unwrap_or_else(|| "Desktop".to_string())
        };

        // Stop any existing stream first
        self.stop_child_only().await;

        let child = spawn_moonlight(&self.moonlight_exe, &target_ip, &app_name, &tier)?;
        info!(
            "Launched Moonlight-Qt -> {} ({}) at {} ({}x{}@{}fps {}kbps, measured {:.1}Mbps {:.1}ms)",
            target_ip,
            app_name,
            tier.label,
            tier.width,
            tier.height,
            tier.fps,
            tier.bitrate_kbps,
            probe.throughput_mbps,
            probe.rtt_ms
        );

        self.active = Some(ActiveStream {
            target_ip: target_ip.clone(),
            target_name: target_name.clone(),
            app_name: app_name.clone(),
            mesh_secret,
            quality_mode,
            current_tier: tier.clone(),
            controller,
            last_probe_mbps: probe.throughput_mbps,
            last_probe_rtt_ms: probe.rtt_ms,
            child,
        });

        Ok(StreamConnectResult {
            target_ip,
            target_name,
            app_name,
            tier,
            measured_mbps: probe.throughput_mbps,
            measured_rtt_ms: probe.rtt_ms,
            is_p2p,
            used_virtual_display,
        })
    }

    pub async fn switch_quality(&mut self, quality_mode: String) -> Result<QualityTier, String> {
        let Some(ref mut active) = self.active else {
            return Err("当前没有进行中的远程控制会话".to_string());
        };
        active.quality_mode = quality_mode.clone();
        let next_tier = resolve_tier_for_mode(&quality_mode, &active.controller);
        active.current_tier = next_tier.clone();

        let _ = active.child.kill().await;
        let _ = active.child.wait().await;

        active.child = spawn_moonlight(
            &self.moonlight_exe,
            &active.target_ip,
            &active.app_name,
            &next_tier,
        )?;
        info!("Switched Moonlight stream quality to {}", next_tier.label);
        Ok(next_tier)
    }

    pub async fn tick_adaptive(&mut self, peers: &[MeshPeerStatus]) {
        let Some(ref mut active) = self.active else {
            return;
        };
        if active.quality_mode != "auto" {
            return;
        }
        let Some(peer) = peers.iter().find(|p| p.ipv4 == active.target_ip) else {
            return;
        };

        let sample = NetworkSample {
            is_p2p: peer.is_p2p,
            throughput_mbps: active.last_probe_mbps,
            rtt_ms: peer.latency_ms.unwrap_or(active.last_probe_rtt_ms),
            packet_loss_pct: peer.loss_rate_pct.unwrap_or(0.0),
        };

        let decision = active.controller.update(sample, now_ms());
        if decision.changed {
            info!(
                "Adaptive quality {:?}: {:?} -> {:?}",
                decision.action, decision.from, decision.to
            );
            active.current_tier = decision.tier.clone();
            let _ = active.child.kill().await;
            let _ = active.child.wait().await;
            match spawn_moonlight(
                &self.moonlight_exe,
                &active.target_ip,
                &active.app_name,
                &decision.tier,
            ) {
                Ok(child) => active.child = child,
                Err(e) => warn!("adaptive moonlight relaunch failed: {e}"),
            }
        }
    }

    pub async fn stop_child_only(&mut self) {
        if let Some(mut stream) = self.active.take() {
            let _ = stream.child.kill().await;
            let _ = stream.child.wait().await;
        }
    }

    pub async fn disconnect(&mut self) {
        if let Some(mut stream) = self.active.take() {
            let _ = stream.child.kill().await;
            let _ = stream.child.wait().await;
            let port = gateway_port();
            let client = reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(2))
                .build();
            if let Ok(c) = client {
                let _ = c
                    .post(format!("http://{}:{}/host/disconnect", stream.target_ip, port))
                    .header("X-FreeDesk-Secret", &stream.mesh_secret)
                    .send()
                    .await;
            }
        }
    }
}

fn resolve_tier_for_mode(mode: &str, ctrl: &AdaptiveQualityController) -> QualityTier {
    match mode {
        "ultra" => QUALITY_TIERS
            .iter()
            .find(|t| t.id == QualityTierId::Ultra)
            .unwrap()
            .to_tier(),
        "high" => QUALITY_TIERS
            .iter()
            .find(|t| t.id == QualityTierId::High)
            .unwrap()
            .to_tier(),
        "balanced" => QUALITY_TIERS
            .iter()
            .find(|t| t.id == QualityTierId::Balanced)
            .unwrap()
            .to_tier(),
        "smooth" => QUALITY_TIERS
            .iter()
            .find(|t| t.id == QualityTierId::Smooth)
            .unwrap()
            .to_tier(),
        _ => ctrl.current_tier().to_tier(),
    }
}

fn spawn_moonlight(
    moonlight_exe: &PathBuf,
    target_ip: &str,
    app_name: &str,
    tier: &QualityTier,
) -> Result<Child, String> {
    let args = build_moonlight_stream_args(target_ip, app_name, tier, false);
    Command::new(moonlight_exe)
        .args(&args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("启动 Moonlight-Qt 失败: {e}"))
}

pub async fn probe_remote_bandwidth(target_ip: &str, port: u16) -> Result<ProbeMetrics, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .map_err(|e| e.to_string())?;

    let mut total_rtt = 0.0;
    for _ in 0..3 {
        let t0 = Instant::now();
        let res = client
            .get(format!("http://{target_ip}:{port}/probe/ping"))
            .send()
            .await
            .map_err(|e| format!("无法连接目标设备探测端口 ({target_ip}:{port}): {e}"))?;
        if !res.status().is_success() {
            return Err(format!("探测心跳失败: HTTP {}", res.status()));
        }
        total_rtt += t0.elapsed().as_secs_f64() * 1000.0;
    }
    let rtt_ms = (total_rtt / 3.0 * 100.0).round() / 100.0;

    let payload = vec![b'a'; 512 * 1024];
    let t0 = Instant::now();
    let res = client
        .post(format!("http://{target_ip}:{port}/probe/burst"))
        .body(payload.clone())
        .send()
        .await
        .map_err(|e| format!("带宽测速失败: {e}"))?;
    let elapsed_sec = t0.elapsed().as_secs_f64().max(0.001);
    let local_mbps = ((payload.len() as f64) * 8.0 / elapsed_sec / 1_000_000.0 * 100.0).round() / 100.0;

    let server_mbps = if let Ok(v) = res.json::<serde_json::Value>().await {
        v.get("throughput_mbps").and_then(|x| x.as_f64())
    } else {
        None
    };

    let throughput_mbps = server_mbps.map(|s| s.min(local_mbps)).unwrap_or(local_mbps);
    Ok(ProbeMetrics {
        rtt_ms,
        throughput_mbps,
    })
}

pub async fn fetch_host_capabilities(
    target_ip: &str,
    port: u16,
    mesh_secret: &str,
) -> Result<HostCapabilities, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(4))
        .build()
        .map_err(|e| e.to_string())?;
    let res = client
        .get(format!("http://{target_ip}:{port}/host/capabilities"))
        .header("X-FreeDesk-Secret", mesh_secret)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !res.status().is_success() {
        return Err(format!("capabilities HTTP {}", res.status()));
    }
    res.json::<HostCapabilities>()
        .await
        .map_err(|e| e.to_string())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
