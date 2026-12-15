import { useEffect } from "react";
import { ShieldCheck, X } from "lucide-react";
import { useI18n } from "../i18n";
import { api } from "../tauriApi";

export function ControlledNotice() {
  const { t } = useI18n();
  const params = new URLSearchParams(window.location.hash.split("?")[1] ?? "");
  const controller = params.get("controller") || t("otherDevice");

  useEffect(() => {
    let closed = false;
    const timer = setInterval(async () => {
      try {
        const b = await api.getBootstrap();
        if (!closed && (!b.status.active_controlled_by || b.status.active_controlling)) {
          closed = true;
          await api.closeCurrentWindow();
        }
      } catch {}
    }, 1500);
    return () => {
      closed = true;
      clearInterval(timer);
    };
  }, []);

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
