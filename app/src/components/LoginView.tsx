import { useEffect, useState } from "react";
import { KeyRound, Link2, Mail, Monitor, ShieldCheck } from "lucide-react";
import { api } from "../tauriApi";
import type { DaemonStatus } from "../types";

interface LoginViewProps {
  defaultHostname: string;
  apiBaseUrl: string;
  daemonConnected: boolean;
  onSuccess: (status: DaemonStatus) => void;
  onEnterGuestPairing: () => void;
}

export function LoginView({
  defaultHostname,
  apiBaseUrl,
  daemonConnected,
  onSuccess,
  onEnterGuestPairing,
}: LoginViewProps) {
  const [tab, setTab] = useState<"otp" | "password">("otp");
  const [passwordMode, setPasswordMode] = useState<"login" | "register">("login");
  const [email, setEmail] = useState("");
  const [code, setCode] = useState("");
  const [password, setPassword] = useState("");
  const [deviceName, setDeviceName] = useState(defaultHostname);
  const [rememberAutoOnline, setRememberAutoOnline] = useState(true);
  const [cooldownUntil, setCooldownUntil] = useState<number | null>(null);
  const [cooldown, setCooldown] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [info, setInfo] = useState<string | null>(null);

  useEffect(() => {
    if (!deviceName && defaultHostname) {
      setDeviceName(defaultHostname);
    }
  }, [defaultHostname, deviceName]);

  useEffect(() => {
    if (!cooldownUntil) {
      setCooldown(0);
      return;
    }
    const updateRemaining = () => {
      const rem = Math.max(0, Math.ceil((cooldownUntil - Date.now()) / 1000));
      setCooldown(rem);
      if (rem === 0) {
        setCooldownUntil(null);
      }
    };
    updateRemaining();
    const timer = setInterval(updateRemaining, 500);
    return () => clearInterval(timer);
  }, [cooldownUntil]);

  async function handleSendOtp() {
    setError(null);
    setInfo(null);
    if (!email.trim()) {
      setError("请先输入邮箱地址");
      return;
    }
    setBusy(true);
    try {
      const res = await api.sendEmailOtp(email.trim());
      setCooldownUntil(Date.now() + (res.retry_after || 60) * 1000);
      if (res.dev_code) {
        setInfo(`开发模式验证码：${res.dev_code}（10 分钟内有效）`);
      } else {
        setInfo("6 位验证码已发送至你的邮箱，10 分钟内有效");
      }
    } catch (e) {
      const msg = String(e);
      const waitMatch = msg.match(/Please wait\s+(\d+)s/i);
      if (waitMatch) {
        const sec = Math.max(1, Number.parseInt(waitMatch[1], 10));
        setCooldownUntil(Date.now() + sec * 1000);
        setError(`发送过于频繁，请 ${sec} 秒后再试`);
      } else {
        setError(msg);
      }
    } finally {
      setBusy(false);
    }
  }

  async function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    setError(null);
    setInfo(null);
    setBusy(true);
    try {
      const alias = deviceName.trim() || null;
      let status: DaemonStatus;
      if (tab === "otp") {
        status = await api.loginWithOtp(email.trim(), code.trim(), alias);
      } else if (passwordMode === "login") {
        status = await api.loginWithPassword(email.trim(), password, alias);
      } else {
        status = await api.registerWithPassword(email.trim(), password, alias);
      }
      onSuccess(status);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="login-page">
      <div className="login-card">
        <div className="brand-header">
          <div className="brand-logo">
            <Monitor size={24} />
          </div>
          <div>
            <h1>FreeDesk</h1>
            <p className="muted">免费开源 · 高清低延迟 · 双向远程桌面</p>
          </div>
        </div>

        <div className="pill-tabs">
          <button
            type="button"
            className={tab === "otp" ? "active" : ""}
            onClick={() => {
              setTab("otp");
              setError(null);
            }}
          >
            <Mail size={15} />
            邮箱验证码登录
          </button>
          <button
            type="button"
            className={tab === "password" ? "active" : ""}
            onClick={() => {
              setTab("password");
              setError(null);
            }}
          >
            <KeyRound size={15} />
            密码登录 / 注册
          </button>
        </div>

        <form onSubmit={handleSubmit} className="login-form">
          <label className="field">
            <span>邮箱账号</span>
            <input
              type="email"
              placeholder="例如 name@qq.com"
              value={email}
              onChange={(e) => setEmail(e.target.value)}
              required
            />
          </label>

          {tab === "otp" ? (
            <label className="field">
              <span>6 位邮箱验证码</span>
              <div className="otp-row">
                <input
                  type="text"
                  inputMode="numeric"
                  maxLength={6}
                  placeholder="输入 6 位数字验证码"
                  value={code}
                  onChange={(e) => setCode(e.target.value.replace(/\D/g, ""))}
                  required
                />
                <button
                  type="button"
                  className="btn-secondary"
                  disabled={busy || cooldown > 0}
                  onClick={handleSendOtp}
                >
                  {cooldown > 0 ? `${cooldown}s 后重发` : "发送验证码"}
                </button>
              </div>
            </label>
          ) : (
            <>
              <div className="submode-row">
                <button
                  type="button"
                  className={`link-btn ${passwordMode === "login" ? "active" : ""}`}
                  onClick={() => setPasswordMode("login")}
                >
                  已有账号登录
                </button>
                <span className="muted">·</span>
                <button
                  type="button"
                  className={`link-btn ${passwordMode === "register" ? "active" : ""}`}
                  onClick={() => setPasswordMode("register")}
                >
                  注册新账号
                </button>
              </div>
              <label className="field">
                <span>密码（至少 8 位）</span>
                <input
                  type="password"
                  placeholder="输入密码"
                  minLength={8}
                  value={password}
                  onChange={(e) => setPassword(e.target.value)}
                  required
                />
              </label>
            </>
          )}

          <label className="field">
            <span>本机设备名称（方便家人识别）</span>
            <input
              type="text"
              placeholder="例如 书房台式机"
              value={deviceName}
              onChange={(e) => setDeviceName(e.target.value)}
            />
          </label>

          <label className="checkbox-row">
            <input
              type="checkbox"
              checked={rememberAutoOnline}
              onChange={(e) => setRememberAutoOnline(e.target.checked)}
            />
            <span>记住账号并开机自动上线（系统服务模式支持锁屏控制）</span>
          </label>

          {error && <div className="alert error">{error}</div>}
          {info && <div className="alert info">{info}</div>}

          <button type="submit" className="btn-primary full-width" disabled={busy}>
            {busy
              ? "正在连接..."
              : tab === "otp"
                ? "验证并登录（未注册将自动创建账号）"
                : passwordMode === "login"
                  ? "登录并上线"
                  : "注册并上线"}
          </button>
        </form>

        <div className="guest-entry-banner">
          <button
            type="button"
            className="btn-secondary full-width"
            onClick={onEnterGuestPairing}
          >
            <Link2 size={15} />
            无登录临时远控（6 位单次配对码）
          </button>
        </div>

        <div className="login-footer">
          <span className="inline-badge">
            <ShieldCheck size={14} />
            云端控制面：{apiBaseUrl}
          </span>
          <span className={`dot-label ${daemonConnected ? "online" : "warn"}`}>
            <i className="dot" />
            {daemonConnected ? "本地守护服务已连接" : "守护服务未启动（直连云端预览模式）"}
          </span>
        </div>
      </div>
    </div>
  );
}
