import { useEffect, useState } from "react";
import { Check, Copy, ExternalLink, Github, Mail, Radio, RefreshCw, User } from "lucide-react";
import appIcon from "../assets/app-icon.png";
import { useI18n } from "../i18n";
import { api } from "../tauriApi";
import type { UpdateStatus } from "../types";

const REPO_URL = "https://github.com/jiuyyds/SteedDesk";
const FEEDBACK_EMAIL = "921jiu5217@2925.com";
const AUTHOR_NAME = "玖";

async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    try {
      const textarea = document.createElement("textarea");
      textarea.value = text;
      textarea.style.position = "fixed";
      textarea.style.opacity = "0";
      document.body.appendChild(textarea);
      textarea.focus();
      textarea.select();
      const ok = document.execCommand("copy");
      document.body.removeChild(textarea);
      return ok;
    } catch {
      return false;
    }
  }
}

export function AboutView() {
  const { t } = useI18n();
  const [updateInfo, setUpdateInfo] = useState<UpdateStatus | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [copiedTarget, setCopiedTarget] = useState<"email" | "repo" | null>(null);

  useEffect(() => {
    let active = true;
    const load = () => {
      api
        .getUpdateStatus()
        .then((u) => {
          if (active) setUpdateInfo(u);
        })
        .catch(() => {});
    };
    load();
    const timer = window.setInterval(load, 5000);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, []);

  async function handleCheckUpdate() {
    setCheckingUpdate(true);
    try {
      const next = await api.checkUpdateNow();
      setUpdateInfo(next);
    } catch (e) {
      setUpdateInfo((prev) =>
        prev
          ? { ...prev, state: "error", last_error: String(e) }
          : {
              current_version: "0.2.5",
              current_build: 0,
              auto_update_enabled: false,
              push_connected: false,
              state: "error",
              latest_version: null,
              latest_build: null,
              latest_notes: null,
              last_checked_at: null,
              last_error: String(e),
            },
      );
    } finally {
      setCheckingUpdate(false);
    }
  }

  function renderUpdateStateText(info: UpdateStatus | null): string {
    if (!info) return t("updateStateUpToDate");
    const ver = info.latest_version ?? info.current_version;
    switch (info.state) {
      case "downloading":
        return t("updateStateDownloading", { ver });
      case "waiting_idle":
        return t("updateStateWaitingIdle", { ver });
      case "applying":
        return t("updateStateApplying", { ver });
      case "error":
        return t("updateStateError", { err: info.last_error ?? "unknown" });
      case "checking":
        return t("updateCheckingBtn");
      case "available_manual":
        return `v${ver} (Build ${info.latest_build ?? 0})`;
      default:
        return t("updateStateUpToDate");
    }
  }

  async function handleCopy(target: "email" | "repo", value: string) {
    const ok = await copyText(value);
    if (ok) {
      setCopiedTarget(target);
      window.setTimeout(() => {
        setCopiedTarget((cur) => (cur === target ? null : cur));
      }, 2200);
    }
  }

  const currentVersion = updateInfo?.current_version ?? "0.2.5";
  const currentBuild = updateInfo?.current_build ?? 0;

  return (
    <div className="settings-page about-page">
      <h2>{t("aboutTitle")}</h2>

      <section className="settings-group about-hero">
        <div className="about-hero-main">
          <img src={appIcon} alt="SteedDesk" className="about-hero-logo" />
          <div className="about-hero-text">
            <div className="about-hero-title-row">
              <h3>SteedDesk</h3>
              <span className="badge ok">
                v{currentVersion}
                {currentBuild > 0 ? ` · Build ${currentBuild}` : ""}
              </span>
              <span className="pill-static">GPL-3.0</span>
            </div>
            <p className="muted small">{t("tagline")}</p>
          </div>
        </div>
      </section>

      <section className="settings-group">
        <h3>{t("updateSectionTitle")}</h3>
        <div className="setting-item">
          <div>
            <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
              <strong>
                {t("updateVersionLine", {
                  ver: currentVersion,
                  build: currentBuild,
                })}
              </strong>
              <span className={updateInfo?.push_connected ? "badge ok" : "pill-static"}>
                <Radio size={12} style={{ verticalAlign: "-1px", marginRight: 4 }} />
                {updateInfo?.push_connected ? t("updatePushOnline") : t("updatePushOffline")}
              </span>
            </div>
            <p className="muted small" style={{ marginTop: 4 }}>
              {renderUpdateStateText(updateInfo)}
              {updateInfo?.latest_notes ? ` · ${updateInfo.latest_notes}` : ""}
            </p>
          </div>
          <button
            type="button"
            className="btn-secondary"
            disabled={checkingUpdate}
            onClick={() => void handleCheckUpdate()}
          >
            <RefreshCw size={14} className={checkingUpdate ? "spin" : ""} />
            {checkingUpdate ? t("updateCheckingBtn") : t("updateCheckBtn")}
          </button>
        </div>
      </section>

      <section className="settings-group">
        <h3>{t("aboutProjectSection")}</h3>

        <div className="setting-item">
          <div>
            <strong className="about-row-label">
              <User size={14} />
              {t("aboutAuthorTitle")}
            </strong>
            <p className="muted small">{t("aboutAuthorDesc")}</p>
          </div>
          <span className="pill-static about-author-pill">{AUTHOR_NAME}</span>
        </div>

        <div className="setting-item">
          <div>
            <strong className="about-row-label">
              <Github size={14} />
              {t("aboutRepoTitle")}
            </strong>
            <p className="muted small about-mono-value">{REPO_URL}</p>
          </div>
          <div className="about-actions">
            <button
              type="button"
              className="btn-secondary"
              onClick={() => void handleCopy("repo", REPO_URL)}
            >
              {copiedTarget === "repo" ? <Check size={14} /> : <Copy size={14} />}
              {copiedTarget === "repo" ? t("aboutCopied") : t("aboutCopyRepo")}
            </button>
            <a
              href={REPO_URL}
              target="_blank"
              rel="noreferrer"
              className="btn-secondary about-link-btn"
            >
              <ExternalLink size={14} />
              {t("aboutOpenRepo")}
            </a>
          </div>
        </div>
      </section>

      <section className="settings-group">
        <h3>{t("aboutFeedbackSection")}</h3>
        <div className="setting-item">
          <div>
            <strong className="about-row-label">
              <Mail size={14} />
              {t("aboutFeedbackTitle")}
            </strong>
            <p className="muted small" style={{ marginTop: 4 }}>
              {t("aboutFeedbackDesc")}
            </p>
            <div className="about-email-chip">{FEEDBACK_EMAIL}</div>
          </div>
          <button
            type="button"
            className="btn-primary"
            onClick={() => void handleCopy("email", FEEDBACK_EMAIL)}
          >
            {copiedTarget === "email" ? <Check size={14} /> : <Copy size={14} />}
            {copiedTarget === "email" ? t("aboutCopied") : t("aboutCopyEmail")}
          </button>
        </div>
      </section>
    </div>
  );
}
