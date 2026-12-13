import { useCallback, useEffect, useRef, useState } from "react";
import { Link2, Monitor, Settings } from "lucide-react";
import { ControlledNotice } from "./components/ControlledNotice";
import { DashboardView } from "./components/DashboardView";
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

  const loadAll = useCallback(async () => {
    try {
      const b = await api.getBootstrap();
      setBoot(b);
      if (b.status.logged_in) {
        const list = await api.listDevices();
        setDevices(list);
      } else {
        setDevices([]);
      }
      setLoadError(null);
    } catch (e) {
      setLoadError(String(e));
    }
  }, []);

  useEffect(() => {
    void loadAll();
    const deviceTimer = setInterval(() => {
      void loadAll();
    }, 15_000);
    const bootstrapTimer = setInterval(async () => {
      try {
        const b = await api.getBootstrap();
        setBoot(b);
      } catch {
        // ignore transient poll errors
      }
    }, 2_500);
    return () => {
      clearInterval(deviceTimer);
      clearInterval(bootstrapTimer);
    };
  }, [loadAll]);

  useEffect(() => {
    const controller = boot?.status.active_controlled_by ?? null;
    if (controller && controller !== lastNoticedController.current) {
      lastNoticedController.current = controller;
      void api.openControlledNotice(controller).catch(() => {});
    } else if (!controller) {
      lastNoticedController.current = null;
    }
  }, [boot?.status.active_controlled_by]);

  if (!boot) {
    return (
      <div className="loading-screen">
        <Monitor size={32} />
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
          <div className="brand-logo small">
            <Monitor size={18} />
          </div>
          <span>FreeDesk</span>
        </div>

        <nav className="nav-list">
          <button
            type="button"
            className={activeTab === "devices" ? "active" : ""}
            onClick={() => setActiveTab("devices")}
          >
            <Monitor size={17} />
            {t("navDevices")}
          </button>
          <button
            type="button"
            className={activeTab === "pairing" ? "active" : ""}
            onClick={() => setActiveTab("pairing")}
          >
            <Link2 size={17} />
            {t("navPairing")}
          </button>
          <button
            type="button"
            className={activeTab === "settings" ? "active" : ""}
            onClick={() => setActiveTab("settings")}
          >
            <Settings size={17} />
            {t("navSettings")}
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
      </main>
    </div>
  );
}
