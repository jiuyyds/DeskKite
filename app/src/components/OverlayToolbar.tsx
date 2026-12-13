import { useState } from "react";
import { Activity, Command, Power, Volume2, VolumeX } from "lucide-react";
import { api } from "../tauriApi";
import type { QualityMode } from "../types";

export function OverlayToolbar() {
  const params = new URLSearchParams(window.location.hash.split("?")[1] ?? "");
  const targetName = params.get("target") || "远程电脑";
  const [quality, setQuality] = useState<QualityMode>("auto");
  const [tierLabel, setTierLabel] = useState("自适应");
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
        <option value="auto">自动画质</option>
        <option value="ultra">原画</option>
        <option value="high">高清</option>
        <option value="balanced">均衡</option>
        <option value="smooth">流畅</option>
      </select>
      <button type="button" className="toolbar-btn" title="发送 Ctrl+Alt+Del">
        <Command size={13} />
        Ctrl+Alt+Del
      </button>
      <button
        type="button"
        className="toolbar-btn"
        title={muted ? "开启声音" : "静音"}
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
        断开
      </button>
    </div>
  );
}
