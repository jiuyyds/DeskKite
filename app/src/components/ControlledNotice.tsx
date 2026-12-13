import { ShieldCheck, X } from "lucide-react";
import { useI18n } from "../i18n";
import { api } from "../tauriApi";

export function ControlledNotice() {
  const { t } = useI18n();
  const params = new URLSearchParams(window.location.hash.split("?")[1] ?? "");
  const controller = params.get("controller") || t("otherDevice");

  async function handleDisconnect() {
    await api.disconnectSession();
    await api.closeCurrentWindow();
  }

  return (
    <div className="controlled-notice" data-tauri-drag-region>
      <ShieldCheck size={16} className="notice-icon" />
      <span>{t("controlledBanner", { name: controller })}</span>
      <button
        type="button"
        className="notice-disconnect"
        onClick={() => void handleDisconnect()}
      >
        <X size={13} />
        {t("oneClickDisconnect")}
      </button>
    </div>
  );
}
