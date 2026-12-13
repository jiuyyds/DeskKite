import { ShieldCheck, X } from "lucide-react";
import { api } from "../tauriApi";

export function ControlledNotice() {
  const params = new URLSearchParams(window.location.hash.split("?")[1] ?? "");
  const controller = params.get("controller") || "另一台设备";

  async function handleDisconnect() {
    await api.disconnectSession();
    await api.closeCurrentWindow();
  }

  return (
    <div className="controlled-notice" data-tauri-drag-region>
      <ShieldCheck size={16} className="notice-icon" />
      <span>
        正在被 <strong>{controller}</strong> 远程控制（本地可随时操作）
      </span>
      <button
        type="button"
        className="notice-disconnect"
        onClick={() => void handleDisconnect()}
      >
        <X size={13} />
        一键断开
      </button>
    </div>
  );
}
