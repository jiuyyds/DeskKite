import { useEffect, useState } from "react";
import {
  Activity,
  Laptop,
  Monitor,
  Play,
  RefreshCw,
  ShieldAlert,
  Trash2,
  Wifi,
} from "lucide-react";
import { api } from "../tauriApi";
import type {
  DaemonStatus,
  DeviceRecord,
  DisplayReport,
  QualityMode,
  RuntimeStatus,
} from "../types";

interface DashboardViewProps {
  status: DaemonStatus;
  devices: DeviceRecord[];
  display: DisplayReport | null;
  daemonConnected: boolean;
  onRefresh: () => Promise<void>;
  onStatusChange: (next: DaemonStatus) => void;
}

function formatLastSeen(ts: number): { label: string; isOnline: boolean } {
  const nowSec = Math.floor(Date.now() / 1000);
  const diff = Math.max(0, nowSec - ts);
  if (diff <= 90) {
    return { label: "在线", isOnline: true };
  }
  if (diff < 3600) {
    return { label: `${Math.floor(diff / 60)} 分钟前在线`, isOnline: false };
  }
  if (diff < 86400) {
    return { label: `${Math.floor(diff / 3600)} 小时前在线`, isOnline: false };
  }
  return { label: `${Math.floor(diff / 86400)} 天前在线`, isOnline: false };
}

