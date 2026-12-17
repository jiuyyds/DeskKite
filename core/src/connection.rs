use std::collections::HashSet;
use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

use crate::adaptive::{
    select_best_tier_index, NetworkSample, QualityTier, QualityTierId, LAN_ULTRA_TIER,
    QUALITY_TIERS,
};
use crate::lan::{compute_pairing_tag, is_valid_lan_ipv4, LanConsentStatus};
use crate::model::{DisplayReport, MeshPeerStatus, RouteKind, StreamConnectResult};
use serde::{Deserialize, Serialize};

pub const DEFAULT_GATEWAY_PORT: u16 = 48190;
pub const LAN_PROBE_TIMEOUT_MS: u64 = 450;

#[derive(Debug, Clone, Deserialize, Serialize)]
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
    #[serde(default)]
    pub device_id: Option<String>,
    #[serde(default)]
    pub pairing_code_tag: Option<String>,
}

impl HostCapabilities {
    pub fn check_available(&self) -> Result<(), String> {
        if !self.allow_remote {
            return Err("对方已关闭「允许本机被远程控制」开关".to_string());
        }
        if !self.native_stream_online {
            return Err("对方 FreeDesk 桌面采集服务正在初始化，请稍候 2 秒再试".to_string());
        }
        if let Some(other) = self.controlling_other.as_deref() {
            return Err(format!(
                "对方正在远程控制「{other}」，控制他人期间不能被控制"
            ));
        }

        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct ProbeMetrics {
    pub rtt_ms: f64,
    pub throughput_mbps: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceSpeedProbeResult {
    pub target_ip: String,
    pub route: RouteKind,
    pub is_p2p: bool,
    pub rtt_ms: f64,
    pub throughput_mbps: f64,
    pub recommended_tier: QualityTier,
}

#[derive(Debug, Clone, Default)]
pub struct ConnectCandidates {
    pub lan_ips: Vec<String>,
    pub virtual_ip: Option<String>,
    pub expected_device_id: Option<String>,
    pub expected_pairing_code: Option<String>,
    pub gateway_port: Option<u16>,
}

pub fn gateway_port() -> u16 {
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
    prepare_native_stream_with_candidates(
        ConnectCandidates {
            lan_ips: Vec::new(),
            virtual_ip: Some(target_ip),
            expected_device_id: None,
            expected_pairing_code: None,
            gateway_port: None,
        },
        target_name,
        mesh_secret,
        quality_mode,
        force_virtual_display,
        peers,
    )
    .await
}

fn filter_lan_candidates(raw: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for s in raw {
        let trimmed = s.trim();
        let Ok(ip) = trimmed.parse::<Ipv4Addr>() else {
            continue;
        };
        if !(is_valid_lan_ipv4(ip) || ip.is_loopback()) {
            continue;
        }
        let norm = ip.to_string();
        if seen.insert(norm.clone()) {
            out.push(norm);
        }
    }
    out
}

enum LanProbeOutcome {
    Verified {
        ip: String,
        rtt_ms: f64,
        caps: HostCapabilities,
    },
    RejectedHost(String),
    Unreachable,
}

async fn probe_single_lan_candidate(
    ip: String,
    port: u16,
    mesh_secret: String,
    expected_device_id: Option<String>,
    expected_pairing_tag: Option<String>,
) -> LanProbeOutcome {
    let timeout = Duration::from_millis(LAN_PROBE_TIMEOUT_MS);
    let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .build()
    else {
        return LanProbeOutcome::Unreachable;
    };

    let t0 = Instant::now();
    let Ok(ping_res) = client
        .get(format!("http://{ip}:{port}/probe/ping"))
        .send()
        .await
    else {
        return LanProbeOutcome::Unreachable;
    };
    // A private IP may be reused by an unrelated HTTP service on this subnet.
    // Require the gateway ping format before sending any credentials.
    #[derive(Deserialize)]
    struct Ping {
        ok: bool,
    }
    if !ping_res.status().is_success()
        || !matches!(ping_res.json::<Ping>().await, Ok(Ping { ok: true }))
    {
        return LanProbeOutcome::Unreachable;
    }
    let rtt_ms = (t0.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0;

    let Ok(caps_res) = client
        .get(format!("http://{ip}:{port}/host/capabilities"))
        .header("X-FreeDesk-Secret", &mesh_secret)
        .send()
        .await
    else {
        return LanProbeOutcome::Unreachable;
    };
    if !caps_res.status().is_success() {
        return LanProbeOutcome::Unreachable;
    }
    let Ok(caps) = caps_res.json::<HostCapabilities>().await else {
        return LanProbeOutcome::Unreachable;
    };

    if expected_device_id
        .as_deref()
        .is_some_and(|id| !id.is_empty() && caps.device_id.as_deref() != Some(id))
        || expected_pairing_tag
            .as_deref()
            .is_some_and(|tag| caps.pairing_code_tag.as_deref() != Some(tag))
        || caps.stream_port == 0
    {
        return LanProbeOutcome::Unreachable;
    }

    if let Err(reason) = caps.check_available() {
        return LanProbeOutcome::RejectedHost(reason);
    }

    LanProbeOutcome::Verified { ip, rtt_ms, caps }
}

async fn join_all_futures<T>(
    futs: &mut [std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send>>],
) -> Vec<T> {
    let mut results: Vec<Option<T>> = (0..futs.len()).map(|_| None).collect();
    std::future::poll_fn(|cx| {
        let mut all_done = true;
        for (idx, fut) in futs.iter_mut().enumerate() {
            if results[idx].is_none() {
                match fut.as_mut().poll(cx) {
                    std::task::Poll::Ready(val) => results[idx] = Some(val),
                    std::task::Poll::Pending => all_done = false,
                }
            }
        }
        if all_done {
            std::task::Poll::Ready(())
        } else {
            std::task::Poll::Pending
        }
    })
    .await;
    results
        .into_iter()
        .map(|r| r.expect("all futures completed"))
        .collect()
}

/// Try physical LAN only. A missing route lets the caller use its own mesh
/// transport (Apple forwards via loopback). An explicit refusal is final.
pub async fn prepare_lan_stream(
    candidates: &ConnectCandidates,
    target_name: &str,
    mesh_secret: &str,
    quality_mode: &str,
    force_virtual_display: bool,
) -> Result<Option<StreamConnectResult>, String> {
    let port = candidates.gateway_port.unwrap_or_else(gateway_port);
    let lan_list = filter_lan_candidates(&candidates.lan_ips);
    let expected_pairing_tag = candidates
        .expected_pairing_code
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(compute_pairing_tag);

    if !lan_list.is_empty() {
        let mut futs: Vec<
            std::pin::Pin<Box<dyn std::future::Future<Output = LanProbeOutcome> + Send>>,
        > = lan_list
            .into_iter()
            .map(|ip| {
                let secret = mesh_secret.to_owned();
                let exp_dev = candidates.expected_device_id.clone();
                let exp_tag = expected_pairing_tag.clone();
                Box::pin(probe_single_lan_candidate(
                    ip, port, secret, exp_dev, exp_tag,
                ))
                    as std::pin::Pin<Box<dyn std::future::Future<Output = LanProbeOutcome> + Send>>
            })
            .collect();

        let outcomes = join_all_futures(&mut futs).await;

        let mut best: Option<(String, f64, HostCapabilities)> = None;
        let mut host_rejected: Option<String> = None;

        for outcome in outcomes {
            match outcome {
                LanProbeOutcome::Verified { ip, rtt_ms, caps } => {
                    let replace = best
                        .as_ref()
                        .map(|(_, best_rtt, _)| rtt_ms < *best_rtt)
                        .unwrap_or(true);
                    if replace {
                        best = Some((ip, rtt_ms, caps));
                    }
                }
                LanProbeOutcome::RejectedHost(reason) => {
                    if host_rejected.is_none() {
                        host_rejected = Some(reason);
                    }
                }
                LanProbeOutcome::Unreachable => {}
            }
        }

        if let Some((chosen_ip, _ping_rtt, caps)) = best {
            let Ok(probe) =
                probe_remote_bandwidth_with_size(&chosen_ip, port, 2 * 1024 * 1024).await
            else {
                return Ok(None);
            };
            let sample = NetworkSample {
                is_p2p: true,
                throughput_mbps: probe.throughput_mbps,
                rtt_ms: probe.rtt_ms,
                packet_loss_pct: 0.0,
            };
            let tier = select_tier_for_route(quality_mode, sample, RouteKind::Lan);
            let used_virtual_display = force_virtual_display || caps.used_virtual_display;
            return Ok(Some(StreamConnectResult {
                target_ip: chosen_ip,
                stream_port: caps.stream_port,
                mesh_secret: mesh_secret.to_owned(),
                target_name: target_name.to_owned(),
                app_name: if used_virtual_display {
                    "Desktop-Virtual".to_string()
                } else {
                    caps.recommended_app
                },
                tier,
                measured_mbps: probe.throughput_mbps,
                measured_rtt_ms: probe.rtt_ms,
                is_p2p: true,
                route: RouteKind::Lan,
                used_virtual_display,
            }));
        }

        if let Some(reason) = host_rejected {
            return Err(reason);
        }
    }

    Ok(None)
}

pub async fn prepare_native_stream_with_candidates(
    candidates: ConnectCandidates,
    target_name: String,
    mesh_secret: String,
    quality_mode: String,
    force_virtual_display: bool,
    peers: &[MeshPeerStatus],
) -> Result<StreamConnectResult, String> {
    if let Some(plan) = prepare_lan_stream(
        &candidates,
        &target_name,
        &mesh_secret,
        &quality_mode,
        force_virtual_display,
    )
    .await?
    {
        return Ok(plan);
    }
    let port = candidates.gateway_port.unwrap_or_else(gateway_port);
    let target_ip = candidates
        .virtual_ip
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "局域网直连探测不可达，且未获取到目标虚拟局域网地址".to_string())?;

    let is_p2p = peers
        .iter()
        .find(|p| p.ipv4 == target_ip)
        .map(|p| p.is_p2p)
        .unwrap_or_else(|| target_ip == "127.0.0.1");

    let probe_bytes = if is_p2p {
        2 * 1024 * 1024
    } else {
        512 * 1024
    };
    let probe = probe_remote_bandwidth_with_size(&target_ip, port, probe_bytes).await?;
    let caps = fetch_host_capabilities(&target_ip, port, &mesh_secret)
        .await
        .map_err(|e| format!("无法获取对方主机状态：{e}"))?;

    caps.check_available()?;

    let sample = NetworkSample {
        is_p2p,
        throughput_mbps: probe.throughput_mbps,
        rtt_ms: probe.rtt_ms,
        packet_loss_pct: 0.0,
    };

    let route = if is_p2p {
        RouteKind::P2p
    } else {
        RouteKind::Relay
    };
    let tier = select_tier_for_route(&quality_mode, sample, route);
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
        route,
        used_virtual_display,
    })
}

pub fn select_fast_connect_tier(mode: &str, route: RouteKind) -> QualityTier {
    match mode {
        "lan" => LAN_ULTRA_TIER.to_tier(),
        "ultra" | "high" | "balanced" | "smooth" => {
            let id = match mode {
                "ultra" => QualityTierId::Ultra,
                "high" => QualityTierId::High,
                "balanced" => QualityTierId::Balanced,
                _ => QualityTierId::Smooth,
            };
            QUALITY_TIERS
                .iter()
                .find(|tier| tier.id == id)
                .expect("all manual tiers are defined")
                .to_tier()
        }
        _ => match route {
            // Fast-connect always starts at remote host's native highest resolution @ 60fps.
            // If network is congested in auto mode, live ABR automatically steps down bitrate/resolution.
            RouteKind::Lan => LAN_ULTRA_TIER.to_tier(),
            RouteKind::P2p => QUALITY_TIERS[0].to_tier(), // Ultra: native @ 60fps, 16 Mbps
            RouteKind::Relay => QUALITY_TIERS[1].to_tier(), // High: native @ 60fps, 6 Mbps
        },
    }
}

/// Fast-path physical LAN connection without running a multi-megabyte bandwidth burst.
pub async fn prepare_lan_stream_fast(
    candidates: &ConnectCandidates,
    target_name: &str,
    mesh_secret: &str,
    quality_mode: &str,
    force_virtual_display: bool,
) -> Result<Option<StreamConnectResult>, String> {
    let port = candidates.gateway_port.unwrap_or_else(gateway_port);
    let lan_list = filter_lan_candidates(&candidates.lan_ips);
    let expected_pairing_tag = candidates
        .expected_pairing_code
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(compute_pairing_tag);

    if !lan_list.is_empty() {
        let mut futs: Vec<
            std::pin::Pin<Box<dyn std::future::Future<Output = LanProbeOutcome> + Send>>,
        > = lan_list
            .into_iter()
            .map(|ip| {
                let secret = mesh_secret.to_owned();
                let exp_dev = candidates.expected_device_id.clone();
                let exp_tag = expected_pairing_tag.clone();
                Box::pin(probe_single_lan_candidate(
                    ip, port, secret, exp_dev, exp_tag,
                ))
                    as std::pin::Pin<Box<dyn std::future::Future<Output = LanProbeOutcome> + Send>>
            })
            .collect();

        let outcomes = join_all_futures(&mut futs).await;

        let mut best: Option<(String, f64, HostCapabilities)> = None;
        let mut host_rejected: Option<String> = None;

        for outcome in outcomes {
            match outcome {
                LanProbeOutcome::Verified { ip, rtt_ms, caps } => {
                    let replace = best
                        .as_ref()
                        .map(|(_, best_rtt, _)| rtt_ms < *best_rtt)
                        .unwrap_or(true);
                    if replace {
                        best = Some((ip, rtt_ms, caps));
                    }
                }
                LanProbeOutcome::RejectedHost(reason) => {
                    if host_rejected.is_none() {
                        host_rejected = Some(reason);
                    }
                }
                LanProbeOutcome::Unreachable => {}
            }
        }

        if let Some((chosen_ip, ping_rtt, caps)) = best {
            let tier = select_fast_connect_tier(quality_mode, RouteKind::Lan);
            let used_virtual_display = force_virtual_display || caps.used_virtual_display;
            return Ok(Some(StreamConnectResult {
                target_ip: chosen_ip,
                stream_port: caps.stream_port,
                mesh_secret: mesh_secret.to_owned(),
                target_name: target_name.to_owned(),
                app_name: if used_virtual_display {
                    "Desktop-Virtual".to_string()
                } else {
                    caps.recommended_app
                },
                tier,
                measured_mbps: 0.0,
                measured_rtt_ms: ping_rtt,
                is_p2p: true,
                route: RouteKind::Lan,
                used_virtual_display,
            }));
        }

        if let Some(reason) = host_rejected {
            return Err(reason);
        }
    }

    Ok(None)
}

/// Fast-path stream preparation: skips pre-connect bandwidth bursts and starts immediately
/// at the remote host's native highest resolution @ 60fps (letting live ABR adapt if weak).
pub async fn prepare_native_stream_fast_with_candidates(
    candidates: ConnectCandidates,
    target_name: String,
    mesh_secret: String,
    quality_mode: String,
    force_virtual_display: bool,
    peers: &[MeshPeerStatus],
) -> Result<StreamConnectResult, String> {
    if let Some(plan) = prepare_lan_stream_fast(
        &candidates,
        &target_name,
        &mesh_secret,
        &quality_mode,
        force_virtual_display,
    )
    .await?
    {
        return Ok(plan);
    }

    let port = candidates.gateway_port.unwrap_or_else(gateway_port);
    let target_ip = candidates
        .virtual_ip
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "局域网直连探测不可达，且未获取到目标虚拟局域网地址".to_string())?;

