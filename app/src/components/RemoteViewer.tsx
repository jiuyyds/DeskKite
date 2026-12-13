import { useEffect, useRef, useState } from "react";
import { Activity, Maximize2, Minimize2, Power, ShieldAlert } from "lucide-react";
import { useI18n } from "../i18n";
import { api } from "../tauriApi";
import type { QualityMode } from "../types";

const QUALITY_PRESETS: Record<
  Exclude<QualityMode, "auto">,
  { width: number; height: number; fps: number; bitrate_kbps: number }
> = {
  ultra: { width: 1920, height: 1080, fps: 60, bitrate_kbps: 20000 },
  high: { width: 1920, height: 1080, fps: 60, bitrate_kbps: 10000 },
  balanced: { width: 1920, height: 1080, fps: 30, bitrate_kbps: 5000 },
  smooth: { width: 1280, height: 720, fps: 30, bitrate_kbps: 2500 },
};

const EXTENDED_CODES = new Set([
  "Insert",
  "Delete",
  "Home",
  "End",
  "PageUp",
  "PageDown",
  "ArrowUp",
  "ArrowDown",
  "ArrowLeft",
  "ArrowRight",
  "ControlRight",
  "AltRight",
  "MetaLeft",
  "MetaRight",
  "NumpadEnter",
  "NumpadDivide",
  "PrintScreen",
  "Pause",
]);

function mapKeyboardVk(e: KeyboardEvent): { vk: number; extended: boolean } | null {
  const vk = e.keyCode || e.which;
  if (!vk) return null;
  let mappedVk = vk;
  if (e.code === "ShiftLeft") mappedVk = 0xa0;
  else if (e.code === "ShiftRight") mappedVk = 0xa1;
  else if (e.code === "ControlLeft") mappedVk = 0xa2;
  else if (e.code === "ControlRight") mappedVk = 0xa3;
  else if (e.code === "AltLeft") mappedVk = 0xa4;
  else if (e.code === "AltRight") mappedVk = 0xa5;
  return { vk: mappedVk, extended: EXTENDED_CODES.has(e.code) };
}

function sendMouseMovePacket(ws: WebSocket, nx: number, ny: number) {
  if (ws.readyState !== WebSocket.OPEN) return;
  const buf = new ArrayBuffer(9);
  const view = new DataView(buf);
  view.setUint8(0, 0x10);
  view.setFloat32(1, nx, true);
  view.setFloat32(5, ny, true);
  ws.send(buf);
}

function sendMouseButtonPacket(ws: WebSocket, button: number, down: boolean, nx: number, ny: number) {
  if (ws.readyState !== WebSocket.OPEN) return;
  const buf = new ArrayBuffer(11);
  const view = new DataView(buf);
  view.setUint8(0, 0x11);
  view.setUint8(1, button);
  view.setUint8(2, down ? 1 : 0);
  view.setFloat32(3, nx, true);
  view.setFloat32(7, ny, true);
  ws.send(buf);
}

function sendWheelPacket(ws: WebSocket, dx: number, dy: number) {
  if (ws.readyState !== WebSocket.OPEN) return;
  const buf = new ArrayBuffer(5);
  const view = new DataView(buf);
  view.setUint8(0, 0x12);
  view.setInt16(1, dx, true);
  view.setInt16(3, dy, true);
  ws.send(buf);
}

function sendKeyPacket(ws: WebSocket, vk: number, down: boolean, extended: boolean) {
  if (ws.readyState !== WebSocket.OPEN) return;
  const buf = new ArrayBuffer(5);
  const view = new DataView(buf);
  view.setUint8(0, 0x13);
  view.setUint16(1, vk, true);
  view.setUint8(3, down ? 1 : 0);
  view.setUint8(4, extended ? 1 : 0);
  ws.send(buf);
}

