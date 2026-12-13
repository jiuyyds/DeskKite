use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use freedesk_core::adaptive::{
    AdaptiveQualityController, NetworkSample, QualityTier, QualityTierId, QUALITY_TIERS,
};
use freedesk_core::ipc::{DisplayReport, MeshPeerStatus, StreamConnectResult};
use freedesk_core::pairing::{
    build_moonlight_stream_args, parse_moonlight_app_list, resolve_target_app,
};
use serde::Deserialize;
use tokio::process::{Child, Command};

const DEFAULT_GATEWAY_PORT: u16 = 48190;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn default_external_http_port() -> u16 {
    47989
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)]
pub struct HostCapabilities {
    pub allow_remote: bool,
    pub hostname: String,
    pub sunshine_online: bool,
    #[serde(default = "default_external_http_port")]
    pub sunshine_http_port: u16,
    pub sunshine_https_port: u16,
    pub recommended_app: String,
    pub used_virtual_display: bool,
    pub display: Option<DisplayReport>,
}

#[derive(Debug, Clone)]
pub struct ProbeMetrics {
    pub rtt_ms: f64,
    pub throughput_mbps: f64,
}

pub struct ActiveDesktopStream {
    pub target_ip: String,
    pub moonlight_host: String,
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

pub struct DesktopStreamManager {
    pub moonlight_exe: PathBuf,
    pub active: Option<ActiveDesktopStream>,
}

impl DesktopStreamManager {
    pub fn new() -> Self {
        Self {
            moonlight_exe: discover_moonlight_exe(),
            active: None,
        }
    }

    pub fn moonlight_ready(&self) -> bool {
        self.moonlight_exe.exists()
    }

    pub fn has_active(&self) -> bool {
        self.active.is_some()
    }

    pub fn runtime_overlay(
        &self,
    ) -> (
        bool,
        Option<String>,
        Option<QualityTier>,
        Option<f64>,
        Option<f64>,
    ) {
        let ready = self.moonlight_ready();
        match &self.active {
            Some(a) => (
                ready,
                Some(a.target_name.clone()),
                Some(a.current_tier.clone()),
                Some(a.last_probe_mbps),
                Some(a.last_probe_rtt_ms),
            ),
            None => (ready, None, None, None, None),
        }
    }