    let t0 = Instant::now();
    let caps = fetch_host_capabilities(&target_ip, port, &mesh_secret)
        .await
        .map_err(|e| format!("无法获取对方主机状态：{e}"))?;
    let rtt_ms = (t0.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0;

    caps.check_available()?;

    let peer_status = peers.iter().find(|p| p.ipv4 == target_ip);
    let is_p2p = peer_status
        .map(|p| p.is_p2p)
        .unwrap_or_else(|| target_ip == "127.0.0.1");
    let measured_rtt_ms = peer_status.and_then(|p| p.latency_ms).unwrap_or(rtt_ms);

    let route = if is_p2p {
        RouteKind::P2p
    } else {
        RouteKind::Relay
    };
    let tier = select_fast_connect_tier(&quality_mode, route);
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
        measured_mbps: 0.0,
        measured_rtt_ms,
        is_p2p,
        route,
        used_virtual_display,
    })
}

/// On-demand manual speed test triggered by the user from the device card.
pub async fn probe_device_speed_with_candidates(
    candidates: ConnectCandidates,
    mesh_secret: String,
    peers: &[MeshPeerStatus],
) -> Result<DeviceSpeedProbeResult, String> {
    let port = candidates.gateway_port.unwrap_or_else(gateway_port);
    if let Some(plan) = prepare_lan_stream(&candidates, "Probe", &mesh_secret, "auto", false).await?
    {
        return Ok(DeviceSpeedProbeResult {
            target_ip: plan.target_ip,
            route: RouteKind::Lan,
            is_p2p: true,
            rtt_ms: plan.measured_rtt_ms,
            throughput_mbps: plan.measured_mbps,
            recommended_tier: plan.tier,
        });
    }

    let target_ip = candidates
        .virtual_ip
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "局域网直连不可达，且未获取到目标虚拟局域网地址".to_string())?;

    let is_p2p = peers
        .iter()
        .find(|p| p.ipv4 == target_ip)
        .map(|p| p.is_p2p)
        .unwrap_or_else(|| target_ip == "127.0.0.1");

    let probe_bytes = if is_p2p {
        2 * 1024 * 1024
    } else {
        512 * 1024
    };
    let probe = probe_remote_bandwidth_with_size(&target_ip, port, probe_bytes).await?;
    let route = if is_p2p {
        RouteKind::P2p
    } else {
        RouteKind::Relay
    };
    let sample = NetworkSample {
        is_p2p,
        throughput_mbps: probe.throughput_mbps,
        rtt_ms: probe.rtt_ms,
        packet_loss_pct: 0.0,
    };
    let recommended_tier = select_tier_for_route("auto", sample, route);

    Ok(DeviceSpeedProbeResult {
        target_ip,
        route,
        is_p2p,
        rtt_ms: probe.rtt_ms,
        throughput_mbps: probe.throughput_mbps,
        recommended_tier,
    })
}