export function RemoteViewer() {
  const { t } = useI18n();
  const params = new URLSearchParams(window.location.hash.split("?")[1] ?? "");
  const targetIp = params.get("ip") || "127.0.0.1";
  const streamPort = Number(params.get("port") || 48191);
  const secret = params.get("secret") || "";
  const targetName = params.get("target") || t("defaultTarget");
  const controllerName = params.get("controller") || "FreeDesk";
  const initWidth = Number(params.get("width") || 1920);
  const initHeight = Number(params.get("height") || 1080);
  const initFps = Number(params.get("fps") || 60);
  const initBitrate = Number(params.get("bitrate") || 10000);
  const initMode = (params.get("mode") || "auto") as QualityMode;
  const measuredMbps = params.get("mbps") || "-";
  const measuredRtt = params.get("rtt") || "-";

  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const containerRef = useRef<HTMLDivElement | null>(null);
  const wsRef = useRef<WebSocket | null>(null);
  const decoderRef = useRef<VideoDecoder | null>(null);
  const lastMoveSentRef = useRef(0);

  const [qualityMode, setQualityMode] = useState<QualityMode>(initMode);
  const [connState, setConnState] = useState<"connecting" | "streaming" | "error" | "closed">(
    "connecting",
  );
  const [statusError, setStatusError] = useState<string | null>(null);
  const [encoderLabel, setEncoderLabel] = useState("H.264");
  const [resolutionLabel, setResolutionLabel] = useState(`${initWidth}×${initHeight}`);
  const [liveFps, setLiveFps] = useState(0);
  const [isFullscreen, setIsFullscreen] = useState(false);

  useEffect(() => {
    let closed = false;
    let decodedFramesInWindow = 0;
    let hasKeyframe = false;
    let configuredCodec = "";

    const fpsTimer = setInterval(() => {
      setLiveFps(decodedFramesInWindow);
      decodedFramesInWindow = 0;
    }, 1000);

    function ensureDecoder(codec: string) {
      if (decoderRef.current && decoderRef.current.state === "configured" && configuredCodec === codec) {
        return;
      }
      if (decoderRef.current && decoderRef.current.state !== "closed") {
        try {
          decoderRef.current.close();
        } catch {}
      }
      hasKeyframe = false;
      configuredCodec = codec;
      const decoder = new VideoDecoder({
        output: (frame) => {
          const canvas = canvasRef.current;
          if (canvas) {
            if (canvas.width !== frame.displayWidth || canvas.height !== frame.displayHeight) {
              canvas.width = frame.displayWidth;
              canvas.height = frame.displayHeight;
              setResolutionLabel(`${frame.displayWidth}×${frame.displayHeight}`);
            }
            const ctx = canvas.getContext("2d", { alpha: false });
            if (ctx) {
              ctx.drawImage(frame, 0, 0, canvas.width, canvas.height);
            }
          }
          decodedFramesInWindow += 1;
          frame.close();
        },
        error: (err) => {
          setStatusError(String(err));
          hasKeyframe = false;
          if (wsRef.current?.readyState === WebSocket.OPEN) {
            wsRef.current.send(JSON.stringify({ type: "request_keyframe" }));
          }
        },
      });
      decoder.configure({
        codec,
        hardwareAcceleration: "prefer-hardware",
        optimizeForLatency: true,
      });
      decoderRef.current = decoder;
    }

    const wsUrl =
      `ws://${targetIp}:${streamPort}/stream` +
      `?secret=${encodeURIComponent(secret)}` +
      `&controller=${encodeURIComponent(controllerName)}` +
      `&width=${initWidth}&height=${initHeight}&fps=${initFps}&bitrate=${initBitrate}`;

    const ws = new WebSocket(wsUrl);
    ws.binaryType = "arraybuffer";
    wsRef.current = ws;

    ws.onopen = () => {
      if (!closed) {
        setConnState("streaming");
        setStatusError(null);
      }
    };

    ws.onmessage = (ev) => {
      if (closed) return;
      if (typeof ev.data === "string") {
        try {
          const msg = JSON.parse(ev.data) as {
            type?: string;
            codec?: string;
            encoder?: string;
            width?: number;
            height?: number;
            message?: string;
          };
          if (msg.type === "hello") {
            if (msg.encoder) setEncoderLabel(msg.encoder);
            if (msg.width && msg.height) setResolutionLabel(`${msg.width}×${msg.height}`);
            ensureDecoder(msg.codec || "avc1.4D0028");
          } else if (msg.type === "error") {
            setConnState("error");
            setStatusError(msg.message || "Remote stream error");
          }
        } catch {}
        return;
      }

      if (!(ev.data instanceof ArrayBuffer) || ev.data.byteLength <= 14) return;
      const view = new DataView(ev.data);
      const msgType = view.getUint8(0);
      if (msgType !== 0x01) return;

      const flags = view.getUint8(1);
      const isKey = (flags & 0x01) !== 0;
      const tsLo = view.getUint32(6, true);
      const tsHi = view.getUint32(10, true);
      const timestampUs = tsHi * 4294967296 + tsLo;

      if (!decoderRef.current || decoderRef.current.state !== "configured") {
        ensureDecoder(configuredCodec || "avc1.4D0028");
      }
      const decoder = decoderRef.current;
      if (!decoder) return;

      if (!hasKeyframe) {
        if (!isKey) {
          return;
        }
        hasKeyframe = true;
      }

      if (decoder.decodeQueueSize > 3 && !isKey) {
        return;
      }

      const payload = new Uint8Array(ev.data, 14);
      try {
        decoder.decode(
          new EncodedVideoChunk({
            type: isKey ? "key" : "delta",
            timestamp: timestampUs,
            data: payload,
          }),
        );
      } catch {
        hasKeyframe = false;
        ws.send(JSON.stringify({ type: "request_keyframe" }));
      }
    };

    ws.onerror = () => {
      if (!closed) {
        setConnState("error");
        setStatusError("WebSocket connection error");
      }
    };

    ws.onclose = () => {
      if (!closed) {
        setConnState("closed");
      }
    };

    return () => {
      closed = true;
      clearInterval(fpsTimer);
      try {
        ws.close();
      } catch {}
      if (decoderRef.current && decoderRef.current.state !== "closed") {
        try {
          decoderRef.current.close();
        } catch {}
      }
    };
  }, [targetIp, streamPort, secret, controllerName, initWidth, initHeight, initFps, initBitrate]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (!wsRef.current || wsRef.current.readyState !== WebSocket.OPEN) return;
      const target = e.target as HTMLElement | null;
      if (target && (target.tagName === "SELECT" || target.tagName === "INPUT")) return;
      const mapped = mapKeyboardVk(e);
      if (!mapped) return;
      e.preventDefault();
      sendKeyPacket(wsRef.current, mapped.vk, true, mapped.extended);
    };

    const onKeyUp = (e: KeyboardEvent) => {
      if (!wsRef.current || wsRef.current.readyState !== WebSocket.OPEN) return;
      const target = e.target as HTMLElement | null;
      if (target && (target.tagName === "SELECT" || target.tagName === "INPUT")) return;
      const mapped = mapKeyboardVk(e);
      if (!mapped) return;
      e.preventDefault();
      sendKeyPacket(wsRef.current, mapped.vk, false, mapped.extended);
    };

    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("keyup", onKeyUp);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("keyup", onKeyUp);
    };
  }, []);

  function getNormalizedCoords(clientX: number, clientY: number): [number, number] | null {
    const canvas = canvasRef.current;
    if (!canvas || canvas.width === 0 || canvas.height === 0) return null;
    const rect = canvas.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return null;

    const videoAspect = canvas.width / canvas.height;
    const rectAspect = rect.width / rect.height;
    let drawW = rect.width;
    let drawH = rect.height;
    let offsetX = 0;
    let offsetY = 0;
    if (rectAspect > videoAspect) {
      drawW = rect.height * videoAspect;
      offsetX = (rect.width - drawW) / 2;
    } else {
      drawH = rect.width / videoAspect;
      offsetY = (rect.height - drawH) / 2;
    }

    const nx = Math.min(1, Math.max(0, (clientX - rect.left - offsetX) / drawW));
    const ny = Math.min(1, Math.max(0, (clientY - rect.top - offsetY) / drawH));
    return [nx, ny];
  }

  function handleMouseMove(e: React.MouseEvent<HTMLCanvasElement>) {
    if (!wsRef.current) return;
    const now = performance.now();
    if (now - lastMoveSentRef.current < 8) return;
    lastMoveSentRef.current = now;
    const coords = getNormalizedCoords(e.clientX, e.clientY);
    if (coords) {
      sendMouseMovePacket(wsRef.current, coords[0], coords[1]);
    }
  }

  function handleMouseDown(e: React.MouseEvent<HTMLCanvasElement>) {
    e.preventDefault();
    canvasRef.current?.focus();
    if (!wsRef.current) return;
    const coords = getNormalizedCoords(e.clientX, e.clientY);
    if (coords) {
      sendMouseButtonPacket(wsRef.current, e.button, true, coords[0], coords[1]);
    }
  }

  function handleMouseUp(e: React.MouseEvent<HTMLCanvasElement>) {
    e.preventDefault();
    if (!wsRef.current) return;
    const coords = getNormalizedCoords(e.clientX, e.clientY);
    if (coords) {
      sendMouseButtonPacket(wsRef.current, e.button, false, coords[0], coords[1]);
    }
  }

  function handleWheel(e: React.WheelEvent<HTMLCanvasElement>) {
    e.preventDefault();
    if (!wsRef.current) return;
    const dy = e.deltaY !== 0 ? Math.sign(-e.deltaY) * 120 : 0;
    const dx = e.deltaX !== 0 ? Math.sign(e.deltaX) * 120 : 0;
    if (dx !== 0 || dy !== 0) {
      sendWheelPacket(wsRef.current, dx, dy);
    }
  }

  function handleQualityChange(nextMode: QualityMode) {
    setQualityMode(nextMode);
    if (!wsRef.current || wsRef.current.readyState !== WebSocket.OPEN) return;
    const preset =
      nextMode === "auto"
        ? { width: initWidth, height: initHeight, fps: initFps, bitrate_kbps: initBitrate }
        : QUALITY_PRESETS[nextMode];
    wsRef.current.send(
      JSON.stringify({
        type: "config",
        max_width: preset.width,
        max_height: preset.height,
        fps: preset.fps,
        bitrate_kbps: preset.bitrate_kbps,
      }),
    );
  }

  async function toggleFullscreen() {
    if (!document.fullscreenElement) {
      await containerRef.current?.requestFullscreen().catch(() => {});
      setIsFullscreen(true);
    } else {
      await document.exitFullscreen().catch(() => {});
      setIsFullscreen(false);
    }
  }

  async function handleDisconnect() {
    try {
      wsRef.current?.close();
    } catch {}
    await api.disconnectSession();
    await api.closeCurrentWindow();
  }

  return (
    <div ref={containerRef} className="viewer-shell">
      <header className="viewer-topbar">
        <div className="viewer-title-group">
          <span className={`dot-label ${connState === "streaming" ? "online" : "warn"}`}>
            <i className="dot" />
            {targetName}
          </span>
          <span className="viewer-stat">
            <Activity size={13} />
            {resolutionLabel} · {liveFps}fps · {measuredMbps}Mbps / {measuredRtt}ms
          </span>
          <span className="viewer-badge">{encoderLabel}</span>
        </div>

        <div className="viewer-controls">
          <select
            className="toolbar-select"
            value={qualityMode}
            onChange={(e) => handleQualityChange(e.target.value as QualityMode)}
          >
            <option value="auto">{t("qualityAuto")}</option>
            <option value="ultra">{t("qualityUltra")}</option>
            <option value="high">{t("qualityHigh")}</option>
            <option value="balanced">{t("qualityBalanced")}</option>
            <option value="smooth">{t("qualitySmooth")}</option>
          </select>

          <button
            type="button"
            className="toolbar-btn"
            onClick={() => void toggleFullscreen()}
            title="Fullscreen"
          >
            {isFullscreen ? <Minimize2 size={14} /> : <Maximize2 size={14} />}
          </button>

          <button
            type="button"
            className="toolbar-btn danger"
            onClick={() => void handleDisconnect()}
          >
            <Power size={14} />
            {t("disconnect")}
          </button>
        </div>
      </header>

      <div className="viewer-stage">
        <canvas
          ref={canvasRef}
          tabIndex={0}
          className="viewer-canvas"
          onMouseMove={handleMouseMove}
          onMouseDown={handleMouseDown}
          onMouseUp={handleMouseUp}
          onWheel={handleWheel}
          onContextMenu={(e) => e.preventDefault()}
        />

        {connState !== "streaming" && (
          <div className="viewer-overlay-msg">
            <ShieldAlert size={26} />
            <p>
              {connState === "connecting"
                ? t("connecting")
                : statusError || (connState === "closed" ? t("sessionDestroyedNotice") : "Error")}
            </p>
          </div>
        )}
      </div>
    </div>
  );
}
