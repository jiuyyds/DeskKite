import { useEffect, useState } from "react";
import { AlertTriangle, KeyRound, Link2, Mail, Monitor, ShieldCheck } from "lucide-react";
import appIcon from "../assets/app-icon.png";
import { SUPPORTED_LOCALES, useI18n, type LocaleCode } from "../i18n";
import { api } from "../tauriApi";
import type { DaemonStatus, DeviceRecord, LoginOutcome } from "../types";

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
  const { locale, setLocale, t } = useI18n();
  const [tab, setTab] = useState<"otp" | "password">("otp");
  const [passwordMode, setPasswordMode] = useState<"login" | "register" | "reset">("login");
  const [email, setEmail] = useState("");
  const [code, setCode] = useState("");
  const [password, setPassword] = useState("");
  const [confirmPassword, setConfirmPassword] = useState("");
  const [deviceName, setDeviceName] = useState(defaultHostname);
  const [rememberAutoOnline, setRememberAutoOnline] = useState(true);
  const [cooldownUntil, setCooldownUntil] = useState<number | null>(null);
  const [cooldown, setCooldown] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [info, setInfo] = useState<string | null>(null);
  const [evictionState, setEvictionState] = useState<{
    maxDevices: number;
    message: string;
    devices: DeviceRecord[];
    selectedId: string;
  } | null>(null);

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
      setError(t("enterEmailFirst"));
      return;
    }
    setBusy(true);
    try {
      const res = await api.sendEmailOtp(email.trim());
      setCooldownUntil(Date.now() + (res.retry_after || 60) * 1000);
      if (res.dev_code) {
        setInfo(t("otpDev", { code: res.dev_code }));
      } else {
        setInfo(t("otpSent"));
      }
    } catch (e) {
      const msg = String(e);
      const waitMatch = msg.match(/Please wait\s+(\d+)s/i);
      if (waitMatch) {
        const sec = Math.max(1, Number.parseInt(waitMatch[1], 10));
        setCooldownUntil(Date.now() + sec * 1000);
        setError(t("rateLimitedWait", { s: sec }));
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
      if (tab === "password" && passwordMode === "reset") {
        if (password.length < 8) {
          setError(t("pwdTooShort"));
          return;
        }
        if (password !== confirmPassword) {
          setError(t("pwdMismatch"));
          return;
        }
        await api.resetPasswordWithOtp(email.trim(), code.trim(), password);
        setInfo(t("pwdResetSuccess"));
        setCode("");
        setConfirmPassword("");
        setPasswordMode("login");
        return;
      }
      let outcome: LoginOutcome;
      if (tab === "otp") {
        outcome = await api.loginWithOtp(email.trim(), code.trim(), alias);
      } else if (passwordMode === "login") {
        outcome = await api.loginWithPassword(email.trim(), password, alias);
      } else {
        outcome = await api.registerWithPassword(email.trim(), password, alias);
      }
      if (outcome.outcome === "device_limit_reached") {
        setEvictionState({
          maxDevices: outcome.max_devices,
          message: outcome.message,
          devices: outcome.devices,
          selectedId: outcome.devices[outcome.devices.length - 1]?.id ?? "",
        });
        return;
      }
      onSuccess(outcome.status);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleConfirmEviction() {
    if (!evictionState?.selectedId) return;
    setError(null);
    setBusy(true);
    try {
      const alias = deviceName.trim() || null;
      const status = await api.completeLoginWithEviction(evictionState.selectedId, alias);
      setEvictionState(null);
      onSuccess(status);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleCancelEviction() {
    setEvictionState(null);
    setError(null);
    try {
      await api.cancelPendingLogin();
    } catch {}
  }

  return (
    <div className="login-page">
      <div className="login-card">
        <div className="brand-header">
          <img src={appIcon} alt="SteedDesk" className="brand-logo-img" />
          <div className="brand-copy">
            <h1>SteedDesk</h1>
            <p className="muted">{t("tagline")}</p>
          </div>
          <select
            className="lang-select"
            aria-label="Language"
            value={locale}
            onChange={(e) => setLocale(e.target.value as LocaleCode)}
          >
            {SUPPORTED_LOCALES.map((item) => (
              <option key={item.code} value={item.code}>
                {item.label}
              </option>
            ))}
          </select>
        </div>

        {evictionState ? (
          <div className="eviction-panel panel-fade">
            <div className="eviction-head">
              <AlertTriangle size={18} />
              <div>
                <strong>{t("deviceLimitTitle", { max: evictionState.maxDevices })}</strong>
                <p className="muted small">{t("deviceLimitDesc", { max: evictionState.maxDevices })}</p>
              </div>
            </div>

            <div className="eviction-list">
              {evictionState.devices.map((dev, idx) => {
                const selected = evictionState.selectedId === dev.id;
                const nowSec = Math.floor(Date.now() / 1000);
                const online = !dev.is_offline && nowSec - dev.last_seen_at <= 300;
                return (
                  <button
                    key={dev.id}
                    type="button"
                    className={`eviction-item ${selected ? "selected" : ""}`}
                    onClick={() =>
                      setEvictionState((prev) => (prev ? { ...prev, selectedId: dev.id } : null))
                    }
                  >
                    <span className="slot-badge">#{idx + 1}</span>
                    <Monitor size={15} className="eviction-icon" />
                    <div className="eviction-meta">
                      <strong>{dev.device_name}</strong>
                      <span className="muted small">
                        {dev.hostname} · {dev.os}
                      </span>
                    </div>
                    <span className={`dot-label ${online ? "online" : "offline"}`}>
                      <i className="dot" />
                      {online ? t("online") : t("offline")}
                    </span>
                  </button>
                );
              })}
            </div>

            {error && <div className="alert error">{error}</div>}

            <div className="eviction-actions">
              <button
                type="button"
                className="btn-secondary"
                disabled={busy}
                onClick={() => void handleCancelEviction()}
              >
                {t("evictionCancel")}
              </button>
              <button
                type="button"
                className="btn-danger"
                disabled={busy || !evictionState.selectedId}
                onClick={() => void handleConfirmEviction()}
              >
                {busy ? t("connecting") : t("evictionConfirm")}
              </button>
            </div>
          </div>
        ) : (
        <>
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
            {t("tabOtp")}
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
            {t("tabPassword")}
          </button>
        </div>

        <form onSubmit={handleSubmit} className="login-form">
          <label className="field">
            <span>{t("emailLabel")}</span>
            <input
              type="email"
              placeholder={t("emailPlaceholder")}
              value={email}
              onChange={(e) => setEmail(e.target.value)}
              required
            />
          </label>

          {tab === "otp" ? (
            <div key="otp" className="panel-fade">
              <label className="field">
                <span>{t("otpLabel")}</span>
                <div className="otp-row">
                  <input
                    type="text"
                    inputMode="numeric"
                    maxLength={6}
                    placeholder={t("otpPlaceholder")}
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
                    {cooldown > 0 ? t("resendIn", { s: cooldown }) : t("sendOtp")}
                  </button>
                </div>
              </label>
            </div>
          ) : (
            <div key="password" className="panel-fade panel-stack">
              <div className="submode-row">
                <button
                  type="button"
                  className={`link-btn ${passwordMode === "login" ? "active" : ""}`}
                  onClick={() => {
                    setPasswordMode("login");
                    setError(null);
                  }}
                >
                  {t("pwdLogin")}
                </button>
                <span className="muted">·</span>
                <button
                  type="button"
                  className={`link-btn ${passwordMode === "register" ? "active" : ""}`}
                  onClick={() => {
                    setPasswordMode("register");
                    setError(null);
                  }}
                >
                  {t("pwdRegister")}
                </button>
                <span className="muted">·</span>
                <button
                  type="button"
                  className={`link-btn ${passwordMode === "reset" ? "active" : ""}`}
                  onClick={() => {
                    setPasswordMode("reset");
                    setError(null);
                    setInfo(null);
                  }}
                >
                  {t("pwdForgot")}
                </button>
              </div>
              {passwordMode === "reset" && (
                <label className="field">
                  <span>{t("otpLabel")}</span>
                  <div className="otp-row">
                    <input
                      type="text"
                      inputMode="numeric"
                      maxLength={6}
                      placeholder={t("otpPlaceholder")}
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
                      {cooldown > 0 ? t("resendIn", { s: cooldown }) : t("sendOtp")}
                    </button>
                  </div>
                </label>
              )}
              <label className="field">
                <span>{passwordMode === "reset" ? t("pwdNewLabel") : t("pwdLabel")}</span>
                <input
                  type="password"
                  placeholder={passwordMode === "reset" ? t("pwdNewPlaceholder") : t("pwdPlaceholder")}
                  minLength={8}
                  value={password}
                  onChange={(e) => setPassword(e.target.value)}
                  required
                />
              </label>
              {passwordMode === "reset" && (
                <label className="field">
                  <span>{t("pwdConfirmLabel")}</span>
                  <input
                    type="password"
                    placeholder={t("pwdConfirmPlaceholder")}
                    minLength={8}
                    value={confirmPassword}
                    onChange={(e) => setConfirmPassword(e.target.value)}
                    required
                  />
                </label>
              )}
            </div>
          )}

          {!(tab === "password" && passwordMode === "reset") && (
            <>
              <label className="field">
                <span>{t("deviceNameLabel")}</span>
                <input
                  type="text"
                  placeholder={t("deviceNamePlaceholder")}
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
                <span>{t("rememberAutoOnline")}</span>
              </label>
            </>
          )}

          {error && <div className="alert error">{error}</div>}
          {info && <div className="alert info">{info}</div>}

          <button type="submit" className="btn-primary full-width" disabled={busy}>
            {busy
              ? t("connecting")
              : tab === "otp"
                ? t("verifyAndLogin")
                : passwordMode === "login"
                  ? t("loginAndOnline")
                  : passwordMode === "register"
                    ? t("registerAndOnline")
                    : t("pwdResetBtn")}
          </button>
        </form>

        <div className="guest-entry-banner">
          <button
            type="button"
            className="btn-secondary full-width"
            onClick={onEnterGuestPairing}
          >
            <Link2 size={15} />
            {t("guestPairingBtn")}
          </button>
        </div>
        </>
        )}

        <div className="login-footer">
          <span className="inline-badge">
            <ShieldCheck size={14} />
            {t("cloudControlPlane")}
            {apiBaseUrl}
          </span>
          <span className={`dot-label ${daemonConnected ? "online" : "warn"}`}>
            <i className="dot" />
            {daemonConnected ? t("daemonConnected") : t("daemonDisconnected")}
          </span>
        </div>
      </div>
    </div>
  );
}