pub fn select_tier(mode: &str, sample: NetworkSample) -> QualityTier {
    select_tier_for_route(mode, sample, RouteKind::P2p)
}

pub fn select_tier_for_route(mode: &str, sample: NetworkSample, route: RouteKind) -> QualityTier {
    if mode == "lan" {
        return LAN_ULTRA_TIER.to_tier();
    }
    let id = match mode {
        "ultra" => QualityTierId::Ultra,
        "high" => QualityTierId::High,
        "balanced" => QualityTierId::Balanced,
        "smooth" => QualityTierId::Smooth,
        _ => {
            if route == RouteKind::Lan
                && sample.throughput_mbps >= LAN_ULTRA_TIER.min_throughput_mbps
                && sample.rtt_ms <= LAN_ULTRA_TIER.max_rtt_ms
            {
                return LAN_ULTRA_TIER.to_tier();
            }
            return QUALITY_TIERS[select_best_tier_index(sample)].to_tier();
        }
    };
    QUALITY_TIERS
        .iter()
        .find(|tier| tier.id == id)
        .expect("all manual tiers are defined")
        .to_tier()
}

pub async fn probe_remote_bandwidth(target_ip: &str, port: u16) -> Result<ProbeMetrics, String> {
    probe_remote_bandwidth_with_size(target_ip, port, 2 * 1024 * 1024).await
}

