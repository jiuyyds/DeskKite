import { useEffect, useRef, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { ShieldCheck, X } from "lucide-react";
import { useI18n } from "../i18n";
import { api } from "../tauriApi";

export function ControlledNotice() {
  const { t } = useI18n();
  const params = new URLSearchParams(window.location.hash.split("?")[1] ?? "");
  const controller = params.get("controller") || t("otherDevice");

  const [expanded, setExpanded] = useState(false);
  const [holdingDrag, setHoldingDrag] = useState(false);
  const collapseTimerRef = useRef<number | null>(null);
  const longPressTimerRef = useRef<number | null>(null);
  const draggingRef = useRef(false);
  const dragOriginRef = useRef<{ x: number; y: number } | null>(null);

  useEffect(() => {
    document.documentElement.classList.add("controlled-notice-mode");
    document.body.classList.add("controlled-notice-mode");
    return () => {
      document.documentElement.classList.remove("controlled-notice-mode");
      document.body.classList.remove("controlled-notice-mode");
    };
  }, []);

  useEffect(() => {
    let closed = false;
    const timer = window.setInterval(async () => {
      try {
        const b = await api.getBootstrap();
        if (!closed && (!b.status.active_controlled_by || b.status.active_controlling)) {
          closed = true;
          await api.closeCurrentWindow();
        }
      } catch {
        // ignore transient IPC error
      }
    }, 1500);
    return () => {
      closed = true;
      window.clearInterval(timer);
      if (collapseTimerRef.current !== null) {
        window.clearTimeout(collapseTimerRef.current);
      }
      if (longPressTimerRef.current !== null) {
        window.clearTimeout(longPressTimerRef.current);
      }
    };
  }, []);

  function clearCollapseTimer() {
    if (collapseTimerRef.current !== null) {
      window.clearTimeout(collapseTimerRef.current);
      collapseTimerRef.current = null;
    }
  }

  function handleMouseEnter() {
    clearCollapseTimer();
    if (!expanded) {
      setExpanded(true);
      void api.setControlledNoticeExpanded(true).catch(() => {});
    }
  }

  function handleMouseLeave() {
    if (draggingRef.current) return;
    clearCollapseTimer();
    collapseTimerRef.current = window.setTimeout(() => {
      collapseTimerRef.current = null;
      if (draggingRef.current) return;
      setExpanded(false);
      void api.setControlledNoticeExpanded(false).catch(() => {});
    }, 260);
  }

  function beginWindowDrag() {
    if (longPressTimerRef.current !== null) {
      window.clearTimeout(longPressTimerRef.current);
      longPressTimerRef.current = null;
    }
    if (draggingRef.current) return;
    draggingRef.current = true;
    setHoldingDrag(true);
    void getCurrentWindow()
      .startDragging()
      .catch(() => {})
      .finally(() => {
        draggingRef.current = false;
        dragOriginRef.current = null;
        setHoldingDrag(false);
      });
  }

  function handleDragHandlePointerDown(e: React.PointerEvent<HTMLDivElement>) {
    if (e.button !== 0) return;
    e.stopPropagation();
    clearCollapseTimer();
    setHoldingDrag(true);
    dragOriginRef.current = { x: e.clientX, y: e.clientY };
    if (longPressTimerRef.current !== null) {
      window.clearTimeout(longPressTimerRef.current);
    }
    longPressTimerRef.current = window.setTimeout(() => {
      beginWindowDrag();
    }, 160);
  }

  function handleDragHandlePointerMove(e: React.PointerEvent<HTMLDivElement>) {
    if (!dragOriginRef.current || draggingRef.current) return;
    const dx = Math.abs(e.clientX - dragOriginRef.current.x);
    const dy = Math.abs(e.clientY - dragOriginRef.current.y);
    if (dx > 4 || dy > 4) {
      beginWindowDrag();
    }
  }

  function handleDragHandlePointerUp() {
    if (longPressTimerRef.current !== null) {
      window.clearTimeout(longPressTimerRef.current);
      longPressTimerRef.current = null;
    }
    dragOriginRef.current = null;
    if (!draggingRef.current) {
      setHoldingDrag(false);
    }
  }

  function handleContextMenu(e: React.MouseEvent) {
    e.preventDefault();
    e.stopPropagation();
    clearCollapseTimer();
    void api.popupControlledNoticeMenu().catch(() => {});
  }

  async function handleDisconnect(e: React.MouseEvent) {
    e.stopPropagation();
    await api.disconnectSession();
    await api.closeCurrentWindow();
  }

  return (
    <div
      className="controlled-notice-stage"
      onMouseEnter={handleMouseEnter}
      onMouseLeave={handleMouseLeave}
      onContextMenu={handleContextMenu}
    >
      <div
        className={`controlled-notice-shell ${expanded ? "is-expanded" : "is-orb"} ${
          holdingDrag ? "is-dragging" : ""
        }`}
        title={t("rightClickHideTip")}
      >
        {!expanded ? (
          <div className="controlled-orb-face">
            <ShieldCheck size={18} className="notice-orb-icon" />
            <span className="notice-live-dot" />
          </div>
        ) : (
          <div className="controlled-pill-content">
            <div
              className={`notice-drag-handle ${holdingDrag ? "active" : ""}`}
              title={t("dragHandleTip")}
              onPointerDown={handleDragHandlePointerDown}
              onPointerMove={handleDragHandlePointerMove}
              onPointerUp={handleDragHandlePointerUp}
              onPointerCancel={handleDragHandlePointerUp}
            >
              <span className="drag-dots" aria-hidden="true">
                <i />
                <i />
                <i />
                <i />
                <i />
                <i />
              </span>
            </div>

            <div className="notice-info">
              <span className="notice-live-dot inline" />
              <span className="notice-text">
                {t("controlledCompact", { name: controller })}
              </span>
            </div>

            <button
              type="button"
              className="notice-disconnect-pill"
              onClick={(e) => void handleDisconnect(e)}
            >
              <X size={12} strokeWidth={2.5} />
              <span>{t("disconnectShort")}</span>
            </button>
          </div>
        )}
      </div>
    </div>
  );
}
