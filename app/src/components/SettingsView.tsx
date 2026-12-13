import { LogOut } from "lucide-react";
import { SUPPORTED_LOCALES, useI18n, type LocaleCode } from "../i18n";
import { api } from "../tauriApi";
import type { DaemonStatus } from "../types";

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

  async function toggleKeepAwake(enabled: boolean) {
    onStatusChange({ ...status, keep_awake: enabled });
    await api.setKeepAwake(enabled);
  }

  async function toggleVirtualDisplay(prefer: boolean) {
    onStatusChange({ ...status, prefer_virtual_display: prefer });
    await api.setPreferVirtualDisplay(prefer);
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
      </section>
    </div>
  );
}