pub async fn probe_remote_bandwidth_with_size(
    target_ip: &str,
    port: u16,
    burst_bytes: usize,
) -> Result<ProbeMetrics, String> {
    let (client, rtt_ms) = probe_latency(target_ip, port).await?;
    let throughput_mbps = probe_throughput(&client, target_ip, port, burst_bytes).await?;
    Ok(ProbeMetrics {
        rtt_ms,
        throughput_mbps,
    })
}

/// On a forwarded mesh route, a failed upload only limits the initial auto
/// quality. The gateway must still answer pings and authenticate the viewer.
pub async fn probe_mesh_bandwidth(
    target_ip: &str,
    port: u16,
    direct: bool,
) -> Result<ProbeMetrics, String> {
    let (client, rtt_ms) = probe_latency(target_ip, port).await?;
    let burst_bytes = if direct { 1024 * 1024 } else { 256 * 1024 };
    let throughput_mbps = probe_throughput(&client, target_ip, port, burst_bytes)
        .await
        .unwrap_or(0.0);
    Ok(ProbeMetrics {
        rtt_ms,
        throughput_mbps,
    })
}

async fn probe_latency(target_ip: &str, port: u16) -> Result<(reqwest::Client, f64), String> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|e| e.to_string())?;

    let mut rtts = Vec::with_capacity(3);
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
        // Drain body so reqwest can reuse the keep-alive connection.
        let _ = res.bytes().await;
        rtts.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    rtts.sort_by(|a, b| a.total_cmp(b));
    let median = rtts[rtts.len() / 2];
    let rtt_ms = (median * 100.0).round() / 100.0;
    Ok((client, rtt_ms))
}

