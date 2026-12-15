import { useCallback, useEffect, useRef, useState } from "react";
import { Link2, Monitor, Settings } from "lucide-react";
import appIcon from "./assets/app-icon.png";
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

  if (!boot) {
    return (
      <div className="loading-screen">
        <img src={appIcon} alt="DeskKite" className="loading-logo" />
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
          <img src={appIcon} alt="DeskKite" className="brand-logo-img small" />
          <span>DeskKite</span>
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