export function DashboardView({
  status,
  devices,
  display,
  daemonConnected,
  onRefresh,
  onStatusChange,
}: DashboardViewProps) {
  const [refreshing, setRefreshing] = useState(false);
  const [connectingId, setConnectingId] = useState<string | null>(null);
  const [qualityMode, setQualityMode] = useState<QualityMode>("auto");
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState("");
  const [runtime, setRuntime] = useState<RuntimeStatus | null>(null);

  useEffect(() => {
    void api
      .getRuntimeStatus()
      .then(setRuntime)
      .catch(() => setRuntime(null));
  }, [devices.length, daemonConnected]);

  async function handleRefreshClick() {
    setRefreshing(true);
    try {
      await onRefresh();
      const rt = await api.getRuntimeStatus();
      setRuntime(rt);
    } finally {
      setRefreshing(false);
    }
  }

  async function handleToggleAllowRemote(allow: boolean) {
    onStatusChange({ ...status, allow_remote: allow });
    try {
      await api.setAllowRemote(allow);
    } catch (e) {
      setError(`切换失败：${String(e)}`);
    }
  }

  async function handleRenameSubmit(deviceId: string) {
    if (!renameDraft.trim()) return;
    await api.renameDevice(deviceId, renameDraft.trim());
    setRenamingId(null);
    await onRefresh();
  }

  async function handleDelete(deviceId: string) {
    await api.deleteDevice(deviceId);
    await onRefresh();
  }

  async function handleConnect(dev: DeviceRecord) {
    setError(null);
    setNotice(null);
    const targetIp = dev.virtual_ip;
    if (!targetIp) {
      setError("对方尚未获取虚拟局域网 IP（请确认对方以管理员/服务模式运行了守护服务）");
      return;
    }

    setConnectingId(dev.id);
    try {
      const res = await api.startRemoteControl({
        targetIp,
        targetName: dev.device_name,
        meshSecret: null,
        qualityMode,
        forceVirtualDisplay: dev.prefer_virtual_display,
      });
      setNotice(
        `已启动控屏「${res.target_name}」(${res.app_name})：${res.tier.label} · 实测 ${res.measured_mbps} Mbps / ${res.measured_rtt_ms} ms`,
      );
      await api.openControlToolbar(dev.device_name);
    } catch (err) {
      setError(String(err));
    } finally {
      setConnectingId(null);
    }
  }

  const peerByIp = new Map(status.mesh_peers.map((p) => [p.ipv4, p]));
  const primaryDisplay = display?.displays?.[0];

  return (
    <div className="dashboard">
      <section className="local-banner">
        <div className="local-info">
          <div className="local-title-row">
            <h2>我的电脑 · {status.user?.email}</h2>
            <span className={`badge ${status.active_controlled_by ? "busy" : "ok"}`}>
              {status.active_controlled_by
                ? `正在被 ${status.active_controlled_by} 控制`
                : "在线待命"}
            </span>
          </div>
          <div className="local-meta">
            <span className="meta-item">
              <Wifi size={14} />
              {daemonConnected
                ? status.virtual_ip
                  ? `守护服务运行中 · 虚拟IP ${status.virtual_ip}`
                  : "守护服务运行中（等待虚拟IP分配）"
                : "直连云端模式（未连本地 Daemon）"}
            </span>
            <span className="meta-item">
              <Monitor size={14} />
              {display
                ? display.should_use_virtual_display
                  ? "未检测到物理显示器（控屏时将自动创建虚拟显示器）"
                  : `${primaryDisplay?.friendly_name || "物理显示器"} · ${primaryDisplay?.output_technology} · ${primaryDisplay?.refresh_hz}Hz`
                : "显示探测待命"}
            </span>
          </div>
          {runtime && (
            <div className="runtime-chips">
              <span className={`chip ${runtime.easytier_ready ? "ok" : "warn"}`}>
                EasyTier {runtime.easytier_ready ? "就绪" : "缺失"}
              </span>
              <span className={`chip ${runtime.moonlight_ready ? "ok" : "warn"}`}>
                Moonlight {runtime.moonlight_ready ? "就绪" : "缺失"}
              </span>
              <span className={`chip ${runtime.sunshine_online ? "ok" : "warn"}`}>
                本机被控内核 {runtime.sunshine_online ? `在线 (${runtime.sunshine_hostname ?? ""})` : "未运行"}
              </span>
              {runtime.easytier_error && (
                <span className="chip warn" title={runtime.easytier_error}>
                  虚拟网卡需管理员/服务权限
                </span>
              )}
            </div>
          )}
        </div>

        <div className="local-actions">
          <label className="switch-label">
            <span>允许本机被控制</span>
            <input
              type="checkbox"
              checked={status.allow_remote}
              onChange={(e) => handleToggleAllowRemote(e.target.checked)}
            />
          </label>
          <button
            type="button"
            className="btn-secondary"
            onClick={handleRefreshClick}
            disabled={refreshing}
          >
            <RefreshCw size={15} className={refreshing ? "spin" : ""} />
            刷新
          </button>
        </div>
      </section>

      {error && <div className="alert error">{error}</div>}
      {notice && (
        <div className="alert info">
          <span>{notice}</span>
          <button type="button" className="link-btn" onClick={() => setNotice(null)}>
            关闭
          </button>
        </div>
      )}

      <div className="section-header">
        <div>
          <h3>同账号设备（{devices.length}）</h3>
          <p className="muted">
            登录后自动接入同一加密虚拟局域网，支持测速自适应画质与本地随时接手
          </p>
        </div>
        <div className="quality-picker">
          <span>默认画质策略：</span>
          <select
            value={qualityMode}
            onChange={(e) => setQualityMode(e.target.value as QualityMode)}
          >
            <option value="auto">自动（随带宽切换）</option>
            <option value="ultra">原画 (1080p60 · 20M)</option>
            <option value="high">高清 (1080p60 · 10M)</option>
            <option value="balanced">均衡 (1080p30 · 5M)</option>
            <option value="smooth">流畅保底 (720p30)</option>
          </select>
        </div>
      </div>

      {devices.length === 0 ? (
        <div className="empty-card">
          <Laptop size={36} />
          <h4>暂无其他已绑定设备</h4>
          <p className="muted">
            在家里或公司的另一台电脑上安装 FreeDesk 并登录同一个邮箱，它会自动出现在这里。
          </p>
        </div>
      ) : (
        <div className="device-grid">
          {devices.map((dev) => {
            const isSelf = dev.id === status.device_id;
            const seen = formatLastSeen(dev.last_seen_at);
            const peer = dev.virtual_ip ? peerByIp.get(dev.virtual_ip) : undefined;
            const online = isSelf || Boolean(peer) || seen.isOnline;

            return (
              <div key={dev.id} className={`device-card ${online ? "is-online" : "is-offline"}`}>
                <div className="device-top">
                  <div className="device-icon">
                    <Monitor size={20} />
                  </div>
                  <div className="device-title">
                    {renamingId === dev.id ? (
                      <div className="rename-inline">
                        <input
                          value={renameDraft}
                          onChange={(e) => setRenameDraft(e.target.value)}
                          onKeyDown={(e) => {
                            if (e.key === "Enter") void handleRenameSubmit(dev.id);
                            if (e.key === "Escape") setRenamingId(null);
                          }}
                          autoFocus
                        />
                        <button
                          type="button"
                          className="btn-small"
                          onClick={() => void handleRenameSubmit(dev.id)}
                        >
                          保存
                        </button>
                      </div>
                    ) : (
                      <div className="name-row">
                        <strong
                          title="双击重命名"
                          onDoubleClick={() => {
                            setRenamingId(dev.id);
                            setRenameDraft(dev.device_name);
                          }}
                        >
                          {dev.device_name}
                        </strong>
                        {isSelf && <span className="tag-self">本机</span>}
                      </div>
                    )}
                    <span className="muted small">
                      {dev.hostname} · {dev.os}
                    </span>
                  </div>
                </div>

                <div className="device-status-row">
                  <span className={`dot-label ${online ? "online" : "offline"}`}>
                    <i className="dot" />
                    {isSelf ? "本机在线" : seen.label}
                  </span>
                  {peer ? (
                    <span className="route-chip">
                      <Activity size={12} />
                      {peer.route_label}
                      {peer.latency_ms !== null ? ` · ${peer.latency_ms}ms` : ""}
                    </span>
                  ) : dev.virtual_ip ? (
                    <span className="route-chip">{dev.virtual_ip}</span>
                  ) : null}
                </div>

                <div className="device-actions">
                  <button
                    type="button"
                    className="btn-primary"
                    disabled={isSelf || !online || !dev.allow_remote || connectingId === dev.id}
                    onClick={() => void handleConnect(dev)}
                  >
                    <Play size={14} />
                    {isSelf
                      ? "当前设备"
                      : connectingId === dev.id
                        ? "测速连线中..."
                        : !dev.allow_remote
                          ? "对方暂停被控"
                          : online
                            ? "控制桌面"
                            : "设备离线"}
                  </button>
                  {!isSelf && (
                    <button
                      type="button"
                      className="btn-icon"
                      title="移除设备"
                      onClick={() => void handleDelete(dev.id)}
                    >
                      <Trash2 size={15} />
                    </button>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      )}

      <div className="preview-strip">
        <span className="muted small">
          <ShieldAlert size={14} />
          交互窗口调试：
        </span>
        <button
          type="button"
          className="btn-small"
          onClick={() => void api.openControlToolbar("家里书房电脑")}
        >
          打开主控顶部悬浮条
        </button>
        <button
          type="button"
          className="btn-small"
          onClick={() => void api.openControlledNotice("公司笔记本")}
        >
          打开被控右下角提醒条
        </button>
      </div>
    </div>
  );
}