async fn probe_download_throughput(
    client: &reqwest::Client,
    target_ip: &str,
    port: u16,
    bytes: usize,
) -> Option<f64> {
    let mut res = client
        .get(format!(
            "http://{target_ip}:{port}/probe/download?bytes={bytes}"
        ))
        .send()
        .await
        .ok()?;
    if !res.status().is_success() {
        return None;
    }

    let body_t0 = Instant::now();
    let mut total_received = 0usize;
    let warmup_target = if bytes >= 512 * 1024 {
        128 * 1024
    } else {
        0
    };
    let mut steady_t0: Option<Instant> = None;
    let mut steady_bytes = 0usize;

    while let Ok(Some(chunk)) = res.chunk().await {
        let n = chunk.len();
        total_received += n;
        if let Some(_) = steady_t0 {
            steady_bytes += n;
        } else if warmup_target > 0 && total_received >= warmup_target {
            steady_t0 = Some(Instant::now());
        }
    }

    if total_received < bytes / 2 {
        return None;
    }

    let total_elapsed = body_t0.elapsed().as_secs_f64().max(0.001);
    let total_mbps = (total_received as f64 * 8.0 / total_elapsed / 1_000_000.0 * 100.0).round() / 100.0;

    let steady_mbps = steady_t0.and_then(|t0| {
        let dt = t0.elapsed().as_secs_f64();
        if dt >= 0.02 && steady_bytes >= 256 * 1024 {
            Some((steady_bytes as f64 * 8.0 / dt / 1_000_000.0 * 100.0).round() / 100.0)
        } else {
            None
        }
    });

    Some(match steady_mbps {
        Some(s) => s.max(total_mbps).min((total_mbps * 3.0).max(500.0)),
        None => total_mbps,
    })
}

