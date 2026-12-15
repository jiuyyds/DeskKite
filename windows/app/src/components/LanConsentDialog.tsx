import { useEffect, useState } from "react";
import { ShieldAlert, Check, X } from "lucide-react";
import { useI18n } from "../i18n";
import { api } from "../tauriApi";

export function LanConsentDialog() {
  const { t } = useI18n();
  const params = new URLSearchParams(window.location.hash.split("?")[1] ?? "");
  const requestId = params.get("requestId") || "";
  const controllerName = params.get("name") || t("otherDevice");
  const controllerIp = params.get("ip") || "-";
  const expiresAtMs = Number(params.get("expiresAt") || 0);

  const [remainingSec, setRemainingSec] = useState(() =>
    expiresAtMs > 0 ? Math.max(0, Math.ceil((expiresAtMs - Date.now()) / 1000)) : 45,
  );
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let closed = false;

    const countdownTimer = window.setInterval(() => {
      if (expiresAtMs > 0) {
        const next = Math.max(0, Math.ceil((expiresAtMs - Date.now()) / 1000));
        setRemainingSec(next);
        if (next === 0 && !closed) {
          closed = true;
          void api.closeCurrentWindow();
        }
      }
    }, 500);

    const statusTimer = window.setInterval(async () => {
      try {
        const b = await api.getBootstrap();
        const pending = b.status.pending_lan_request;
        if (!closed && (!pending || (requestId && pending.request_id !== requestId))) {
          closed = true;
          await api.closeCurrentWindow();
        }
      } catch {
        // ignore transient poll failures
      }
    }, 1000);

    return () => {
      closed = true;
      window.clearInterval(countdownTimer);
      window.clearInterval(statusTimer);
    };
  }, [expiresAtMs, requestId]);

  async function handleRespond(approve: boolean) {
    if (!requestId || busy) return;
    setBusy(true);
    try {
      await api.respondLanRequest(requestId, approve);
    } catch {
      // request may already be expired/cancelled
    } finally {
      await api.closeCurrentWindow();
    }
  }

  return (
    <div className="lan-consent-card">
      <div className="lan-consent-head" data-tauri-drag-region>
        <div className="lan-consent-title">
          <ShieldAlert size={18} className="lan-consent-icon" />
          <strong>{t("lanConsentTitle")}</strong>
        </div>
        <span className="lan-consent-timer">{t("lanConsentCountdown", { s: remainingSec })}</span>
      </div>

      <div className="lan-consent-body">
        <p className="lan-consent-desc">
          {t("lanConsentBody", { name: controllerName, ip: controllerIp })}
        </p>
        <p className="muted small">{t("lanConsentSecurityNote")}</p>
      </div>

      <div className="lan-consent-actions">
        <button
          type="button"
          className="btn-secondary"
          disabled={busy}
          onClick={() => void handleRespond(false)}
        >
          <X size={15} />
          {t("lanConsentReject")}
        </button>
        <button
          type="button"
          className="btn-primary"
          disabled={busy}
          onClick={() => void handleRespond(true)}
        >
          <Check size={15} />
          {t("lanConsentApprove")}
        </button>
      </div>
    </div>
  );
}
