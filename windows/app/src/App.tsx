import { useCallback, useEffect, useRef, useState } from "react";
import { Link2, Monitor, Settings } from "lucide-react";
import appIcon from "./assets/app-icon.png";
import { ControlledNotice } from "./components/ControlledNotice";
import { DashboardView } from "./components/DashboardView";
import { LanConsentDialog } from "./components/LanConsentDialog";
import { LoginView } from "./components/LoginView";
import { OverlayToolbar } from "./components/OverlayToolbar";
import { RemoteViewer } from "./components/RemoteViewer";
import { SettingsView } from "./components/SettingsView";
import { TempPairingView } from "./components/TempPairingView";
import { useI18n } from "./i18n";
import { api } from "./tauriApi";
import type { AppBootstrapState, DaemonStatus, DeviceRecord } from "./types";

export function App() {
  const hash = window.location.hash;
  if (hash.startsWith("#viewer")) {
    return <RemoteViewer />;
  }
  if (hash.startsWith("#toolbar")) {
    return <OverlayToolbar />;
  }
  if (hash.startsWith("#controlled-notice")) {
    return <ControlledNotice />;
  }
  if (hash.startsWith("#lan-consent")) {
    return <LanConsentDialog />;
  }
  return <MainApp />;
}

function MainApp() {
  const { t } = useI18n();
  const [boot, setBoot] = useState<AppBootstrapState | null>(null);
  const [devices, setDevices] = useState<DeviceRecord[]>([]);
  const [activeTab, setActiveTab] = useState<"devices" | "pairing" | "settings">("devices");
  const [guestPairing, setGuestPairing] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const lastNoticedController = useRef<string | null>(null);
  const lastConsentReqId = useRef<string | null>(null);
  const lastTrayStateRef = useRef<"standing" | "rearing" | "galloping" | null>(null);
  const wasLoggedInRef = useRef<boolean>(false);
  const pipeMissCountRef = useRef<number>(0);

  const applyBootstrap = useCallback((b: AppBootstrapState) => {
    if (b.daemon_connected) {
      pipeMissCountRef.current = 0;
      setBoot(b);
      return;
    }
    setBoot((prev) => {
      if (prev?.daemon_connected) {
        pipeMissCountRef.current += 1;
        if (pipeMissCountRef.current < 3) {
          return prev;
        }
      }
      return b;
    });
  }, []);

  const loadAll = useCallback(async () => {
    try {
      const b = await api.getBootstrap();
      applyBootstrap(b);
      if (b.daemon_connected && b.status.logged_in) {
        const list = await api.listDevices();
        setDevices(list);
      } else if (b.daemon_connected && !b.status.logged_in) {
        setDevices([]);
      }
      setLoadError(null);
    } catch (e) {
      setLoadError(String(e));
    }
  }, [applyBootstrap]);

  useEffect(() => {
    void loadAll();
    const deviceTimer = setInterval(() => {
      // Skip cloud device-list polling while the window is hidden in the system tray
      // to avoid unnecessary D1 reads; refresh immediately when brought back to foreground.
      if (document.hidden) return;
      void loadAll();
    }, 45_000);
    const onVisibilityChange = () => {
      if (!document.hidden) {
        void loadAll();
      }
    };
    document.addEventListener("visibilitychange", onVisibilityChange);
    const bootstrapTimer = setInterval(async () => {
      try {
        const b = await api.getBootstrap();
        applyBootstrap(b);
      } catch {
        // ignore transient poll errors
      }
    }, 2_500);
    return () => {
      clearInterval(deviceTimer);
      clearInterval(bootstrapTimer);
      document.removeEventListener("visibilitychange", onVisibilityChange);
    };
  }, [loadAll, applyBootstrap]);

  useEffect(() => {
    const controller = boot?.status.active_controlled_by ?? null;
    const controlling = boot?.status.active_controlling ?? null;
    if (controller && !controlling) {
      if (controller !== lastNoticedController.current) {
        lastNoticedController.current = controller;
        void api.openControlledNotice(controller).catch(() => {});
      }
    } else {
      lastNoticedController.current = null;
      void api.closeControlledNotice().catch(() => {});
    }
  }, [boot?.status.active_controlled_by, boot?.status.active_controlling]);

  useEffect(() => {
    const req = boot?.status.pending_lan_request ?? null;
    if (req) {
      if (req.request_id !== lastConsentReqId.current) {
        lastConsentReqId.current = req.request_id;
        void api
          .openLanConsentWindow({
            requestId: req.request_id,
            controllerName: req.controller_name,
            controllerIp: req.controller_ip,
            expiresAtMs: req.expires_at_ms,
          })
          .catch(() => {});
      }
    } else if (lastConsentReqId.current !== null) {
      lastConsentReqId.current = null;
      void api.closeLanConsentWindow().catch(() => {});
    }
  }, [boot?.status.pending_lan_request]);

  useEffect(() => {
    // Only act on an authoritative logout reported by a connected daemon.
    // A transient daemon_connected === false (pipe busy / restart) must NEVER kill an active viewer session.
    if (!boot?.daemon_connected) {
      return;
    }
    const nowLoggedIn = Boolean(boot.status.logged_in);
    if (wasLoggedInRef.current && !nowLoggedIn) {
      setDevices([]);
      void api.disconnectSession().catch(() => {});
    }
    wasLoggedInRef.current = nowLoggedIn;
  }, [boot?.daemon_connected, boot?.status.logged_in]);

  useEffect(() => {
    const isStreaming = Boolean(
      boot?.status.active_controlling || boot?.status.active_controlled_by,
    );
    let nextState: "standing" | "rearing" | "galloping" = "standing";
    if (isStreaming) {
      nextState = "galloping";
    } else if (boot) {
      const nowSec = Math.floor(Date.now() / 1000);
      const selfId = boot.status.device_id;
      const hasOnlineAccountDevice = devices.some(
        (d) =>
          d.id !== selfId &&
          d.allow_remote &&
          !d.is_offline &&
          nowSec - d.last_seen_at <= 300,
      );
      const hasOnlineLanPeer = (boot.status.lan_peers ?? []).some(
        (p) => p.allow_remote && !p.busy,
      );
      if (hasOnlineAccountDevice || hasOnlineLanPeer) {
        nextState = "rearing";
      }
    }
    if (lastTrayStateRef.current !== nextState) {
      lastTrayStateRef.current = nextState;
      void api.setTrayState(nextState).catch(() => {});
    }
  }, [boot, devices]);

  if (!boot) {
    return (
      <div className="loading-screen">
        <img src={appIcon} alt="SteedDesk" className="loading-logo" />
        <p>{loadError ? `${t("loadFailed")}${loadError}` : t("loading")}</p>
      </div>
    );
  }

  if (!boot.status.logged_in) {
    if (guestPairing) {
      return (
        <TempPairingView
          defaultHostname={boot.hostname}
          isGuest={true}
          activeControlledBy={boot.status.active_controlled_by}
          lanPeers={boot.status.lan_peers ?? []}
          onRefresh={loadAll}
          onBackToLogin={() => setGuestPairing(false)}
        />
      );
    }
    return (
      <LoginView
        defaultHostname={boot.hostname}
        apiBaseUrl={boot.api_base_url}
        daemonConnected={boot.daemon_connected}
        onEnterGuestPairing={() => setGuestPairing(true)}
        onSuccess={(nextStatus: DaemonStatus) => {
          setGuestPairing(false);
          setBoot((prev) => (prev ? { ...prev, status: nextStatus } : prev));
          void loadAll();
        }}
      />
    );
  }

  return (
    <div className="app-shell">
      <aside className="sidebar">
        <div className="sidebar-brand">
          <img src={appIcon} alt="SteedDesk" className="brand-logo-img small" />
          <span>SteedDesk</span>
        </div>

        <nav className="nav-list">
          <button
            type="button"
            title={t("navDevices")}
            className={activeTab === "devices" ? "active" : ""}
            onClick={() => setActiveTab("devices")}
          >
            <Monitor size={17} />
            <span>{t("navDevices")}</span>
          </button>
          <button
            type="button"
            title={t("navPairing")}
            className={activeTab === "pairing" ? "active" : ""}
            onClick={() => setActiveTab("pairing")}
          >
            <Link2 size={17} />
            <span>{t("navPairing")}</span>
          </button>
          <button
            type="button"
            title={t("navSettings")}
            className={activeTab === "settings" ? "active" : ""}
            onClick={() => setActiveTab("settings")}
          >
            <Settings size={17} />
            <span>{t("navSettings")}</span>
          </button>
        </nav>

        <div className="sidebar-foot">
          <span className={`dot-label ${boot.daemon_connected ? "online" : "warn"}`}>
            <i className="dot" />
            {boot.daemon_connected ? t("daemonOnline") : t("cloudDirect")}
          </span>
        </div>
      </aside>

      <main className="main-content">
        <div key={activeTab} className="view-transition">
          {activeTab === "devices" ? (
            <DashboardView
              status={boot.status}
              devices={devices}
              display={boot.display}
              daemonConnected={boot.daemon_connected}
              onRefresh={loadAll}
              onStatusChange={(next) =>
                setBoot((prev) => (prev ? { ...prev, status: next } : prev))
              }
            />
          ) : activeTab === "pairing" ? (
            <TempPairingView
              defaultHostname={boot.hostname}
              isGuest={false}
              activeControlledBy={boot.status.active_controlled_by}
              lanPeers={boot.status.lan_peers ?? []}
              onRefresh={loadAll}
            />
          ) : (
            <SettingsView
              status={boot.status}
              apiBaseUrl={boot.api_base_url}
              onStatusChange={(next) =>
                setBoot((prev) => (prev ? { ...prev, status: next } : prev))
              }
              onLogout={async () => {
                await api.logout();
                await loadAll();
              }}
            />
          )}
        </div>
      </main>
    </div>
  );
}
