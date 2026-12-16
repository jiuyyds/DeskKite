import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { KeyRound, LogOut, Radio, RefreshCw } from "lucide-react";
import { SUPPORTED_LOCALES, useI18n, type LocaleCode } from "../i18n";
import { api } from "../tauriApi";
import type { DaemonStatus, UpdateStatus } from "../types";

interface SettingsViewProps {
  status: DaemonStatus;
  apiBaseUrl: string;
  onStatusChange: (next: DaemonStatus) => void;
  onLogout: () => Promise<void>;
}

export function SettingsView({
  status,
  apiBaseUrl,
  onStatusChange,
  onLogout,
}: SettingsViewProps) {
  const { locale, setLocale, t } = useI18n();
  const [updateInfo, setUpdateInfo] = useState<UpdateStatus | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [trayHidden, setTrayHidden] = useState(false);
  const [noticeHidden, setNoticeHidden] = useState(false);
  const [pwdOpen, setPwdOpen] = useState(false);
  const [pwdForgotMode, setPwdForgotMode] = useState(false);
  const [oldPwd, setOldPwd] = useState("");
  const [newPwd, setNewPwd] = useState("");
  const [confirmPwd, setConfirmPwd] = useState("");
  const [otpCode, setOtpCode] = useState("");
  const [otpCooldownUntil, setOtpCooldownUntil] = useState<number | null>(null);
  const [otpCooldown, setOtpCooldown] = useState(0);
  const [pwdBusy, setPwdBusy] = useState(false);
  const [pwdError, setPwdError] = useState<string | null>(null);
  const [pwdInfo, setPwdInfo] = useState<string | null>(null);

  const hasPassword = status.user?.has_password !== false;

  useEffect(() => {
    if (!otpCooldownUntil) {
      setOtpCooldown(0);
      return;
    }
    const tick = () => {
      const rem = Math.max(0, Math.ceil((otpCooldownUntil - Date.now()) / 1000));
      setOtpCooldown(rem);
      if (rem === 0) setOtpCooldownUntil(null);
    };
    tick();
    const timer = window.setInterval(tick, 500);
    return () => window.clearInterval(timer);
  }, [otpCooldownUntil]);

  async function handleSendPasswordOtp() {
    const email = status.user?.email;
    if (!email) return;
    setPwdError(null);
    setPwdInfo(null);
    setPwdBusy(true);
    try {
      const res = await api.sendEmailOtp(email);
      setOtpCooldownUntil(Date.now() + (res.retry_after || 60) * 1000);
      if (res.dev_code) {
        setPwdInfo(t("otpDev", { code: res.dev_code }));
      } else {
        setPwdInfo(t("otpSent"));
      }
    } catch (e) {
      const msg = String(e);
      const waitMatch = msg.match(/Please wait\s+(\d+)s/i);
      if (waitMatch) {
        const sec = Math.max(1, Number.parseInt(waitMatch[1], 10));
        setOtpCooldownUntil(Date.now() + sec * 1000);
        setPwdError(t("rateLimitedWait", { s: sec }));
      } else {
        setPwdError(msg);
      }
    } finally {
      setPwdBusy(false);
    }
  }

  async function handlePasswordSubmit(e: React.FormEvent) {
    e.preventDefault();
    setPwdError(null);
    setPwdInfo(null);
    if (newPwd.length < 8) {
      setPwdError(t("pwdTooShort"));
      return;
    }
    if (newPwd !== confirmPwd) {
      setPwdError(t("pwdMismatch"));
      return;
    }
    setPwdBusy(true);
    try {
      if (!hasPassword) {
        const nextStatus = await api.setPasswordWithOtp(otpCode.trim(), newPwd);
        onStatusChange(nextStatus);
        setPwdInfo(t("pwdSetSuccess"));
        setOtpCode("");
        setNewPwd("");
        setConfirmPwd("");
      } else if (pwdForgotMode) {
        const email = status.user?.email ?? "";
        await api.resetPasswordWithOtp(email, otpCode.trim(), newPwd);
        setPwdInfo(t("pwdChangeSuccess"));
        setOtpCode("");
        setNewPwd("");
        setConfirmPwd("");
        setPwdForgotMode(false);
      } else {
        await api.changePassword(oldPwd, newPwd);
        setPwdInfo(t("pwdChangeSuccess"));
        setOldPwd("");
        setNewPwd("");
        setConfirmPwd("");
      }
    } catch (err) {
      setPwdError(String(err));
    } finally {
      setPwdBusy(false);
    }
  }

  useEffect(() => {
    let active = true;
    api
      .getTrayHidden()
      .then((hidden) => {
        if (active) setTrayHidden(hidden);
      })
      .catch(() => {});
    api
      .getControlledNoticeHidden()
      .then((hidden) => {
        if (active) setNoticeHidden(hidden);
      })
      .catch(() => {});

    let unlistenTray: (() => void) | null = null;
    let unlistenNotice: (() => void) | null = null;
    void listen<boolean>("tray-hidden-changed", (event) => {
      if (active) setTrayHidden(Boolean(event.payload));
    })
      .then((fn) => {
        if (active) {
          unlistenTray = fn;
        } else {
          fn();
        }
      })
      .catch(() => {});
    void listen<boolean>("controlled-notice-hidden-changed", (event) => {
      if (active) setNoticeHidden(Boolean(event.payload));
    })
      .then((fn) => {
        if (active) {
          unlistenNotice = fn;
        } else {
          fn();
        }
      })
      .catch(() => {});

    return () => {
      active = false;
      if (unlistenTray) unlistenTray();
      if (unlistenNotice) unlistenNotice();
    };
  }, []);

  useEffect(() => {
    let active = true;
    const load = () => {
      api
        .getUpdateStatus()
        .then((u) => {
          if (active) setUpdateInfo(u);
        })
        .catch(() => {});
    };
    load();
    const timer = window.setInterval(load, 5000);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, []);

  async function handleCheckUpdate() {
    setCheckingUpdate(true);
    try {
      const next = await api.checkUpdateNow();
      setUpdateInfo(next);
    } catch (e) {
      setUpdateInfo((prev) =>
        prev
          ? { ...prev, state: "error", last_error: String(e) }
          : {
              current_version: "0.2.1",
              current_build: 0,
              auto_update_enabled: false,
              push_connected: false,
              state: "error",
              latest_version: null,
              latest_build: null,
              latest_notes: null,
              last_checked_at: null,
              last_error: String(e),
            },
      );
    } finally {
      setCheckingUpdate(false);
    }
  }

  function renderUpdateStateText(info: UpdateStatus | null): string {
    if (!info) return t("updateStateUpToDate");
    const ver = info.latest_version ?? info.current_version;
    switch (info.state) {
      case "downloading":
        return t("updateStateDownloading", { ver });
      case "waiting_idle":
        return t("updateStateWaitingIdle", { ver });
      case "applying":
        return t("updateStateApplying", { ver });
      case "error":
        return t("updateStateError", { err: info.last_error ?? "unknown" });
      case "checking":
        return t("updateCheckingBtn");
      case "available_manual":
        return `v${ver} (Build ${info.latest_build ?? 0})`;
      default:
        return t("updateStateUpToDate");
    }
  }

  async function toggleKeepAwake(enabled: boolean) {
    onStatusChange({ ...status, keep_awake: enabled });
    await api.setKeepAwake(enabled);
  }

  async function toggleHideTray(hidden: boolean) {
    setTrayHidden(hidden);
    try {
      const next = await api.setTrayHidden(hidden);
      setTrayHidden(next);
    } catch {
      setTrayHidden(!hidden);
    }
  }

  async function toggleHideNotice(hidden: boolean) {
    setNoticeHidden(hidden);
    try {
      const next = await api.setControlledNoticeHidden(hidden);
      setNoticeHidden(next);
    } catch {
      setNoticeHidden(!hidden);
    }
  }

  async function toggleVirtualDisplay(prefer: boolean) {
    onStatusChange({ ...status, prefer_virtual_display: prefer });
    await api.setPreferVirtualDisplay(prefer);
  }

  async function toggleLanDiscoverable(enabled: boolean) {
    onStatusChange({ ...status, lan_discoverable: enabled });
    await api.setLanDiscoverable(enabled);
  }

  return (
    <div className="settings-page">
      <h2>{t("settingsTitle")}</h2>

      <section className="settings-group">
        <h3>{t("sectionGeneral")}</h3>
        <div className="setting-item">
          <div>
            <strong>{t("languageTitle")}</strong>
            <p className="muted small">{t("languageDesc")}</p>
          </div>
          <select
            className="lang-select"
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
        <div className="setting-item">
          <div>
            <strong>{t("autoStartTitle")}</strong>
            <p className="muted small">{t("autoStartDesc")}</p>
          </div>
          <span className="pill-static">{t("autoStartBadge")}</span>
        </div>
        <div className="setting-item">
          <div>
            <strong>{t("keepAwakeTitle")}</strong>
            <p className="muted small">{t("keepAwakeDesc")}</p>
          </div>
          <input
            type="checkbox"
            className="toggle-switch"
            checked={status.keep_awake}
            onChange={(e) => void toggleKeepAwake(e.target.checked)}
          />
        </div>
        <div className="setting-item">
          <div>
            <strong>{t("hideTrayTitle")}</strong>
            <p className="muted small">{t("hideTrayDesc")}</p>
          </div>
          <input
            type="checkbox"
            className="toggle-switch"
            checked={trayHidden}
            onChange={(e) => void toggleHideTray(e.target.checked)}
          />
        </div>
        <div className="setting-item">
          <div>
            <strong>{t("hideNoticeTitle")}</strong>
            <p className="muted small">{t("hideNoticeDesc")}</p>
          </div>
          <input
            type="checkbox"
            className="toggle-switch"
            checked={noticeHidden}
            onChange={(e) => void toggleHideNotice(e.target.checked)}
          />
        </div>
      </section>

      <section className="settings-group">
        <h3>{t("sectionDisplay")}</h3>
        <div className="setting-item">
          <div>
            <strong>{t("adaptiveTitle")}</strong>
            <p className="muted small">{t("adaptiveDesc")}</p>
          </div>
          <span className="pill-static">{t("adaptiveBadge")}</span>
        </div>
        <div className="setting-item">
          <div>
            <strong>{t("autoVirtualTitle")}</strong>
            <p className="muted small">{t("autoVirtualDesc")}</p>
          </div>
          <span className="pill-static">{t("autoVirtualBadge")}</span>
        </div>
        <div className="setting-item">
          <div>
            <strong>{t("forceVirtualTitle")}</strong>
            <p className="muted small">{t("forceVirtualDesc")}</p>
          </div>
          <input
            type="checkbox"
            className="toggle-switch"
            checked={status.prefer_virtual_display}
            onChange={(e) => void toggleVirtualDisplay(e.target.checked)}
          />
        </div>
        <div className="setting-item">
          <div>
            <strong>{t("audioTitle")}</strong>
            <p className="muted small">{t("audioDesc")}</p>
          </div>
          <span className="pill-static">{t("audioBadge")}</span>
        </div>
        <div className="setting-item">
          <div>
            <strong>{t("lanDiscoverableTitle")}</strong>
            <p className="muted small">{t("lanDiscoverableDesc")}</p>
          </div>
          <input
            type="checkbox"
            className="toggle-switch"
            checked={status.lan_discoverable ?? true}
            onChange={(e) => void toggleLanDiscoverable(e.target.checked)}
          />
        </div>
      </section>

      <section className="settings-group">
        <h3>{t("updateSectionTitle")}</h3>
        <div className="setting-item">
          <div>
            <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
              <strong>
                {t("updateVersionLine", {
                  ver: updateInfo?.current_version ?? "0.2.1",
                  build: updateInfo?.current_build ?? 0,
                })}
              </strong>
              <span className={updateInfo?.push_connected ? "badge ok" : "pill-static"}>
                <Radio size={12} style={{ verticalAlign: "-1px", marginRight: 4 }} />
                {updateInfo?.push_connected ? t("updatePushOnline") : t("updatePushOffline")}
              </span>
            </div>
            <p className="muted small" style={{ marginTop: 4 }}>
              {renderUpdateStateText(updateInfo)}
              {updateInfo?.latest_notes ? ` · ${updateInfo.latest_notes}` : ""}
            </p>
          </div>
          <button
            type="button"
            className="btn-secondary"
            disabled={checkingUpdate}
            onClick={() => void handleCheckUpdate()}
          >
            <RefreshCw size={14} className={checkingUpdate ? "spin" : ""} />
            {checkingUpdate ? t("updateCheckingBtn") : t("updateCheckBtn")}
          </button>
        </div>
      </section>

      <section className="settings-group">
        <h3>{t("sectionAccount")}</h3>
        <div className="setting-item">
          <div>
            <strong>{t("currentAccount")}</strong>
            <p className="muted small">
              {status.user?.email} · {t("cloudEndpoint")} {apiBaseUrl}
            </p>
          </div>
          <button type="button" className="btn-danger" onClick={() => void onLogout()}>
            <LogOut size={15} />
            {t("logout")}
          </button>
        </div>

        <div className="setting-item" style={{ flexDirection: "column", alignItems: "stretch", gap: 12 }}>
          <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 12 }}>
            <div>
              <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                <strong>{t("pwdSectionTitle")}</strong>
                <span className={hasPassword ? "badge ok" : "badge warn"}>
                  {hasPassword ? t("pwdConfiguredBadge") : t("pwdNotSetBadge")}
                </span>
              </div>
              <p className="muted small" style={{ marginTop: 4 }}>
                {hasPassword ? t("pwdChangeDesc") : t("pwdSetDesc")}
              </p>
            </div>
            <button
              type="button"
              className="btn-secondary"
              onClick={() => {
                setPwdOpen((v) => !v);
                setPwdError(null);
                setPwdInfo(null);
              }}
            >
              <KeyRound size={14} />
              {hasPassword ? t("pwdChangeBtn") : t("pwdSetBtn")}
            </button>
          </div>

          {pwdOpen && (
            <form
              onSubmit={(e) => void handlePasswordSubmit(e)}
              style={{
                display: "flex",
                flexDirection: "column",
                gap: 10,
                paddingTop: 10,
                borderTop: "1px solid var(--border-color, rgba(128,128,128,0.18))",
              }}
            >
              {!hasPassword || pwdForgotMode ? (
                <label className="field">
                  <span>{t("otpLabel")}</span>
                  <div className="otp-row">
                    <input
                      type="text"
                      inputMode="numeric"
                      maxLength={6}
                      placeholder={t("otpPlaceholder")}
                      value={otpCode}
                      onChange={(e) => setOtpCode(e.target.value.replace(/\D/g, ""))}
                      required
                    />
                    <button
                      type="button"
                      className="btn-secondary"
                      disabled={pwdBusy || otpCooldown > 0}
                      onClick={() => void handleSendPasswordOtp()}
                    >
                      {otpCooldown > 0 ? t("resendIn", { s: otpCooldown }) : t("sendOtp")}
                    </button>
                  </div>
                </label>
              ) : (
                <label className="field">
                  <span>{t("pwdOldLabel")}</span>
                  <input
                    type="password"
                    placeholder={t("pwdOldPlaceholder")}
                    value={oldPwd}
                    onChange={(e) => setOldPwd(e.target.value)}
                    required
                  />
                </label>
              )}

              <label className="field">
                <span>{t("pwdNewLabel")}</span>
                <input
                  type="password"
                  placeholder={t("pwdNewPlaceholder")}
                  minLength={8}
                  value={newPwd}
                  onChange={(e) => setNewPwd(e.target.value)}
                  required
                />
              </label>

              <label className="field">
                <span>{t("pwdConfirmLabel")}</span>
                <input
                  type="password"
                  placeholder={t("pwdConfirmPlaceholder")}
                  minLength={8}
                  value={confirmPwd}
                  onChange={(e) => setConfirmPwd(e.target.value)}
                  required
                />
              </label>

              {pwdError && <div className="alert error">{pwdError}</div>}
              {pwdInfo && <div className="alert info">{pwdInfo}</div>}

              <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 12, flexWrap: "wrap" }}>
                {hasPassword ? (
                  <button
                    type="button"
                    className="link-btn"
                    onClick={() => {
                      setPwdForgotMode((v) => !v);
                      setPwdError(null);
                      setPwdInfo(null);
                    }}
                  >
                    {pwdForgotMode ? t("pwdBackToChange") : t("pwdForgotLink")}
                  </button>
                ) : (
                  <span />
                )}
                <button type="submit" className="btn-primary" disabled={pwdBusy}>
                  {pwdBusy
                    ? t("connecting")
                    : !hasPassword
                      ? t("pwdSetBtn")
                      : pwdForgotMode
                        ? t("pwdResetBtn")
                        : t("pwdChangeBtn")}
                </button>
              </div>
            </form>
          )}
        </div>
      </section>
    </div>
  );
}