    pub async fn connect(
        &mut self,
        target_ip: String,
        target_name: String,
        mesh_secret: String,
        quality_mode: String,
        force_virtual_display: bool,
        local_hostname: &str,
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
        let caps = fetch_host_capabilities(&target_ip, port, &mesh_secret)
            .await
            .map_err(|e| format!("无法获取对方主机状态：{e}"))?;

        if !caps.allow_remote {
            return Err("对方已关闭「允许本机被远程控制」开关".to_string());
        }
        if !caps.sunshine_online {
            return Err(
                "对方 FreeDesk 内置串流内核尚未就绪，请稍等几秒重试或检查对方守护服务"
                    .to_string(),
            );
        }

        let moonlight_host = if caps.sunshine_http_port == 47989 {
            target_ip.clone()
        } else {
            format!("{target_ip}:{}", caps.sunshine_http_port)
        };

        let available_apps = ensure_moonlight_paired(
            &self.moonlight_exe,
            &target_ip,
            &moonlight_host,
            port,
            &mesh_secret,
            local_hostname,
        )
        .await?;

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
        let app_name = resolve_target_app(
            &available_apps,
            used_virtual_display,
            &caps.recommended_app,
        );

        notify_host_session_start(&target_ip, port, &mesh_secret, local_hostname).await;

        self.stop_child_only().await;
        let child = spawn_moonlight(&self.moonlight_exe, &moonlight_host, &app_name, &tier)?;

        self.active = Some(ActiveDesktopStream {
            target_ip: target_ip.clone(),
            moonlight_host,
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
            &active.moonlight_host,
            &active.app_name,
            &next_tier,
        )?;
        Ok(next_tier)
    }

    pub async fn tick_adaptive(&mut self, peers: &[MeshPeerStatus]) -> bool {
        let Some(ref mut active) = self.active else {
            return false;
        };

        // Detect manual close of Moonlight window
        match active.child.try_wait() {
            Ok(Some(_exit)) => {
                let ended = self.active.take().unwrap();
                notify_host_disconnect(&ended.target_ip, gateway_port(), &ended.mesh_secret).await;
                return true;
            }
            Ok(None) => {}
            Err(_) => {}
        }

        if active.quality_mode != "auto" {
            return false;
        }
        let Some(peer) = peers.iter().find(|p| p.ipv4 == active.target_ip) else {
            return false;
        };

        let sample = NetworkSample {
            is_p2p: peer.is_p2p,
            throughput_mbps: active.last_probe_mbps,
            rtt_ms: peer.latency_ms.unwrap_or(active.last_probe_rtt_ms),
            packet_loss_pct: peer.loss_rate_pct.unwrap_or(0.0),
        };

        let decision = active.controller.update(sample, now_ms());
        if decision.changed {
            active.current_tier = decision.tier.clone();
            let _ = active.child.kill().await;
            let _ = active.child.wait().await;
            if let Ok(child) = spawn_moonlight(
                &self.moonlight_exe,
                &active.moonlight_host,
                &active.app_name,
                &decision.tier,
            ) {
                active.child = child;
            }
        }
        false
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
            notify_host_disconnect(&stream.target_ip, gateway_port(), &stream.mesh_secret).await;
        }
    }
}

pub fn discover_moonlight_exe() -> PathBuf {
    if let Ok(custom) = std::env::var("FREEDESK_RUNTIME_DIR") {
        let p = PathBuf::from(custom).join("moonlight").join("Moonlight.exe");
        if p.exists() {
            return p;
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let next_to_exe = dir.join("runtime").join("moonlight").join("Moonlight.exe");
            if next_to_exe.exists() {
                return next_to_exe;
            }
            for ancestor in dir.ancestors() {
                let candidate = ancestor
                    .join("runtime")
                    .join("moonlight")
                    .join("Moonlight.exe");
                if candidate.exists() {
                    return candidate;
                }
            }
        }
    }

    if let Ok(cwd) = std::env::current_dir() {
        for ancestor in cwd.ancestors() {
            let candidate = ancestor
                .join("runtime")
                .join("moonlight")
                .join("Moonlight.exe");
            if candidate.exists() {
                return candidate;
            }
        }
    }

    PathBuf::from("runtime")
        .join("moonlight")
        .join("Moonlight.exe")
}

fn gateway_port() -> u16 {
    std::env::var("FREEDESK_GATEWAY_PORT")
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(DEFAULT_GATEWAY_PORT)
}

fn generate_random_pin() -> String {
    let bytes = uuid::Uuid::new_v4().into_bytes();
    let num = u16::from_le_bytes([bytes[0], bytes[1]]) % 10000;
    format!("{num:04}")
}

fn no_window_command(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

async fn run_moonlight_list(moonlight_exe: &Path, target_ip: &str) -> Result<Vec<String>, String> {
    let fut = no_window_command(moonlight_exe)
        .args(["list", target_ip])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output();

    let output = tokio::time::timeout(Duration::from_secs(10), fut)
        .await
        .map_err(|_| "Moonlight list 超时".to_string())?
        .map_err(|e| format!("启动 Moonlight list 失败：{e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("Moonlight list 退出码 {:?}", output.status.code())
        } else {
            stderr
        });
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let apps = parse_moonlight_app_list(&stdout);
    if apps.is_empty() {
        Err("未获取到可用串流应用".to_string())
    } else {
        Ok(apps)
    }
}

pub async fn ensure_moonlight_paired(
    moonlight_exe: &Path,
    target_ip: &str,
    moonlight_host: &str,
    gateway_port: u16,
    mesh_secret: &str,
    local_hostname: &str,
) -> Result<Vec<String>, String> {
    if let Ok(apps) = run_moonlight_list(moonlight_exe, moonlight_host).await {
        return Ok(apps);
    }

    let pin = generate_random_pin();
    let pair_child = no_window_command(moonlight_exe)
        .args(["pair", moonlight_host, "--pin", &pin])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("启动 Moonlight 自动配对失败：{e}"))?;

    let target_ip_owned = target_ip.to_string();
    let secret_owned = mesh_secret.to_string();
    let client_name = local_hostname.to_string();
    let pin_owned = pin.clone();

    let pin_submit_task = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(600)).await;
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .map_err(|e| e.to_string())?;

