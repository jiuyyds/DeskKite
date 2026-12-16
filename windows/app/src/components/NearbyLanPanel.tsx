import { useEffect, useRef, useState } from "react";
import { Eye, Monitor, Radar, RefreshCw, X, Zap } from "lucide-react";
import { useI18n } from "../i18n";
import { api } from "../tauriApi";
import type { LanPeer, QualityMode } from "../types";

interface NearbyLanPanelProps {
  lanPeers: LanPeer[];
  qualityMode: QualityMode;
  activeControlledBy?: string | null;
  controllerName?: string;
  onRefresh: () => Promise<void>;
  onError: (msg: string | null) => void;
  onNotice: (msg: string | null) => void;
}

export function NearbyLanPanel({
  lanPeers,
  qualityMode,
  activeControlledBy,
  controllerName,
  onRefresh,
  onError,
  onNotice,
}: NearbyLanPanelProps) {
  const { t } = useI18n();
  const [scanning, setScanning] = useState(false);
  const [pendingReq, setPendingReq] = useState<{
    requestId: string;
    peer: LanPeer;
  } | null>(null);
  const pollTimerRef = useRef<number | null>(null);

  const nearbyPeers = lanPeers.filter((p) => !p.same_account && p.discoverable);

  useEffect(() => {
    return () => {
      if (pollTimerRef.current !== null) {
        window.clearInterval(pollTimerRef.current);
      }
    };
  }, []);

  async function handleScan() {
    setScanning(true);
    try {
      await api.refreshLanPeers();
      await new Promise((r) => setTimeout(r, 450));
      await onRefresh();
    } catch (e) {
      onError(String(e));
    } finally {
      setScanning(false);
    }
  }

  async function handleCancelRequest() {
    if (!pendingReq) return;
    if (pollTimerRef.current !== null) {
      window.clearInterval(pollTimerRef.current);
      pollTimerRef.current = null;
    }
    const cur = pendingReq;
    setPendingReq(null);
    try {
      await api.cancelLanControlRequest({
        targetIp: cur.peer.lan_ip,
        gatewayPort: cur.peer.gateway_port,
        requestId: cur.requestId,
      });
    } catch {
      // ignore cancel failure
    }
  }

  async function handleRequestControl(peer: LanPeer, viewOnly = false) {
    onError(null);
    onNotice(null);
    if (activeControlledBy) {
      onError(t("controlledLockBanner", { name: activeControlledBy }));
      return;
    }
    if (pendingReq) {
      await handleCancelRequest();
    }

    try {
      const submitted = await api.requestLanControl({
        targetIp: peer.lan_ip,
        gatewayPort: peer.gateway_port,
        controllerName,
      });
      setPendingReq({ requestId: submitted.request_id, peer });

      const stopPolling = () => {
        if (pollTimerRef.current !== null) {
          window.clearInterval(pollTimerRef.current);
          pollTimerRef.current = null;
        }
      };

      pollTimerRef.current = window.setInterval(async () => {
        try {
          const st = await api.pollLanControlRequest({
            targetIp: peer.lan_ip,
            gatewayPort: peer.gateway_port,
            requestId: submitted.request_id,
          });
          if (st.status === "pending") {
            return;
          }
          stopPolling();
          setPendingReq(null);

          if (st.status === "approved") {
            if (st.device_id !== peer.device_id || !st.session_secret?.trim()) {
              onError(t("lanRequestExpired"));
              return;
            }
            const res = await api.startRemoteControl({
              targetIp: null,
              lanIps: [peer.lan_ip],
              expectedDeviceId: peer.device_id,
              gatewayPort: peer.gateway_port,
              targetName: st.host_name || peer.device_name,
              meshSecret: st.session_secret,
              qualityMode,
              forceVirtualDisplay: false,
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
              route: res.route ?? "lan",
              viewOnly,
            });
            onNotice(
              t("streamStarted", {
                name: res.target_name,
                app: res.app_name,
                tier: res.tier.label,
                mbps: res.measured_mbps,
                rtt: res.measured_rtt_ms,
              }),
            );
          } else if (st.status === "rejected") {
            onError(st.reason || t("lanRequestRejected"));
          } else if (st.status === "expired") {
            onError(t("lanRequestExpired"));
          }
        } catch (err) {
          stopPolling();
          setPendingReq(null);
          onError(String(err));
        }
      }, 800);
    } catch (err) {
      onError(String(err));
    }
  }

  return (
    <section className="nearby-lan-section">
      <div className="section-header">
        <div>
          <h3>
            <Radar size={16} style={{ verticalAlign: "-2px", marginRight: 6 }} />
            {t("nearbyLanTitle", { count: nearbyPeers.length })}
          </h3>
          <p className="muted">{t("nearbyLanDesc")}</p>
        </div>
        <button
          type="button"
          className="btn-secondary"
          disabled={scanning}
          onClick={() => void handleScan()}
        >
          <RefreshCw size={14} className={scanning ? "spin" : ""} />
          {t("scanLanBtn")}
        </button>
      </div>

      {pendingReq && (
        <div className="alert info lan-waiting-banner">
          <span>
            {t("lanWaitingApproval", {
              name: pendingReq.peer.device_name,
              ip: pendingReq.peer.lan_ip,
            })}
          </span>
          <button
            type="button"
            className="btn-small"
            onClick={() => void handleCancelRequest()}
          >
            <X size={13} />
            {t("cancelRequestBtn")}
          </button>
        </div>
      )}

      {nearbyPeers.length === 0 ? (
        <div className="empty-card nearby-empty">
          <p className="muted small">{t("noNearbyLanPeers")}</p>
        </div>
      ) : (
        <div className="device-grid">
          {nearbyPeers.map((peer) => {
            const isPendingThis = pendingReq?.peer.device_id === peer.device_id;
            const disabled =
              Boolean(activeControlledBy) ||
              !peer.allow_remote ||
              peer.busy ||
              Boolean(pendingReq);
            return (
              <div key={peer.device_id} className="device-card is-online">
                <div className="device-top">
                  <div className="device-icon">
                    <Monitor size={20} />
                  </div>
                  <div className="device-title">
                    <div className="name-row">
                      <strong>{peer.device_name}</strong>
                      <span className="route-chip lan">
                        <Zap size={11} />
                        {t("lanDirectBadge")}
                      </span>
                    </div>
                    <span className="muted small">
                      {peer.lan_ip} · {peer.os}
                    </span>
                  </div>
                </div>

                <div className="device-status-row">
                  <span className={`dot-label ${peer.busy || !peer.allow_remote ? "offline" : "online"}`}>
                    <i className="dot" />
                    {!peer.allow_remote
                      ? t("remoteDisabled")
                      : peer.busy
                        ? t("lanPeerBusy")
                        : t("onlineStandby")}
                  </span>
                </div>

                <div className="device-actions">
                  <button
                    type="button"
                    className="btn-primary"
                    disabled={disabled}
                    onClick={() => void handleRequestControl(peer, false)}
                  >
                    {isPendingThis ? t("waitingApprovalShort") : t("requestLanControlBtn")}
                  </button>
                  <button
                    type="button"
                    className="btn-secondary btn-view-only"
                    title={t("viewOnlyTitle")}
                    disabled={disabled}
                    onClick={() => void handleRequestControl(peer, true)}
                  >
                    <Eye size={14} />
                    {t("viewOnlyBtn")}
                  </button>
                </div>
              </div>
            );
          })}
        </div>
      )}
    </section>
  );
}
