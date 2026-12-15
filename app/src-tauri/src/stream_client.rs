use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use freedesk_core::adaptive::{
    AdaptiveQualityController, NetworkSample, QualityTier, QualityTierId, QUALITY_TIERS,
};
use freedesk_core::ipc::{DisplayReport, MeshPeerStatus, StreamConnectResult};
use serde::Deserialize;

const DEFAULT_GATEWAY_PORT: u16 = 48190;

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)]
pub struct HostCapabilities {
    pub allow_remote: bool,
    pub hostname: String,
    pub native_stream_online: bool,
    pub stream_port: u16,
    pub encoder_hint: Option<String>,
    pub recommended_app: String,
    pub used_virtual_display: bool,
    pub display: Option<DisplayReport>,
    #[serde(default)]
    pub controlling_other: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ProbeMetrics {
    pub rtt_ms: f64,
    pub throughput_mbps: f64,
}

fn gateway_port() -> u16 {
    std::env::var("FREEDESK_GATEWAY_PORT")
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(DEFAULT_GATEWAY_PORT)
}

pub async fn prepare_native_stream(
    target_ip: String,
    target_name: String,
    mesh_secret: String,
    quality_mode: String,
    force_virtual_display: bool,
    peers: &[MeshPeerStatus],
) -> Result<StreamConnectResult, String> {
    let port = gateway_port();
    let probe = probe_remote_bandwidth(&target_ip, port).await?;
    let caps = fetch_host_capabilities(&target_ip, port, &mesh_secret)
        .await
        .map_err(|e| format!("无法获取对方主机状态：{e}"))?;

    if !caps.allow_remote {
        return Err("对方已关闭「允许本机被远程控制」开关".to_string());
    }
    if !caps.native_stream_online {
        return Err("对方 FreeDesk 桌面采集服务正在初始化，请稍候 2 秒再试".to_string());
    }
    if let Some(other) = caps.controlling_other.as_deref() {
        return Err(format!(
            "对方正在远程控制「{other}」，控制他人期间不能被控制"
        ));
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
    let used_virtual_display = force_virtual_display || caps.used_virtual_display;

    Ok(StreamConnectResult {
        target_ip,
        stream_port: caps.stream_port,
        mesh_secret,
        target_name,
        app_name: if used_virtual_display {
            "Desktop-Virtual".to_string()
        } else {
            caps.recommended_app
        },
        tier,
        measured_mbps: probe.throughput_mbps,
        measured_rtt_ms: probe.rtt_ms,
        is_p2p,
        used_virtual_display,
    })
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

pub async fn probe_remote_bandwidth(target_ip: &str, port: u16) -> Result<ProbeMetrics, String> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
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
    let local_mbps =
        ((payload.len() as f64) * 8.0 / elapsed_sec / 1_000_000.0 * 100.0).round() / 100.0;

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
        .no_proxy()
        .timeout(Duration::from_secs(4))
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
