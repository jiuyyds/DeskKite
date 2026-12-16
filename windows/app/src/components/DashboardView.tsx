import { useEffect, useState, type CSSProperties } from "react";
import {
  Activity,
  Eye,
  Laptop,
  Monitor,
  Play,
  RefreshCw,
  Trash2,
  Wifi,
  Zap,
} from "lucide-react";
import { useI18n, type MessageKey } from "../i18n";
import { api } from "../tauriApi";
import type {
  DaemonStatus,
  DeviceRecord,
  DisplayReport,
  QualityMode,
  RuntimeStatus,
} from "../types";
import { NearbyLanPanel } from "./NearbyLanPanel";

interface DashboardViewProps {
  status: DaemonStatus;
  devices: DeviceRecord[];
  display: DisplayReport | null;
  daemonConnected: boolean;
  onRefresh: () => Promise<void>;
  onStatusChange: (next: DaemonStatus) => void;
}

function formatLastSeen(
  ts: number,
  isOffline: boolean | undefined,
  t: (key: MessageKey, vars?: Record<string, string | number>) => string,
): { label: string; isOnline: boolean } {
  if (isOffline) {
    return { label: t("offline"), isOnline: false };
  }
  const nowSec = Math.floor(Date.now() / 1000);
  const diff = Math.max(0, nowSec - ts);
  if (diff <= 300) {
    return { label: t("online"), isOnline: true };
  }
  if (diff < 3600) {
    return { label: t("minAgo", { n: Math.floor(diff / 60) }), isOnline: false };
  }
  if (diff < 86400) {
    return { label: t("hourAgo", { n: Math.floor(diff / 3600) }), isOnline: false };
  }
  return { label: t("dayAgo", { n: Math.floor(diff / 86400) }), isOnline: false };
}