        let mut last_err = String::new();
        for attempt in 0..4 {
            let res = client
                .post(format!(
                    "http://{target_ip_owned}:{gateway_port}/host/pair-pin"
                ))
                .header("X-FreeDesk-Secret", &secret_owned)
                .json(&serde_json::json!({
                    "pin": pin_owned,
                    "client_name": client_name,
                }))
                .send()
                .await;

            match res {
                Ok(r) if r.status().is_success() => return Ok(()),
                Ok(r) if r.status().as_u16() == 412 => {
                    return Err(
                        "对方电脑尚未在「设置 -> 被控端配置」中保存 Sunshine/Apollo 管理员账号密码，无法自动完成首次配对"
                            .to_string(),
                    );
                }
                Ok(r) if r.status().as_u16() == 403 => {
                    return Err("安全密钥校验失败，无法向对方提交配对 PIN".to_string());
                }
                Ok(r) => {
                    let status = r.status();
                    let body = r.text().await.unwrap_or_default();
                    last_err = format!("HTTP {status}: {body}");
                }
                Err(e) => {
                    last_err = e.to_string();
                }
            }

            if attempt < 3 {
                tokio::time::sleep(Duration::from_millis(800)).await;
            }
        }

        Err(format!("向对方提交配对 PIN 失败：{last_err}"))
    });

    let pair_output = tokio::time::timeout(Duration::from_secs(20), pair_child.wait_with_output())
        .await
        .map_err(|_| "Moonlight 自动配对超时".to_string())?
        .map_err(|e| format!("等待 Moonlight 配对退出失败：{e}"))?;

    let pin_result = pin_submit_task
        .await
        .map_err(|e| format!("PIN 提交任务异常：{e}"))?;

    if let Err(pin_err) = pin_result {
        return Err(pin_err);
    }

    if !pair_output.status.success() {
        let stderr = String::from_utf8_lossy(&pair_output.stderr)
            .trim()
            .to_string();
        let stdout = String::from_utf8_lossy(&pair_output.stdout)
            .trim()
            .to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        return Err(format!("自动配对失败：{detail}"));
    }

    run_moonlight_list(moonlight_exe, moonlight_host)
        .await
        .map_err(|e| format!("配对已完成但读取对方桌面应用列表失败：{e}"))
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
    moonlight_exe: &Path,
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

async fn notify_host_session_start(
    target_ip: &str,
    port: u16,
    mesh_secret: &str,
    controller_name: &str,
) {
    if let Ok(client) = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
    {
        let _ = client
            .post(format!("http://{target_ip}:{port}/host/session-start"))
            .header("X-FreeDesk-Secret", mesh_secret)
            .json(&serde_json::json!({ "controller_name": controller_name }))
            .send()
            .await;
    }
}

async fn notify_host_disconnect(target_ip: &str, port: u16, mesh_secret: &str) {
    if let Ok(client) = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
    {
        let _ = client
            .post(format!("http://{target_ip}:{port}/host/disconnect"))
            .header("X-FreeDesk-Secret", mesh_secret)
            .send()
            .await;
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
