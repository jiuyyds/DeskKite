import { useEffect, useState } from "react";
import {
  ArrowLeft,
  Check,
  Copy,
  Link2,
  Monitor,
  MonitorUp,
  Play,
  Power,
  ShieldCheck,
} from "lucide-react";
import { api } from "../tauriApi";
import type { QualityMode, TempPairingStatusResponse } from "../types";

interface TempPairingViewProps {
  defaultHostname: string;
  isGuest: boolean;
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
  hostPreferVirtualDisplay: boolean;
  controllerName: string | null;
  controllerVirtualIp: string | null;
}

export function TempPairingView({
  defaultHostname,
  isGuest,
  onBackToLogin,
}: TempPairingViewProps) {
  const [roleTab, setRoleTab] = useState<"host" | "controller">("host");
  const [localAlias, setLocalAlias] = useState(defaultHostname || "我的电脑");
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
          setNotice("上一次一次性配对会话已断开并销毁。");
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
  }, []);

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
                hostPreferVirtualDisplay: st.host_prefer_virtual_display,
                controllerName: st.controller_name,
                controllerVirtualIp: st.controller_virtual_ip,
              }
            : null,
        );
        if (st.status === "destroyed") {
          setNotice("对方已断开连接或会话已超时，本次配对码与临时虚拟网已永久销毁。");
        }
      } catch {
        // Ignore transient poll errors
      }
    }, 2000);

    return () => clearInterval(timer);
  }, [session?.code, session?.sessionToken, session?.status]);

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
    const clean = joinCodeInput.replace(/[\s-]+/g, "").toUpperCase();
    if (clean.length !== 6) {
      setError("请输入完整的 6 位英文数字配对码");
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

  async function handleLaunchStream() {
    if (!session || !session.hostVirtualIp) return;
    setError(null);
    setStartingStream(true);
    try {
      const res = await api.startRemoteControl({
        targetIp: session.hostVirtualIp,
        targetName: session.hostName,
        meshSecret: session.meshNetworkSecret,
        qualityMode,
        forceVirtualDisplay: session.hostPreferVirtualDisplay,
      });
      setNotice(
        `已连接「${res.target_name}」(${res.app_name})：${res.tier.label} · 实测 ${res.measured_mbps} Mbps / ${res.measured_rtt_ms} ms`,
      );
      await api.openControlToolbar(session.hostName);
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
      setNotice("已断开连接，本次一次性配对码与临时虚拟通道已彻底销毁。");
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
          <h2>{isGuest ? "无登录临时远控" : "一次性配对码远控"}</h2>
          <p className="muted small">
            6 位英文数字单次有效；任意一方断开连接，配对码与临时虚拟网立即销毁
          </p>
        </div>
        {isGuest && onBackToLogin && (
          <button type="button" className="btn-secondary" onClick={onBackToLogin}>
            <ArrowLeft size={15} />
            返回登录
          </button>
        )}
      </div>

      {notice && <div className="alert info">{notice}</div>}
      {error && <div className="alert error">{error}</div>}

      {session && session.status !== "destroyed" ? (
        <div className="pairing-active-card">
          <div className="pairing-status-head">
            <span className={`badge ${session.status === "paired" ? "ok" : "busy"}`}>
              {session.status === "waiting"
                ? "等待对方输入配对码..."
                : session.role === "host"
                  ? `已配对 · 正在被 ${session.controllerName ?? "控制端"} 连接`
                  : `已配对 · 目标 ${session.hostName}`}
            </span>
            <span className="route-chip">临时通道 {session.meshNetworkName}</span>
          </div>

          <div className="pairing-code-box">
            <span className="muted small">本次单次配对码</span>
            <div className="pairing-code-row">
              <code className="pairing-code-digits">{session.code}</code>
              <button
                type="button"
                className="btn-secondary"
                onClick={() => void handleCopyCode(session.code)}
              >
                {copied ? <Check size={14} /> : <Copy size={14} />}
                {copied ? "已复制" : "复制"}
              </button>
            </div>
            <span className="muted small">
              {session.status === "waiting"
                ? "把上面 6 位配对码发给对方控制端；成功配对一次后即锁定不可复用"
                : session.hostVirtualIp
                  ? `被控端虚拟局域网 IP：${session.hostVirtualIp}`
                  : "正在等待被控端 EasyTier 分配虚拟局域网 IP（需被控端运行 freedesk-daemon）"}
            </span>
          </div>

          {session.role === "controller" && session.status === "paired" && (
            <div className="pairing-stream-bar">
              <select
                value={qualityMode}
                onChange={(e) => setQualityMode(e.target.value as QualityMode)}
              >
                <option value="auto">自动画质（测速自适应）</option>
                <option value="ultra">原画 (1080p60)</option>
                <option value="high">高清 (1080p60)</option>
                <option value="balanced">均衡 (1080p30)</option>
                <option value="smooth">流畅保底 (720p30)</option>
              </select>
              <button
                type="button"
                className="btn-primary"
                disabled={!session.hostVirtualIp || startingStream}
                onClick={() => void handleLaunchStream()}
              >
                <Play size={14} />
                {startingStream
                  ? "正在测速并拉起 Moonlight..."
                  : session.hostVirtualIp
                    ? "立即启动高清控屏"
                    : "等待对方虚拟 IP..."}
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
                打开主控悬浮工具条
              </button>
            )}
            {session.role === "host" && session.status === "paired" && (
              <button
                type="button"
                className="btn-secondary"
                onClick={() =>
                  void api.openControlledNotice(session.controllerName || "临时控制端")
                }
              >
                <ShieldCheck size={15} />
                显示被控端提醒条
              </button>
            )}
            <button
              type="button"
              className="btn-danger"
              disabled={busy}
              onClick={() => void handleDestroy()}
            >
              <Power size={15} />
              {session.status === "waiting" ? "取消并销毁配对码" : "断开并销毁本次控制"}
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
              我是被控端（申请配对码）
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
              我是控制端（输入配对码）
            </button>
          </div>

          <label className="field">
            <span>本机显示名称</span>
            <input
              type="text"
              value={localAlias}
              onChange={(e) => setLocalAlias(e.target.value)}
              placeholder="例如 家里台式机"
            />
          </label>

          {roleTab === "host" ? (
            <div className="pairing-role-panel">
              <label className="checkbox-row">
                <input
                  type="checkbox"
                  checked={preferVirtualDisplay}
                  onChange={(e) => setPreferVirtualDisplay(e.target.checked)}
                />
                <span>关屏或无物理显示器时自动使用虚拟显示器</span>
              </label>
              <button
                type="button"
                className="btn-primary full-width"
                disabled={busy}
                onClick={() => void handleCreateCode()}
              >
                {busy ? "正在向服务器申请..." : "申请 6 位单次配对码"}
              </button>
            </div>
          ) : (
            <form onSubmit={handleJoinCode} className="pairing-role-panel">
              <label className="field">
                <span>输入对方提供的 6 位英文数字配对码</span>
                <input
                  type="text"
                  maxLength={8}
                  className="pairing-code-input"
                  placeholder="例如 A7K9P2"
                  value={joinCodeInput}
                  onChange={(e) =>
                    setJoinCodeInput(e.target.value.replace(/[^a-zA-Z0-9]/g, "").toUpperCase())
                  }
                  required
                />
              </label>
              <button type="submit" className="btn-primary full-width" disabled={busy}>
                {busy ? "正在配对建连..." : "立即配对并加入临时通道"}
              </button>
            </form>
          )}
        </div>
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
