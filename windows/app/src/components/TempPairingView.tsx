import { useEffect, useState } from "react";
import {
  ArrowLeft,
  Check,
  Copy,
  Eye,
  Link2,
  Monitor,
  MonitorUp,
  Play,
  Power,
  ShieldCheck,
  Zap,
} from "lucide-react";
import { useI18n } from "../i18n";
import { api } from "../tauriApi";
import type { LanPeer, QualityMode, TempPairingStatusResponse } from "../types";
import { NearbyLanPanel } from "./NearbyLanPanel";

interface TempPairingViewProps {
  defaultHostname: string;
  isGuest: boolean;
  activeControlledBy?: string | null;
  lanPeers?: LanPeer[];
  onRefresh?: () => Promise<void>;
  onBackToLogin?: () => void;
}

interface PairingSessionUi {
  code: string;
  role: "host" | "controller";
  sessionToken: string;
  meshNetworkName: string;
  meshNetworkSecret: string;
  expiresAt: number;
  status: "waiting" | "paired" | "destroyed";
  hostName: string;
  hostVirtualIp: string | null;
  hostLanIps: string[];
  hostPreferVirtualDisplay: boolean;
  controllerName: string | null;
  controllerVirtualIp: string | null;
}

export function TempPairingView({
  defaultHostname,
  isGuest,
  activeControlledBy,
  lanPeers = [],
  onRefresh,
  onBackToLogin,
}: TempPairingViewProps) {
  const { t } = useI18n();
  const [roleTab, setRoleTab] = useState<"host" | "controller">("host");
  const [localAlias, setLocalAlias] = useState(defaultHostname || "SteedDesk PC");
  const [preferVirtualDisplay, setPreferVirtualDisplay] = useState(false);
  const [joinCodeInput, setJoinCodeInput] = useState("");
  const [qualityMode, setQualityMode] = useState<QualityMode>("auto");
  const [session, setSession] = useState<PairingSessionUi | null>(null);
  const [busy, setBusy] = useState(false);
  const [startingStream, setStartingStream] = useState(false);
  const [copied, setCopied] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    void api.getActiveTempPairing().then(async (active) => {
      if (cancelled || !active) return;
      try {
        const st = await api.getTempPairingStatus(active.code, active.session_token);
        if (cancelled) return;
        if (st.status === "destroyed") {
          setNotice(t("prevSessionDestroyed"));
          return;
        }
        setRoleTab(active.role);
        setSession({
          code: st.code,
          role: st.role,
          sessionToken: active.session_token,
          meshNetworkName: active.mesh_network_name,
          meshNetworkSecret: active.mesh_network_secret,
          expiresAt: st.expires_at,
          status: st.status,
          hostName: st.host_name,
          hostVirtualIp: st.host_virtual_ip,
          hostLanIps: st.host_lan_ips ?? [],
          hostPreferVirtualDisplay: st.host_prefer_virtual_display,
          controllerName: st.controller_name,
          controllerVirtualIp: st.controller_virtual_ip,
        });
      } catch {
        // Ignore stale state if server rejected it
      }
    });
    return () => {
      cancelled = true;
    };
  }, [t]);

  useEffect(() => {
    if (!session || session.status === "destroyed") return;

    const timer = setInterval(async () => {
      try {
        const st: TempPairingStatusResponse = await api.getTempPairingStatus(
          session.code,
          session.sessionToken,
        );
        setSession((prev) =>
          prev
            ? {
                ...prev,
                status: st.status,
                hostName: st.host_name,
                hostVirtualIp: st.host_virtual_ip,
                hostLanIps: st.host_lan_ips ?? prev.hostLanIps,
                hostPreferVirtualDisplay: st.host_prefer_virtual_display,
                controllerName: st.controller_name,
                controllerVirtualIp: st.controller_virtual_ip,
              }
            : null,
        );
        if (st.status === "destroyed") {
          setNotice(t("otherDisconnected"));
        }
      } catch {
        // Ignore transient poll errors
      }
    }, 2000);

    return () => clearInterval(timer);
  }, [session?.code, session?.sessionToken, session?.status, t]);

  async function handleCreateCode() {
    setError(null);
    setNotice(null);
    setBusy(true);
    try {
      const resp = await api.createTempPairing(
        localAlias.trim() || defaultHostname,
        preferVirtualDisplay,
      );
      setSession({
        code: resp.code,
        role: "host",
        sessionToken: resp.host_token,
        meshNetworkName: resp.mesh.network_name,
        meshNetworkSecret: resp.mesh.network_secret,
        expiresAt: resp.expires_at,
        status: resp.status,
        hostName: localAlias.trim() || defaultHostname,
        hostVirtualIp: null,
        hostLanIps: [],
        hostPreferVirtualDisplay: preferVirtualDisplay,
        controllerName: null,
        controllerVirtualIp: null,
      });
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function handleJoinCode(e: React.FormEvent) {
    e.preventDefault();
    setError(null);
    setNotice(null);
    if (activeControlledBy) {
      setError(t("controlledLockBanner", { name: activeControlledBy }));
      return;
    }
    const clean = joinCodeInput.replace(/[\s-]+/g, "").toUpperCase();
    if (clean.length !== 6) {
      setError(t("invalidCodeErr"));
      return;
    }
    setBusy(true);
    try {
      const resp = await api.joinTempPairing(clean, localAlias.trim() || defaultHostname);
      setSession({
        code: resp.code,
        role: "controller",
        sessionToken: resp.controller_token,
        meshNetworkName: resp.mesh.network_name,
        meshNetworkSecret: resp.mesh.network_secret,
        expiresAt: resp.expires_at,
        status: resp.status,
        hostName: resp.host.host_name,
        hostVirtualIp: resp.host.host_virtual_ip,
        hostLanIps: resp.host.host_lan_ips ?? [],
        hostPreferVirtualDisplay: resp.host.prefer_virtual_display,
        controllerName: localAlias.trim() || defaultHostname,
        controllerVirtualIp: null,
      });
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleLaunchStream(viewOnly = false) {
    if (!session) return;
    if (!session.hostVirtualIp && session.hostLanIps.length === 0) return;
    if (activeControlledBy) {
      setError(t("controlledLockBanner", { name: activeControlledBy }));
      return;
    }
    setError(null);
    setStartingStream(true);
    try {
      const res = await api.startRemoteControl({
        targetIp: session.hostVirtualIp,
        lanIps: session.hostLanIps,
        expectedPairingCode: session.code,
        targetName: session.hostName,
        meshSecret: session.meshNetworkSecret,
        qualityMode,
        forceVirtualDisplay: session.hostPreferVirtualDisplay,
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
      setStartingStream(false);
    }
  }

  async function handleDestroy() {
    if (!session) return;
    setBusy(true);
    try {
      await api.destroyTempPairing(session.code, session.sessionToken);
      setSession(null);
      setJoinCodeInput("");
      setNotice(t("sessionDestroyedNotice"));
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleCopyCode(code: string) {
    try {
      await navigator.clipboard.writeText(code);
      setCopied(true);
      setTimeout(() => setCopied(false), 1800);
    } catch {
      // Ignore clipboard failure
    }
  }

  const content = (
    <div className="pairing-container">
      <div className="pairing-header">
        <div>
          <h2>{isGuest ? t("guestTitle") : t("loggedPairingTitle")}</h2>
          <p className="muted small">{t("pairingSubtitle")}</p>
        </div>
        {isGuest && onBackToLogin && (
          <button type="button" className="btn-secondary" onClick={onBackToLogin}>
            <ArrowLeft size={15} />
            {t("backToLogin")}
          </button>
        )}
      </div>

      {activeControlledBy && (
        <div className="alert error">
          {t("controlledLockBanner", { name: activeControlledBy })}
        </div>
      )}
      {notice && <div className="alert info">{notice}</div>}
      {error && <div className="alert error">{error}</div>}

      {session && session.status !== "destroyed" ? (
        <div className="pairing-active-card panel-fade">
          <div className="pairing-status-head">
            <span className={`badge ${session.status === "paired" ? "ok" : "busy"}`}>
              {session.status === "waiting"
                ? t("statusWaiting")
                : session.role === "host"
                  ? t("statusHostPaired", {
                      name: session.controllerName ?? t("unknownController"),
                    })
                  : t("statusControllerPaired", { name: session.hostName })}
            </span>
            <span className="route-chip">
              {t("tempChannel", { net: session.meshNetworkName })}
            </span>
          </div>

          <div className="pairing-code-box">
            <span className="muted small">{t("thisPairingCode")}</span>
            <div className="pairing-code-row">
              <code className="pairing-code-digits">{session.code}</code>
              <button
                type="button"
                className="btn-secondary"
                onClick={() => void handleCopyCode(session.code)}
              >
                {copied ? <Check size={14} /> : <Copy size={14} />}
                {copied ? t("copied") : t("copy")}
              </button>
            </div>
            <span className="muted small">
              {session.status === "waiting"
                ? t("waitingHint")
                : session.hostLanIps.length > 0
                  ? t("hostLanReady", { ip: session.hostLanIps[0] })
                  : session.hostVirtualIp
                    ? t("hostVirtualIp", { ip: session.hostVirtualIp })
                    : t("waitingHostVirtualIp")}
            </span>
          </div>

          {session.role === "controller" && session.status === "paired" && (
            <div className="pairing-stream-bar">
              {session.hostLanIps.length > 0 && (
                <span className="route-chip lan">
                  <Zap size={11} />
                  {t("lanDirectBadge")}
                </span>
              )}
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
              <button
                type="button"
                className="btn-primary"
                disabled={
                  (!session.hostVirtualIp && session.hostLanIps.length === 0) ||
                  startingStream ||
                  Boolean(activeControlledBy)
                }
                onClick={() => void handleLaunchStream(false)}
              >
                <Play size={14} />
                {activeControlledBy
                  ? t("cannotControlWhileControlled")
                  : startingStream
                    ? t("launchingStream")
                    : session.hostVirtualIp || session.hostLanIps.length > 0
                      ? t("launchStream")
                      : t("waitingTargetIp")}
              </button>
              <button
                type="button"
                className="btn-secondary btn-view-only"
                title={t("viewOnlyTitle")}
                disabled={
                  (!session.hostVirtualIp && session.hostLanIps.length === 0) ||
                  startingStream ||
                  Boolean(activeControlledBy)
                }
                onClick={() => void handleLaunchStream(true)}
              >
                <Eye size={14} />
                {t("viewOnlyBtn")}
              </button>
            </div>
          )}

          <div className="pairing-active-actions">
            {session.role === "controller" && (
              <button
                type="button"
                className="btn-secondary"
                onClick={() => void api.openControlToolbar(session.hostName)}
              >
                <MonitorUp size={15} />
                {t("openHostToolbar")}
              </button>
            )}
            {session.role === "host" && session.status === "paired" && (
              <button
                type="button"
                className="btn-secondary"
                onClick={() =>
                  void api.openControlledNotice(session.controllerName || t("tempController"))
                }
              >
                <ShieldCheck size={15} />
                {t("showControlledNotice")}
              </button>
            )}
            <button
              type="button"
              className="btn-danger"
              disabled={busy}
              onClick={() => void handleDestroy()}
            >
              <Power size={15} />
              {session.status === "waiting"
                ? t("cancelDestroyCode")
                : t("disconnectDestroy")}
            </button>
          </div>
        </div>
      ) : (
        <div className="pairing-setup-card">
          <div className="pill-tabs">
            <button
              type="button"
              className={roleTab === "host" ? "active" : ""}
              onClick={() => {
                setRoleTab("host");
                setError(null);
              }}
            >
              <Monitor size={15} />
              {t("roleHost")}
            </button>
            <button
              type="button"
              className={roleTab === "controller" ? "active" : ""}
              onClick={() => {
                setRoleTab("controller");
                setError(null);
              }}
            >
              <Link2 size={15} />
              {t("roleController")}
            </button>
          </div>

          <label className="field">
            <span>{t("localDisplayName")}</span>
            <input
              type="text"
              value={localAlias}
              onChange={(e) => setLocalAlias(e.target.value)}
              placeholder={t("localDisplayPlaceholder")}
            />
          </label>

          {roleTab === "host" ? (
            <div key="host" className="pairing-role-panel panel-fade">
              <label className="checkbox-row">
                <input
                  type="checkbox"
                  checked={preferVirtualDisplay}
                  onChange={(e) => setPreferVirtualDisplay(e.target.checked)}
                />
                <span>{t("preferVirtualDisplay")}</span>
              </label>
              <button
                type="button"
                className="btn-primary full-width"
                disabled={busy}
                onClick={() => void handleCreateCode()}
              >
                {busy ? t("creatingCodeBtn") : t("createCodeBtn")}
              </button>
            </div>
          ) : (
            <form key="controller" onSubmit={handleJoinCode} className="pairing-role-panel panel-fade">
              <label className="field">
                <span>{t("enterCodeLabel")}</span>
                <input
                  type="text"
                  maxLength={8}
                  className="pairing-code-input"
                  placeholder={t("enterCodePlaceholder")}
                  value={joinCodeInput}
                  onChange={(e) =>
                    setJoinCodeInput(e.target.value.replace(/[^a-zA-Z0-9]/g, "").toUpperCase())
                  }
                  required
                />
              </label>
              <button
                type="submit"
                className="btn-primary full-width"
                disabled={busy || Boolean(activeControlledBy)}
              >
                {activeControlledBy
                  ? t("cannotControlWhileControlled")
                  : busy
                    ? t("joiningBtn")
                    : t("joinBtn")}
              </button>
            </form>
          )}
        </div>
      )}

      {isGuest && (!session || session.status === "destroyed") && (
        <NearbyLanPanel
          lanPeers={lanPeers}
          qualityMode={qualityMode}
          activeControlledBy={activeControlledBy}
          controllerName={localAlias.trim() || defaultHostname}
          onRefresh={onRefresh ?? (async () => {})}
          onError={setError}
          onNotice={setNotice}
        />
      )}
    </div>
  );

  if (isGuest) {
    return (
      <div className="login-page">
        <div className="login-card pairing-guest-shell">{content}</div>
      </div>
    );
  }

  return content;
}