async fn probe_throughput(
    client: &reqwest::Client,
    target_ip: &str,
    port: u16,
    burst_bytes: usize,
) -> Result<f64, String> {
    let bytes = burst_bytes.clamp(256 * 1024, 3 * 1024 * 1024);

    // Prefer host -> controller download probe because video streams flow from host to viewer.
    // Falls back to legacy POST /probe/burst when talking to older hosts.
    if let Some(dl_mbps) = probe_download_throughput(client, target_ip, port, bytes).await {
        if dl_mbps > 0.0 {
            return Ok(dl_mbps);
        }
    }

    let payload = vec![b'a'; bytes];
    let t0 = Instant::now();
    let res = client
        .post(format!("http://{target_ip}:{port}/probe/burst"))
        .body(payload)
        .send()
        .await
        .map_err(|e| format!("带宽测速失败: {e}"))?;
    if !res.status().is_success() {
        return Err(format!("带宽测速失败: HTTP {}", res.status()));
    }
    let elapsed_sec = t0.elapsed().as_secs_f64().max(0.001);
    let local_mbps = (bytes as f64 * 8.0 / elapsed_sec / 1_000_000.0 * 100.0).round() / 100.0;

    let server_mbps = if let Ok(v) = res.json::<serde_json::Value>().await {
        v.get("throughput_mbps").and_then(|x| x.as_f64())
    } else {
        None
    };

    // Server-side receive timing excludes TCP handshake latency; trust it when valid while
    // guarding against implausible outliers when a short local burst finishes in sub-millisecond time.
    let throughput_mbps = match server_mbps {
        Some(s) if s > 0.0 => s.max(local_mbps).min((local_mbps * 4.0).max(500.0)),
        _ => local_mbps,
    };
    Ok(throughput_mbps)
}

pub async fn fetch_host_capabilities(
    target_ip: &str,
    port: u16,
    mesh_secret: &str,
) -> Result<HostCapabilities, String> {
    fetch_host_capabilities_with_timeout(target_ip, port, mesh_secret, Duration::from_secs(4)).await
}

pub async fn fetch_host_capabilities_with_timeout(
    target_ip: &str,
    port: u16,
    mesh_secret: &str,
    timeout: Duration,
) -> Result<HostCapabilities, String> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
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

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LanRequestSubmitResult {
    pub request_id: String,
    pub expires_in_ms: u64,
}

pub async fn request_lan_control(
    target_ip: &str,
    port: u16,
    controller_name: &str,
    controller_device_id: Option<&str>,
) -> Result<LanRequestSubmitResult, String> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(4))
        .build()
        .map_err(|e| e.to_string())?;
    let res = client
        .post(format!("http://{target_ip}:{port}/lan/request"))
        .json(&serde_json::json!({
            "controller_name": controller_name,
            "controller_device_id": controller_device_id,
        }))
        .send()
        .await
        .map_err(|e| format!("无法连接目标局域网设备 ({target_ip}:{port}): {e}"))?;
    let status = res.status();
    let val: serde_json::Value = res.json().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        let msg = val
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("局域网控制请求被拒绝");
        return Err(msg.to_string());
    }
    serde_json::from_value(val).map_err(|e| e.to_string())
}

