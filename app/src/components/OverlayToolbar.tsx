import { useState } from "react";
import { Activity, Command, Power, Volume2, VolumeX } from "lucide-react";
import { useI18n } from "../i18n";
import { api } from "../tauriApi";
import type { QualityMode } from "../types";

export function OverlayToolbar() {
  const { t } = useI18n();
  const params = new URLSearchParams(window.location.hash.split("?")[1] ?? "");
  const targetName = params.get("target") || t("defaultTarget");
  const [quality, setQuality] = useState<QualityMode>("auto");
  const [tierLabel, setTierLabel] = useState(t("adaptiveLabel"));
  const [muted, setMuted] = useState(false);

  async function handleQualityChange(mode: QualityMode) {
    setQuality(mode);
    try {
      const tier = await api.switchStreamQuality(mode);
      setTierLabel(`${tier.fps}fps`);
    } catch {
      // Ignore if previewing toolbar without active stream
    }
  }

  async function handleDisconnect() {
    await api.disconnectSession();
    await api.closeCurrentWindow();
  }

  return (
    <div className="overlay-toolbar" data-tauri-drag-region>
      <span className="toolbar-title" data-tauri-drag-region>
        {targetName}
      </span>
      <span className="toolbar-stat">
        <Activity size={13} />
        {tierLabel}
      </span>
      <select
        className="toolbar-select"
        value={quality}
        onChange={(e) => void handleQualityChange(e.target.value as QualityMode)}
      >
        <option value="auto">{t("qualityAuto")}</option>
        <option value="ultra">{t("qualityUltra")}</option>
        <option value="high">{t("qualityHigh")}</option>
        <option value="balanced">{t("qualityBalanced")}</option>
        <option value="smooth">{t("qualitySmooth")}</option>
      </select>
      <button type="button" className="toolbar-btn" title={t("sendCad")}>
        <Command size={13} />
        Ctrl+Alt+Del
      </button>
      <button
        type="button"
        className="toolbar-btn"
        title={muted ? t("unmute") : t("mute")}
        onClick={() => setMuted((m) => !m)}
      >
        {muted ? <VolumeX size={13} /> : <Volume2 size={13} />}
      </button>
      <button
        type="button"
        className="toolbar-btn danger"
        onClick={() => void handleDisconnect()}
      >
        <Power size={13} />
        {t("disconnect")}
      </button>
    </div>
  );
}