export function DashboardView({
  status,
  devices,
  display,
  daemonConnected,
  onRefresh,
  onStatusChange,
}: DashboardViewProps) {
  const { t } = useI18n();
  const [refreshing, setRefreshing] = useState(false);
  const [connectingState, setConnectingState] = useState<{
    id: string;
    viewOnly: boolean;
  } | null>(null);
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
      setError(`${t("toggleFailed")}${String(e)}`);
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

  const localVirtualIp = status.virtual_ip?.trim() || null;
  const localLanIpSet = new Set((status.lan_ips ?? []).map((ip) => ip.trim()).filter(Boolean));

  function isSelfDevice(dev: DeviceRecord): boolean {
    if (status.device_id && dev.id === status.device_id) {
      return true;
    }
    if (localVirtualIp && dev.virtual_ip && dev.virtual_ip.trim() === localVirtualIp) {
      return true;
    }
    if (
      localLanIpSet.size > 0 &&
      (dev.lan_ips ?? []).some((ip) => localLanIpSet.has(ip.trim()))
    ) {
      return true;
    }
    return false;
  }

  const remoteMeshPeers = status.mesh_peers.filter(
    (p) => !localVirtualIp || p.ipv4 !== localVirtualIp,
  );
  const peerByIp = new Map(remoteMeshPeers.map((p) => [p.ipv4, p]));
  const peerByHostname = new Map(
    remoteMeshPeers
      .filter((p) => Boolean(p.hostname))
      .map((p) => [p.hostname.toLowerCase(), p]),
  );
  const lanPeerById = new Map((status.lan_peers ?? []).map((p) => [p.device_id, p]));

  function resolveDeviceLanIps(dev: DeviceRecord): string[] {
    const out: string[] = [];
    const lanPeer = lanPeerById.get(dev.id);
    if (lanPeer?.lan_ip && !localLanIpSet.has(lanPeer.lan_ip.trim())) {
      out.push(lanPeer.lan_ip);
    }
    for (const ip of dev.lan_ips ?? []) {
      const trimmed = ip?.trim();
      if (trimmed && !localLanIpSet.has(trimmed) && !out.includes(trimmed)) {
        out.push(trimmed);
      }
    }
    return out;
  }

  async function handleConnect(dev: DeviceRecord, viewOnly = false) {
    setError(null);
    setNotice(null);
    if (isSelfDevice(dev)) {
      return;
    }
    if (status.active_controlled_by) {
      setError(t("controlledLockBanner", { name: status.active_controlled_by }));
      return;
    }
    const peerMatch =
      (dev.virtual_ip ? peerByIp.get(dev.virtual_ip) : undefined) ??
      peerByHostname.get(dev.hostname.toLowerCase()) ??
      peerByHostname.get(dev.device_name.toLowerCase());
    const targetIp = dev.virtual_ip || peerMatch?.ipv4 || null;
    const lanIps = resolveDeviceLanIps(dev);
    if (!targetIp && lanIps.length === 0) {
      setError(t("errNoVirtualIp"));
      return;
    }

    setConnectingState({ id: dev.id, viewOnly });
    try {
      const res = await api.startRemoteControl({
        targetIp,
        lanIps,
        expectedDeviceId: dev.id,
        targetName: dev.device_name,
        meshSecret: null,
        qualityMode,
        forceVirtualDisplay: dev.prefer_virtual_display,
      });
      await api.openRemoteViewer({
        targetIp: res.target_ip,
        streamPort: res.stream_port,
        meshSecret: res.mesh_secret,
        targetName: res.target_name,
        width: res.tier.width,
        height: res.tier.height,
        fps: res.tier.fps,
        bitrateKbps: res.tier.bitrate_kbps,
        qualityMode,
        measuredMbps: res.measured_mbps,
        measuredRttMs: res.measured_rtt_ms,
        route: res.route,
        viewOnly,
      });
      setNotice(
        t("streamStarted", {
          name: res.target_name,
          app: res.app_name,
          tier: res.tier.label,
          mbps: res.measured_mbps,
          rtt: res.measured_rtt_ms,
        }),
      );
    } catch (err) {
      setError(String(err));
    } finally {
      setConnectingState(null);
    }
  }

  const primaryDisplay = display?.displays?.[0];
  const isBeingControlled = Boolean(status.active_controlled_by);

  return (
    <div className="dashboard">
      {isBeingControlled && status.active_controlled_by && (
        <div className="alert error">
          {t("controlledLockBanner", { name: status.active_controlled_by })}
        </div>
      )}
      <section className="local-banner">
        <div className="local-info">
          <div className="local-title-row">
            <h2>
              {t("myPc")} · {status.user?.email}
            </h2>
            <span className={`badge ${status.active_controlled_by ? "busy" : "ok"}`}>
              {status.active_controlled_by
                ? t("controlledBy", { name: status.active_controlled_by })
                : t("onlineStandby")}
            </span>
          </div>
          <div className="local-meta">
            <span className="meta-item">
              <Wifi size={14} />
              {daemonConnected
                ? status.virtual_ip
                  ? t("daemonVirtualIp", { ip: status.virtual_ip })
                  : t("daemonWaitingIp")
                : t("cloudModeNoDaemon")}
            </span>
            <span className="meta-item">
              <Monitor size={14} />
              {display
                ? display.should_use_virtual_display
                  ? t("noPhysicalDisplay")
                  : `${primaryDisplay?.friendly_name || t("myPc")} · ${primaryDisplay?.output_technology} · ${primaryDisplay?.refresh_hz}Hz`
                : t("displayStandby")}
            </span>
          </div>
          {runtime && (
            <div className="runtime-chips">
              <span className={`chip ${runtime.easytier_ready ? "ok" : "warn"}`}>
                {runtime.easytier_ready ? t("easytierReady") : t("easytierMissing")}
              </span>
              <span className={`chip ${runtime.capture_ready ? "ok" : "warn"}`}>
                {runtime.capture_ready
                  ? t("embeddedReady", { name: runtime.encoder_name ?? "H.264" })
                  : t("embeddedStarting")}
              </span>
              {runtime.easytier_error && (
                <span className="chip warn" title={runtime.easytier_error}>
                  {t("needAdminWarning")}
                </span>
              )}
            </div>
          )}
        </div>

        <div className="local-actions">
          <label className="switch-label">
            <span>{t("allowRemoteSwitch")}</span>
            <input
              type="checkbox"
              className="toggle-switch"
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
            {t("refresh")}
          </button>
        </div>
      </section>

      {error && <div className="alert error">{error}</div>}
      {notice && (
        <div className="alert info">
          <span>{notice}</span>
          <button type="button" className="link-btn" onClick={() => setNotice(null)}>
            ×
          </button>
        </div>
      )}

      <div className="section-header">
        <div>
          <h3>{t("sameAccountDevices", { count: devices.length })}</h3>
          <p className="muted">{t("sameAccountDesc")}</p>
        </div>
        <div className="quality-picker">
          <span>{t("defaultQuality")}</span>
          <select
            value={qualityMode}
            onChange={(e) => setQualityMode(e.target.value as QualityMode)}
          >
            <option value="auto">{t("qualityAuto")}</option>
            <option value="lan">{t("qualityLan")}</option>
            <option value="ultra">{t("qualityUltra")}</option>
            <option value="high">{t("qualityHigh")}</option>
            <option value="balanced">{t("qualityBalanced")}</option>
            <option value="smooth">{t("qualitySmooth")}</option>
          </select>
        </div>
      </div>

      {devices.length === 0 ? (
        <div className="empty-card">
          <Laptop size={36} />
          <h4>{t("noOtherDevicesTitle")}</h4>
          <p className="muted">{t("noOtherDevicesDesc")}</p>
        </div>
      ) : (
        <div className="device-grid">
          {devices.map((dev, idx) => {
            const isSelf = isSelfDevice(dev);
            const seen = formatLastSeen(dev.last_seen_at, dev.is_offline, t);
            const peer =
              (dev.virtual_ip ? peerByIp.get(dev.virtual_ip) : undefined) ??
              peerByHostname.get(dev.hostname.toLowerCase()) ??
              peerByHostname.get(dev.device_name.toLowerCase());
            const lanPeer = lanPeerById.get(dev.id);
            const online = isSelf || (!dev.is_offline && (Boolean(peer) || Boolean(lanPeer) || seen.isOnline));

            return (
              <div
                key={dev.id}
                className={`device-card ${online ? "is-online" : "is-offline"}`}
                style={{ "--card-idx": Math.min(idx, 8) } as CSSProperties}
              >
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
                          {t("save")}
                        </button>
                      </div>
                    ) : (
                      <div className="name-row">
                        <strong
                          title={t("renameTooltip")}
                          onDoubleClick={() => {
                            setRenamingId(dev.id);
                            setRenameDraft(dev.device_name);
                          }}
                        >
                          {dev.device_name}
                        </strong>
                        {isSelf && <span className="tag-self">{t("selfTag")}</span>}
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
                    {isSelf ? t("selfOnline") : seen.label}
                  </span>
                  {!isSelf &&
                    (lanPeer ? (
                      <span className="route-chip lan" title={lanPeer.lan_ip}>
                        <Zap size={11} />
                        {t("lanDirectBadge")}
                      </span>
                    ) : peer ? (
                      <span className="route-chip">
                        <Activity size={12} />
                        {peer.route_label}
                        {peer.latency_ms !== null ? ` · ${peer.latency_ms}ms` : ""}
                      </span>
                    ) : dev.virtual_ip ? (
                      <span className="route-chip">{dev.virtual_ip}</span>
                    ) : null)}
                </div>

                <div className="device-actions">
                  <button
                    type="button"
                    className="btn-primary"
                    disabled={
                      isSelf ||
                      !online ||
                      !dev.allow_remote ||
                      connectingState?.id === dev.id ||
                      isBeingControlled
                    }
                    onClick={() => void handleConnect(dev, false)}
                  >
                    <Play size={14} />
                    {isSelf
                      ? t("currentDevice")
                      : isBeingControlled
                        ? t("cannotControlWhileControlled")
                        : connectingState?.id === dev.id && !connectingState.viewOnly
                          ? t("connectingStream")
                          : !dev.allow_remote
                            ? t("remoteDisabled")
                            : online
                              ? t("controlDesktop")
                              : t("offline")}
                  </button>
                  {!isSelf && (
                    <button
                      type="button"
                      className="btn-secondary btn-view-only"
                      title={t("viewOnlyTitle")}
                      disabled={
                        !online ||
                        !dev.allow_remote ||
                        connectingState?.id === dev.id ||
                        isBeingControlled
                      }
                      onClick={() => void handleConnect(dev, true)}
                    >
                      <Eye size={14} />
                      {connectingState?.id === dev.id && connectingState.viewOnly
                        ? t("connectingStream")
                        : t("viewOnlyBtn")}
                    </button>
                  )}
                  {!isSelf && (
                    <button
                      type="button"
                      className="btn-icon"
                      title={t("removeDevice")}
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

      <NearbyLanPanel
        lanPeers={status.lan_peers ?? []}
        qualityMode={qualityMode}
        activeControlledBy={status.active_controlled_by}
        onRefresh={onRefresh}
        onError={setError}
        onNotice={setNotice}
      />
    </div>
  );
}