pub async fn poll_lan_control(
    target_ip: &str,
    port: u16,
    request_id: &str,
) -> Result<LanConsentStatus, String> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(4))
        .build()
        .map_err(|e| e.to_string())?;
    let res = client
        .post(format!("http://{target_ip}:{port}/lan/request/status"))
        .json(&serde_json::json!({ "request_id": request_id }))
        .send()
        .await
        .map_err(|e| format!("查询审批状态失败: {e}"))?;
    let status = res.status();
    let val: serde_json::Value = res.json().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        let msg = val
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("审批查询失败");
        return Err(msg.to_string());
    }
    serde_json::from_value(val).map_err(|e| e.to_string())
}

pub async fn cancel_lan_control(
    target_ip: &str,
    port: u16,
    request_id: &str,
) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(3))
        .build()
        .map_err(|e| e.to_string())?;
    let _ = client
        .post(format!("http://{target_ip}:{port}/lan/request/cancel"))
        .json(&serde_json::json!({ "request_id": request_id }))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    async fn spawn_mock_gateway(
        device_id: &'static str,
        secret: &'static str,
        allow_remote: bool,
        pairing_code_tag: Option<String>,
    ) -> u16 {
        spawn_gateway_with_burst(device_id, secret, allow_remote, pairing_code_tag, true).await
    }

    async fn spawn_gateway_with_burst(
        device_id: &'static str,
        secret: &'static str,
        allow_remote: bool,
        pairing_code_tag: Option<String>,
        burst_ok: bool,
    ) -> u16 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let pairing_tag_clone = pairing_code_tag.clone();
                tokio::spawn(async move {
                    let mut reader = BufReader::new(&mut socket);
                    let mut req_line = String::new();
                    if reader.read_line(&mut req_line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    let mut content_len = 0usize;
                    let mut got_secret = String::new();
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).await.unwrap_or(0) == 0 || line == "\r\n" {
                            break;
                        }
                        if let Some((k, v)) = line.split_once(':') {
                            if k.eq_ignore_ascii_case("content-length") {
                                content_len = v.trim().parse().unwrap_or(0);
                            } else if k.eq_ignore_ascii_case("x-freedesk-secret") {
                                got_secret = v.trim().to_string();
                            }
                        }
                    }
                    if content_len > 0 {
                        let mut body = vec![0u8; content_len];
                        let _ = reader.read_exact(&mut body).await;
                    }

                    let body = if req_line.starts_with("GET /probe/ping ") {
                        r#"{"ok":true}"#.to_string()
                    } else if req_line.starts_with("POST /probe/burst ") {
                        if !burst_ok {
                            let _ = socket
                                .write_all(b"HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\n\r\n")
                                .await;
                            return;
                        }
                        r#"{"ok":true,"throughput_mbps":500.0}"#.to_string()
                    } else if req_line.starts_with("GET /host/capabilities ") {
                        if got_secret != secret {
                            let resp = "HTTP/1.1 403 Forbidden\r\nContent-Length: 2\r\n\r\n{}";
                            let _ = socket.write_all(resp.as_bytes()).await;
                            return;
                        }
                        serde_json::json!({
                            "allow_remote": allow_remote,
                            "hostname": "MOCK-PC",
                            "native_stream_online": true,
                            "stream_port": 48191,
                            "encoder_hint": "NVENC",
                            "recommended_app": "Desktop",
                            "used_virtual_display": false,
                            "display": null,
                            "controlling_other": null,
                            "device_id": device_id,
                            "pairing_code_tag": pairing_tag_clone
                        })
                        .to_string()
                    } else {
                        "{}".to_string()
                    };

                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                });
            }
        });
        port
    }

    #[tokio::test]
    async fn failed_bandwidth_test_leaves_mesh_fallback_available() {
        let port = spawn_gateway_with_burst("pc", "key", true, None, false).await;
        let candidates = ConnectCandidates {
            lan_ips: vec!["127.0.0.1".into()],
            expected_device_id: Some("pc".into()),
            gateway_port: Some(port),
            ..Default::default()
        };
        let lan = prepare_lan_stream(&candidates, "PC", "key", "auto", false).await;
        assert!(matches!(lan, Ok(None)));
    }

    #[tokio::test]
    async fn lan_probe_succeeds_without_virtual_ip_and_selects_lan_tier() {
        let port = spawn_mock_gateway("dev-host-1", "secret-1", true, None).await;
        let res = prepare_native_stream_with_candidates(
            ConnectCandidates {
                lan_ips: vec!["127.0.0.1".into()],
                virtual_ip: None,
                expected_device_id: Some("dev-host-1".into()),
                expected_pairing_code: None,
                gateway_port: Some(port),
            },
            "Host".into(),
            "secret-1".into(),
            "auto".into(),
            false,
            &[],
        )
        .await
        .unwrap();

        assert_eq!(res.route, RouteKind::Lan);
        assert_eq!(res.target_ip, "127.0.0.1");
        assert!(res.is_p2p);
        assert_eq!(res.tier.id, QualityTierId::Lan);
        assert_eq!(res.tier.bitrate_kbps, 35_000);
    }

    #[tokio::test]
    async fn lan_probe_rejects_mismatched_device_id_and_falls_back() {
        let port = spawn_mock_gateway("other-device", "secret-1", true, None).await;
        let err = prepare_native_stream_with_candidates(
            ConnectCandidates {
                lan_ips: vec!["127.0.0.1".into()],
                virtual_ip: None,
                expected_device_id: Some("expected-device".into()),
                expected_pairing_code: None,
                gateway_port: Some(port),
            },
            "Host".into(),
            "secret-1".into(),
            "auto".into(),
            false,
            &[],
        )
        .await
        .unwrap_err();
        assert!(err.contains("局域网直连探测不可达"));
    }

    #[tokio::test]
    async fn lan_probe_surfaces_disabled_host_error_without_falling_back() {
        let port = spawn_mock_gateway("dev-host-1", "secret-1", false, None).await;
        let err = prepare_native_stream_with_candidates(
            ConnectCandidates {
                lan_ips: vec!["127.0.0.1".into()],
                virtual_ip: Some("10.144.0.99".into()),
                expected_device_id: Some("dev-host-1".into()),
                expected_pairing_code: None,
                gateway_port: Some(port),
            },
            "Host".into(),
            "secret-1".into(),
            "auto".into(),
            false,
            &[],
        )
        .await
        .unwrap_err();
        assert!(err.contains("允许本机被远程控制"));
    }

    #[tokio::test]
    async fn lan_probe_requires_the_expected_identity_even_if_host_omits_it() {
        let port = spawn_mock_gateway("", "secret", true, None).await;
        for (device, code) in [(Some("pc".into()), None), (None, Some("ABC234".into()))] {
            let result = prepare_native_stream_with_candidates(
                ConnectCandidates {
                    lan_ips: vec!["127.0.0.1".into()],
                    expected_device_id: device,
                    expected_pairing_code: code,
                    gateway_port: Some(port),
                    ..Default::default()
                },
                "PC".into(),
                "secret".into(),
                "auto".into(),
                false,
                &[],
            )
            .await;
            assert!(result.is_err(), "unidentified LAN host selected");
        }
    }

    #[tokio::test]
    async fn lan_probe_verifies_pairing_code_tag() {
        let port = spawn_mock_gateway(
            "guest-host",
            "tmp-secret",
            true,
            Some(compute_pairing_tag("K7M9PQ")),
        )
        .await;

        let ok = prepare_native_stream_with_candidates(
            ConnectCandidates {
                lan_ips: vec!["127.0.0.1".into()],
                virtual_ip: None,
                expected_device_id: None,
                expected_pairing_code: Some("k7m9-pq".into()),
                gateway_port: Some(port),
            },
            "Guest Host".into(),
            "tmp-secret".into(),
            "auto".into(),
            false,
            &[],
        )
        .await
        .unwrap();
        assert_eq!(ok.route, RouteKind::Lan);

        let mismatched = prepare_native_stream_with_candidates(
            ConnectCandidates {
                lan_ips: vec!["127.0.0.1".into()],
                virtual_ip: None,
                expected_device_id: None,
                expected_pairing_code: Some("XXXXXX".into()),
                gateway_port: Some(port),
            },
            "Guest Host".into(),
            "tmp-secret".into(),
            "auto".into(),
            false,
            &[],
        )
        .await
        .unwrap_err();
        assert!(mismatched.contains("局域网直连探测不可达"));
    }
}
