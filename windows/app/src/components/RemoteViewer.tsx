import { useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  Activity,
  Check,
  Clipboard,
  Copy,
  Eye,
  EyeOff,
  Gamepad2,
  Maximize2,
  Minimize2,
  Monitor,
  Power,
  ScanText,
  ShieldAlert,
  Sparkles,
  Terminal,
  Volume2,
  VolumeX,
  X,
} from "lucide-react";
import { RemoteAudioPlayer } from "../audioPlayer";
import { useI18n } from "../i18n";
import { api } from "../tauriApi";
import type { ClipboardUiEvent, OcrRecognitionResult, QualityMode } from "../types";

type SharpnessMode = "auto" | "strong" | "off";

const QUALITY_PRESETS: Record<
  Exclude<QualityMode, "auto">,
  { fps: number; bitrate_kbps: number }
> = {
  lan: { fps: 60, bitrate_kbps: 35000 },
  ultra: { fps: 60, bitrate_kbps: 16000 },
  high: { fps: 60, bitrate_kbps: 6000 },
  balanced: { fps: 60, bitrate_kbps: 3000 },
  smooth: { fps: 30, bitrate_kbps: 1200 },
};

const CAS_VERTEX_SHADER = `#version 300 es
layout(location = 0) in vec2 a_pos;
out vec2 v_uv;
void main() {
  v_uv = vec2(a_pos.x * 0.5 + 0.5, 0.5 - a_pos.y * 0.5);
  gl_Position = vec4(a_pos, 0.0, 1.0);
}`;

const CAS_FRAGMENT_SHADER = `#version 300 es
precision highp float;
uniform sampler2D u_tex;
uniform vec2 u_texSize;
uniform float u_sharpness;
in vec2 v_uv;
out vec4 fragColor;
void main() {
  vec3 e = texture(u_tex, v_uv).rgb;
  if (u_sharpness <= 0.001) {
    fragColor = vec4(e, 1.0);
    return;
  }
  vec2 px = 1.0 / max(u_texSize, vec2(1.0));
  vec3 b = texture(u_tex, v_uv + vec2(0.0, -px.y)).rgb;
  vec3 d = texture(u_tex, v_uv + vec2(-px.x, 0.0)).rgb;
  vec3 f = texture(u_tex, v_uv + vec2(px.x, 0.0)).rgb;
  vec3 h = texture(u_tex, v_uv + vec2(0.0, px.y)).rgb;
  vec3 mn = min(min(min(d, e), min(f, b)), h);
  vec3 mx = max(max(max(d, e), max(f, b)), h);
  vec3 amp = sqrt(clamp(min(mn, 1.0 - mx) / max(mx, vec3(0.001)), 0.0, 1.0));
  float peak = -1.0 / mix(8.0, 5.0, clamp(u_sharpness, 0.0, 1.0));
  vec3 w = amp * peak;
  vec3 color = (e + (b + d + f + h) * w) / (1.0 + 4.0 * w);
  fragColor = vec4(clamp(color, 0.0, 1.0), 1.0);
}`;

function compileShader(gl: WebGL2RenderingContext, type: number, src: string): WebGLShader | null {
  const shader = gl.createShader(type);
  if (!shader) return null;
  gl.shaderSource(shader, src);
  gl.compileShader(shader);
  if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
    gl.deleteShader(shader);
    return null;
  }
  return shader;
}

class WebGlCasRenderer {
  private gl: WebGL2RenderingContext;
  private program: WebGLProgram;
  private texture: WebGLTexture;
  private vao: WebGLVertexArrayObject;
  private vbo: WebGLBuffer;
  private uTexSizeLoc: WebGLUniformLocation | null;
  private uSharpnessLoc: WebGLUniformLocation | null;
  private hasFrame = false;
  private texAllocated = false;
  private verifiedUpload = false;
  private texWidth = 0;
  private texHeight = 0;

  private constructor(
    gl: WebGL2RenderingContext,
    program: WebGLProgram,
    texture: WebGLTexture,
    vao: WebGLVertexArrayObject,
    vbo: WebGLBuffer,
  ) {
    this.gl = gl;
    this.program = program;
    this.texture = texture;
    this.vao = vao;
    this.vbo = vbo;
    this.uTexSizeLoc = gl.getUniformLocation(program, "u_texSize");
    this.uSharpnessLoc = gl.getUniformLocation(program, "u_sharpness");
  }

  static tryCreate(canvas: HTMLCanvasElement): WebGlCasRenderer | null {
    const gl = canvas.getContext("webgl2", {
      alpha: false,
      antialias: false,
      depth: false,
      stencil: false,
      desynchronized: true,
      preserveDrawingBuffer: false,
      powerPreference: "high-performance",
    });
    if (!gl) return null;

    const vs = compileShader(gl, gl.VERTEX_SHADER, CAS_VERTEX_SHADER);
    const fs = compileShader(gl, gl.FRAGMENT_SHADER, CAS_FRAGMENT_SHADER);
    if (!vs || !fs) {
      if (vs) gl.deleteShader(vs);
      if (fs) gl.deleteShader(fs);
      return null;
    }

    const program = gl.createProgram();
    if (!program) {
      gl.deleteShader(vs);
      gl.deleteShader(fs);
      return null;
    }
    gl.attachShader(program, vs);
    gl.attachShader(program, fs);
    gl.linkProgram(program);
    gl.deleteShader(vs);
    gl.deleteShader(fs);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
      gl.deleteProgram(program);
      return null;
    }

    const texture = gl.createTexture();
    const vao = gl.createVertexArray();
    const vbo = gl.createBuffer();
    if (!texture || !vao || !vbo) {
      if (texture) gl.deleteTexture(texture);
      if (vao) gl.deleteVertexArray(vao);
      if (vbo) gl.deleteBuffer(vbo);
      gl.deleteProgram(program);
      return null;
    }

    gl.bindVertexArray(vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, vbo);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    gl.bindVertexArray(null);
    gl.bindBuffer(gl.ARRAY_BUFFER, null);

    gl.useProgram(program);
    const uTexLoc = gl.getUniformLocation(program, "u_tex");
    if (uTexLoc) {
      gl.uniform1i(uTexLoc, 0);
    }

    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, 0);
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, 0);
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 4);
    gl.disable(gl.SCISSOR_TEST);
    gl.disable(gl.DEPTH_TEST);
    gl.disable(gl.BLEND);

    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, texture);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);

    return new WebGlCasRenderer(gl, program, texture, vao, vbo);
  }

  isLost(): boolean {
    return this.gl.isContextLost();
  }

  renderFrame(frame: VideoFrame, sharpness: number): boolean {
    const gl = this.gl;
    if (gl.isContextLost()) {
      return false;
    }
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.texture);
    const sameSize =
      this.texAllocated &&
      this.texWidth === frame.displayWidth &&
      this.texHeight === frame.displayHeight;
    if (sameSize) {
      gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, gl.RGBA, gl.UNSIGNED_BYTE, frame);
    } else {
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, frame);
      this.texAllocated = true;
    }
    if (!this.verifiedUpload) {
      if (gl.getError() !== gl.NO_ERROR) {
        return false;
      }
      this.verifiedUpload = true;
    }
    this.texWidth = frame.displayWidth;
    this.texHeight = frame.displayHeight;
    this.hasFrame = true;
    this.redraw(sharpness);
    return true;
  }

  redraw(sharpness: number) {
    const gl = this.gl;
    const bufW = gl.drawingBufferWidth;
    const bufH = gl.drawingBufferHeight;
    if (!this.hasFrame || gl.isContextLost() || bufW <= 0 || bufH <= 0 || this.texWidth <= 0 || this.texHeight <= 0) {
      return;
    }
    const videoAspect = this.texWidth / this.texHeight;
    const canvasAspect = bufW / bufH;
    let vpW = bufW;
    let vpH = bufH;
    let vpX = 0;
    let vpY = 0;
    if (canvasAspect > videoAspect) {
      vpW = Math.max(1, Math.round(bufH * videoAspect));
      vpX = Math.floor((bufW - vpW) / 2);
    } else {
      vpH = Math.max(1, Math.round(bufW / videoAspect));
      vpY = Math.floor((bufH - vpH) / 2);
    }

    gl.viewport(0, 0, bufW, bufH);
    gl.clearColor(2 / 255, 6 / 255, 23 / 255, 1.0);
    gl.clear(gl.COLOR_BUFFER_BIT);

    gl.viewport(vpX, vpY, vpW, vpH);
    gl.useProgram(this.program);
    gl.bindVertexArray(this.vao);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.texture);
    if (this.uTexSizeLoc) {
      gl.uniform2f(this.uTexSizeLoc, this.texWidth, this.texHeight);
    }
    if (this.uSharpnessLoc) {
      gl.uniform1f(this.uSharpnessLoc, sharpness);
    }
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
  }

  dispose() {
    const gl = this.gl;
    gl.deleteTexture(this.texture);
    gl.deleteVertexArray(this.vao);
    gl.deleteBuffer(this.vbo);
    gl.deleteProgram(this.program);
  }
}

function computeEffectiveSharpness(mode: SharpnessMode, streamW: number, physW: number): number {
  if (mode === "off") return 0.0;
  if (mode === "strong") return 0.9;
  return streamW > physW * 1.03 ? 0.65 : 0.25;
}

const STANDARD_RES_STEPS = [
  { key: "2560x1440", width: 2560, height: 1440, label: "2K (2560×1440)" },
  { key: "1920x1080", width: 1920, height: 1080, label: "1080p (1920×1080)" },
  { key: "1280x720", width: 1280, height: 720, label: "720p (1280×720)" },
];

function classifyResolutionTag(w: number, h: number): string | null {
  if (w >= 3840 || h >= 2160) return "4K";
  if (w >= 2560 || h >= 1440) return "2K";
  if (w >= 1920 || h >= 1080) return "1080p";
  if (w >= 1280 || h >= 720) return "720p";
  return null;
}

function parseResolutionKey(
  key: string,
  hostSrc: { width: number; height: number } | null,
): { maxWidth: number; maxHeight: number; exactWidth: number; exactHeight: number } {
  if (key === "native") {
    return {
      maxWidth: 0,
      maxHeight: 0,
      exactWidth: hostSrc?.width ?? 1920,
      exactHeight: hostSrc?.height ?? 1080,
    };
  }
  const [wStr, hStr] = key.split("x");
  const w = Number(wStr) || 1920;
  const h = Number(hStr) || 1080;
  return { maxWidth: w, maxHeight: h, exactWidth: w, exactHeight: h };
}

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

const CODE_TO_VK: Record<string, number> = {
  Backspace: 0x08,
  Tab: 0x09,
  Enter: 0x0d,
  NumpadEnter: 0x0d,
  ShiftLeft: 0xa0,
  ShiftRight: 0xa1,
  ControlLeft: 0xa2,
  ControlRight: 0xa3,
  AltLeft: 0xa4,
  AltRight: 0xa5,
  Pause: 0x13,
  CapsLock: 0x14,
  Escape: 0x1b,
  Space: 0x20,
  PageUp: 0x21,
  PageDown: 0x22,
  End: 0x23,
  Home: 0x24,
  ArrowLeft: 0x25,
  ArrowUp: 0x26,
  ArrowRight: 0x27,
  ArrowDown: 0x28,
  PrintScreen: 0x2c,
  Insert: 0x2d,
  Delete: 0x2e,
  MetaLeft: 0x5b,
  MetaRight: 0x5c,
  ContextMenu: 0x5d,
  NumpadMultiply: 0x6a,
  NumpadAdd: 0x6b,
  NumpadSubtract: 0x6d,
  NumpadDecimal: 0x6e,
  NumpadDivide: 0x6f,
  NumLock: 0x90,
  ScrollLock: 0x91,
  Semicolon: 0xba,
  Equal: 0xbb,
  Comma: 0xbc,
  Minus: 0xbd,
  Period: 0xbe,
  Slash: 0xbf,
  Backquote: 0xc0,
  BracketLeft: 0xdb,
  Backslash: 0xdc,
  BracketRight: 0xdd,
  Quote: 0xde,
};

function mapKeyboardVk(e: KeyboardEvent): { vk: number; extended: boolean } | null {
  const code = e.code || "";
  const extended = EXTENDED_CODES.has(code);

  // Map physical KeyboardEvent.code FIRST so local Chinese/Japanese IME (which reports
  // e.keyCode === 229 / VK_PROCESSKEY) never blocks typing into remote lockscreens or inputs.
  if (code.startsWith("Digit") && code.length === 6) {
    const ch = code.charCodeAt(5);
    if (ch >= 0x30 && ch <= 0x39) {
      return { vk: ch, extended: false };
    }
  }
  if (code.startsWith("Key") && code.length === 4) {
    const ch = code.charCodeAt(3);
    if (ch >= 0x41 && ch <= 0x5a) {
      return { vk: ch, extended: false };
    }
  }
  if (code.startsWith("Numpad") && code.length === 7) {
    const digit = code.charCodeAt(6) - 0x30;
    if (digit >= 0 && digit <= 9) {
      // When local user intends to enter a digit (NumLock on), send top-row digit VK so
      // remote lockscreen PIN/password boxes accept it regardless of remote NumLock state.
      if (e.key >= "0" && e.key <= "9") {
        return { vk: 0x30 + digit, extended: false };
      }
      return { vk: 0x60 + digit, extended: false };
    }
  }
  if (code.startsWith("F") && code.length >= 2 && code.length <= 3) {
    const fnNum = Number(code.slice(1));
    if (Number.isInteger(fnNum) && fnNum >= 1 && fnNum <= 24) {
      return { vk: 0x6f + fnNum, extended: false };
    }
  }
  if (code in CODE_TO_VK) {
    return { vk: CODE_TO_VK[code], extended };
  }

  const vk = e.keyCode || e.which;
  if (!vk || vk === 229) return null;
  return { vk, extended };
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

function sendMouseMoveRelativePacket(ws: WebSocket, dx: number, dy: number) {
  if (ws.readyState !== WebSocket.OPEN) return;
  const cdx = Math.max(-32767, Math.min(32767, Math.round(dx)));
  const cdy = Math.max(-32767, Math.min(32767, Math.round(dy)));
  if (cdx === 0 && cdy === 0) return;
  const buf = new ArrayBuffer(5);
  const view = new DataView(buf);
  view.setUint8(0, 0x14);
  view.setInt16(1, cdx, true);
  view.setInt16(3, cdy, true);
  ws.send(buf);
}

function sendMouseButtonRelativePacket(ws: WebSocket, button: number, down: boolean) {
  if (ws.readyState !== WebSocket.OPEN) return;
  const buf = new ArrayBuffer(3);
  const view = new DataView(buf);
  view.setUint8(0, 0x15);
  view.setUint8(1, button);
  view.setUint8(2, down ? 1 : 0);
  ws.send(buf);
}

export function RemoteViewer() {
  const { t } = useI18n();
  const params = new URLSearchParams(window.location.hash.split("?")[1] ?? "");
  const targetIp = params.get("ip") || "127.0.0.1";
  const streamPort = Number(params.get("port") || 48191);
  const secret = params.get("secret") || "";
  const targetName = params.get("target") || t("defaultTarget");
  const controllerName = params.get("controller") || "SteedDesk";
  const initWidth = Number(params.get("width") ?? 0);
  const initHeight = Number(params.get("height") ?? 0);
  const initFps = Number(params.get("fps") || 60);
  const initBitrate = Number(params.get("bitrate") || 12000);
  const initMode = (params.get("mode") || "auto") as QualityMode;
  const measuredMbps = params.get("mbps") || "-";
  const measuredRtt = params.get("rtt") || "-";
  const routeKind = params.get("route") || "p2p";
  const viewOnly = params.get("viewOnly") === "1" || params.get("viewOnly") === "true";

  const stageRef = useRef<HTMLDivElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const glRendererRef = useRef<WebGlCasRenderer | null>(null);
  const syncPhysicalCanvasRef = useRef<(() => void) | null>(null);
  const canvasPhysSizeRef = useRef<{ width: number; height: number }>({
    width: initWidth > 0 ? initWidth : 1920,
    height: initHeight > 0 ? initHeight : 1080,
  });
  const wsRef = useRef<WebSocket | null>(null);
  const decoderRef = useRef<VideoDecoder | null>(null);
  const lastMoveSentRef = useRef(0);
  const initialFittedRef = useRef(false);
  const currentStreamSizeRef = useRef<{ width: number; height: number }>({
    width: initWidth > 0 ? initWidth : 1920,
    height: initHeight > 0 ? initHeight : 1080,
  });

  const [qualityMode, setQualityMode] = useState<QualityMode>(initMode);
  const [sharpnessMode, setSharpnessMode] = useState<SharpnessMode>("auto");
  const [use2dFallback, setUse2dFallback] = useState(false);
  const sharpnessModeRef = useRef<SharpnessMode>("auto");
  const [hostSrcSize, setHostSrcSize] = useState<{ width: number; height: number } | null>(null);
  const [selectedRes, setSelectedRes] = useState<string>(
    initWidth > 0 && initHeight > 0 ? `${initWidth}x${initHeight}` : "native",
  );
  const [connState, setConnState] = useState<"connecting" | "streaming" | "error" | "closed">(
    "connecting",
  );
  const [statusError, setStatusError] = useState<string | null>(null);
  const [encoderLabel, setEncoderLabel] = useState("H.264");
  const [liveCodecFamily, setLiveCodecFamily] = useState("");
  const [liveKbps, setLiveKbps] = useState<number | null>(null);
  const [liveRtt, setLiveRtt] = useState<number | null>(null);
  const [resolutionLabel, setResolutionLabel] = useState(
    initWidth > 0 && initHeight > 0 ? `${initWidth}×${initHeight}` : "Native",
  );
  const [liveFps, setLiveFps] = useState(0);
  const [isFullscreen, setIsFullscreen] = useState(false);
  const [topbarHovered, setTopbarHovered] = useState(false);
  const [gameMode, setGameMode] = useState(false);
  const [showGameHint, setShowGameHint] = useState(false);
  const gameHintTimerRef = useRef<number | null>(null);
  const [clipboardEnabled, setClipboardEnabled] = useState(true);
  const [clipToast, setClipToast] = useState<ClipboardUiEvent | null>(null);
  const clipToastTimerRef = useRef<number | null>(null);

  // Remote Audio (WASAPI -> Controller, host speakers muted by default)
  const [audioMuted, setAudioMuted] = useState(false);
  const [hostAudioMuted, setHostAudioMuted] = useState(true);
  const [audioConnected, setAudioConnected] = useState(false);
  const audioPlayerRef = useRef<RemoteAudioPlayer | null>(null);

  // Privacy Screen (Curtain Mode)
  const [privacyActive, setPrivacyActive] = useState(false);
  const [privacyToast, setPrivacyToast] = useState<string | null>(null);
  const privacyToastTimerRef = useRef<number | null>(null);

  // Offline WinRT Screen OCR
  const [ocrSelecting, setOcrSelecting] = useState(false);
  const ocrSelectingRef = useRef(false);
  ocrSelectingRef.current = ocrSelecting;
  const [ocrDrag, setOcrDrag] = useState<{
    startX: number;
    startY: number;
    curX: number;
    curY: number;
  } | null>(null);
  const [ocrBusy, setOcrBusy] = useState(false);
  const [ocrResult, setOcrResult] = useState<OcrRecognitionResult | null>(null);
  const [ocrError, setOcrError] = useState<string | null>(null);
  const [ocrCopied, setOcrCopied] = useState(false);

  // Lightweight Remote PowerShell Terminal
  const [terminalOpen, setTerminalOpen] = useState(false);
  const [terminalStatus, setTerminalStatus] = useState<
    "disconnected" | "connecting" | "ready" | "error"
  >("disconnected");
  const [terminalChunks, setTerminalChunks] = useState<
    Array<{ id: number; stream: "stdout" | "stderr" | "cmd" | "sys"; text: string }>
  >([]);
  const [terminalInput, setTerminalInput] = useState("");
  const termWsRef = useRef<WebSocket | null>(null);
  const termOutRef = useRef<HTMLDivElement | null>(null);
  const termInputRef = useRef<HTMLInputElement | null>(null);
  const termHistoryRef = useRef<string[]>([]);
  const termHistoryIdxRef = useRef<number>(-1);
  const termSeqRef = useRef(1);

  const showPrivacyNotice = (msg: string) => {
    if (privacyToastTimerRef.current !== null) {
      window.clearTimeout(privacyToastTimerRef.current);
    }
    setPrivacyToast(msg);
    privacyToastTimerRef.current = window.setTimeout(() => {
      setPrivacyToast((cur) => (cur === msg ? null : cur));
    }, 4200);
  };

  useEffect(() => {
    return () => {
      if (privacyToastTimerRef.current !== null) {
        window.clearTimeout(privacyToastTimerRef.current);
      }
    };
  }, []);

  function appendTerminalChunk(stream: "stdout" | "stderr" | "cmd" | "sys", text: string) {
    const id = termSeqRef.current++;
    setTerminalChunks((prev) => {
      const next = [...prev, { id, stream, text }];
      return next.length > 600 ? next.slice(next.length - 600) : next;
    });
  }

  useEffect(() => {
    if (!terminalOpen) {
      try {
        termWsRef.current?.close();
      } catch {}
      termWsRef.current = null;
      setTerminalStatus("disconnected");
      return;
    }

    let disposed = false;
    setTerminalStatus("connecting");
    const wsUrl = `ws://${targetIp}:${streamPort}/terminal?secret=${encodeURIComponent(secret)}`;
    const tws = new WebSocket(wsUrl);
    termWsRef.current = tws;

    tws.onopen = () => {
      if (!disposed) {
        setTerminalStatus("ready");
        requestAnimationFrame(() => termInputRef.current?.focus());
      }
    };

    tws.onmessage = (ev) => {
      if (disposed || typeof ev.data !== "string") return;
      try {
        const msg = JSON.parse(ev.data) as {
          type?: string;
          stream?: "stdout" | "stderr";
          data?: string;
        };
        if (msg.type === "ready") {
          setTerminalStatus("ready");
        } else if (msg.type === "output" && typeof msg.data === "string") {
          appendTerminalChunk(msg.stream === "stderr" ? "stderr" : "stdout", msg.data);
        }
      } catch {}
    };

    tws.onerror = () => {
      if (!disposed) {
        setTerminalStatus("error");
      }
    };

    tws.onclose = () => {
      if (!disposed) {
        setTerminalStatus("disconnected");
      }
    };

    return () => {
      disposed = true;
      try {
        tws.close();
      } catch {}
      if (termWsRef.current === tws) {
        termWsRef.current = null;
      }
    };
  }, [terminalOpen, targetIp, streamPort, secret]);

  useEffect(() => {
    const el = termOutRef.current;
    if (el) {
      el.scrollTop = el.scrollHeight;
    }
  }, [terminalChunks]);

  function togglePrivacyScreen() {
    if (!wsRef.current || wsRef.current.readyState !== WebSocket.OPEN) return;
    wsRef.current.send(
      JSON.stringify({
        type: "set_privacy_screen",
        enabled: !privacyActive,
      }),
    );
  }

  function startOcrSelection() {
    if (document.pointerLockElement === canvasRef.current) {
      document.exitPointerLock?.();
    }
    setOcrError(null);
    setOcrResult(null);
    setOcrCopied(false);
    setOcrDrag(null);
    setOcrSelecting(true);
  }

  async function runOcrCapture(rectCss?: { x: number; y: number; w: number; h: number }) {
    const canvas = canvasRef.current;
    const stage = stageRef.current;
    if (!canvas || !stage) return;

    const stageRect = stage.getBoundingClientRect();
    if (stageRect.width <= 0 || stageRect.height <= 0) return;

    const streamSize = currentStreamSizeRef.current;
    const videoAspect =
      streamSize.width > 0 && streamSize.height > 0
        ? streamSize.width / streamSize.height
        : stageRect.width / stageRect.height;
    const stageAspect = stageRect.width / stageRect.height;
    let drawW = stageRect.width;
    let drawH = stageRect.height;
    let offsetX = 0;
    let offsetY = 0;
    if (stageAspect > videoAspect) {
      drawW = stageRect.height * videoAspect;
      offsetX = (stageRect.width - drawW) / 2;
    } else {
      drawH = stageRect.width / videoAspect;
      offsetY = (stageRect.height - drawH) / 2;
    }

    const sel = rectCss ?? { x: offsetX, y: offsetY, w: drawW, h: drawH };
    let sx = 0;
    let sy = 0;
    let sw = 0;
    let sh = 0;

    const glRenderer = glRendererRef.current;
    if (glRenderer && !glRenderer.isLost()) {
      // WebGL2 uses preserveDrawingBuffer: false, so redraw on the exact same tick before drawImage!
      const phys = syncCanvasToStage(canvas) ?? canvasPhysSizeRef.current;
      const eff = computeEffectiveSharpness(
        sharpnessModeRef.current,
        currentStreamSizeRef.current.width,
        phys.width,
      );
      glRenderer.redraw(eff);

      const scaleX = canvas.width / stageRect.width;
      const scaleY = canvas.height / stageRect.height;
      sx = Math.max(0, Math.min(canvas.width - 1, Math.round(sel.x * scaleX)));
      sy = Math.max(0, Math.min(canvas.height - 1, Math.round(sel.y * scaleY)));
      sw = Math.max(1, Math.min(canvas.width - sx, Math.round(sel.w * scaleX)));
      sh = Math.max(1, Math.min(canvas.height - sy, Math.round(sel.h * scaleY)));
    } else {
      const clampedLeft = Math.max(offsetX, Math.min(offsetX + drawW, sel.x));
      const clampedTop = Math.max(offsetY, Math.min(offsetY + drawH, sel.y));
      const clampedRight = Math.max(clampedLeft, Math.min(offsetX + drawW, sel.x + sel.w));
      const clampedBottom = Math.max(clampedTop, Math.min(offsetY + drawH, sel.y + sel.h));
      const scaleX = canvas.width / Math.max(1, drawW);
      const scaleY = canvas.height / Math.max(1, drawH);
      sx = Math.max(0, Math.min(canvas.width - 1, Math.round((clampedLeft - offsetX) * scaleX)));
      sy = Math.max(0, Math.min(canvas.height - 1, Math.round((clampedTop - offsetY) * scaleY)));
      sw = Math.max(1, Math.min(canvas.width - sx, Math.round((clampedRight - clampedLeft) * scaleX)));
      sh = Math.max(1, Math.min(canvas.height - sy, Math.round((clampedBottom - clampedTop) * scaleY)));
    }

    if (sw < 10 || sh < 10) {
      return;
    }

    const maxOcrSide = 2560;
    const scale = Math.min(1, maxOcrSide / Math.max(sw, sh));
    const out = document.createElement("canvas");
    out.width = Math.max(1, Math.round(sw * scale));
    out.height = Math.max(1, Math.round(sh * scale));
    const ctx = out.getContext("2d");
    if (!ctx) return;
    ctx.imageSmoothingEnabled = true;
    ctx.imageSmoothingQuality = "high";
    ctx.drawImage(canvas, sx, sy, sw, sh, 0, 0, out.width, out.height);

    setOcrSelecting(false);
    setOcrDrag(null);
    setOcrBusy(true);
    setOcrError(null);
    setOcrCopied(false);

    try {
      const blob = await new Promise<Blob | null>((resolve) => out.toBlob(resolve, "image/png"));
      if (!blob) {
        throw new Error("Failed to encode OCR snapshot");
      }
      const buf = await blob.arrayBuffer();
      const bytes = Array.from(new Uint8Array(buf));
      const res = await api.recognizeImageOcr(bytes);
      setOcrResult(res);
    } catch (err) {
      setOcrError(String(err));
    } finally {
      setOcrBusy(false);
    }
  }

  function handleOcrMouseDown(e: React.MouseEvent<HTMLDivElement>) {
    if (e.button !== 0) return;
    const stage = stageRef.current;
    if (!stage) return;
    const rect = stage.getBoundingClientRect();
    const x = Math.max(0, Math.min(rect.width, e.clientX - rect.left));
    const y = Math.max(0, Math.min(rect.height, e.clientY - rect.top));
    setOcrDrag({ startX: x, startY: y, curX: x, curY: y });
  }

  function handleOcrMouseMove(e: React.MouseEvent<HTMLDivElement>) {
    if (!ocrDrag) return;
    const stage = stageRef.current;
    if (!stage) return;
    const rect = stage.getBoundingClientRect();
    const x = Math.max(0, Math.min(rect.width, e.clientX - rect.left));
    const y = Math.max(0, Math.min(rect.height, e.clientY - rect.top));
    setOcrDrag((prev) => (prev ? { ...prev, curX: x, curY: y } : null));
  }

  function handleOcrMouseUp() {
    if (!ocrDrag) return;
    const x = Math.min(ocrDrag.startX, ocrDrag.curX);
    const y = Math.min(ocrDrag.startY, ocrDrag.curY);
    const w = Math.abs(ocrDrag.curX - ocrDrag.startX);
    const h = Math.abs(ocrDrag.curY - ocrDrag.startY);
    setOcrDrag(null);
    if (w >= 12 && h >= 12) {
      void runOcrCapture({ x, y, w, h });
    }
  }

  async function handleCopyOcrText() {
    if (!ocrResult?.text) return;
    try {
      await navigator.clipboard.writeText(ocrResult.text);
      setOcrCopied(true);
      window.setTimeout(() => setOcrCopied(false), 2000);
    } catch {}
  }

  function handleSendTerminalCommand(e?: React.FormEvent) {
    e?.preventDefault();
    const cmd = terminalInput;
    if (!termWsRef.current || termWsRef.current.readyState !== WebSocket.OPEN) return;
    if (cmd.trim().length > 0) {
      const hist = termHistoryRef.current;
      if (hist[hist.length - 1] !== cmd) {
        hist.push(cmd);
        if (hist.length > 80) hist.shift();
      }
      termHistoryIdxRef.current = -1;
    }
    appendTerminalChunk("cmd", `PS> ${cmd}\n`);
    termWsRef.current.send(JSON.stringify({ type: "input", data: `${cmd}\r\n` }));
    setTerminalInput("");
  }

  function handleInterruptTerminal() {
    if (!termWsRef.current || termWsRef.current.readyState !== WebSocket.OPEN) return;
    termWsRef.current.send(JSON.stringify({ type: "interrupt" }));
  }

  function handleTerminalInputKeyDown(e: React.KeyboardEvent<HTMLInputElement>) {
    if (e.key === "ArrowUp") {
      const hist = termHistoryRef.current;
      if (hist.length === 0) return;
      e.preventDefault();
      const nextIdx =
        termHistoryIdxRef.current === -1
          ? hist.length - 1
          : Math.max(0, termHistoryIdxRef.current - 1);
      termHistoryIdxRef.current = nextIdx;
      setTerminalInput(hist[nextIdx]);
    } else if (e.key === "ArrowDown") {
      const hist = termHistoryRef.current;
      if (termHistoryIdxRef.current === -1) return;
      e.preventDefault();
      const nextIdx = termHistoryIdxRef.current + 1;
      if (nextIdx >= hist.length) {
        termHistoryIdxRef.current = -1;
        setTerminalInput("");
      } else {
        termHistoryIdxRef.current = nextIdx;
        setTerminalInput(hist[nextIdx]);
      }
    } else if (e.ctrlKey && e.key.toLowerCase() === "c") {
      const el = e.currentTarget;
      if (el.selectionStart === el.selectionEnd) {
        e.preventDefault();
        handleInterruptTerminal();
      }
    }
  }

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    void listen<ClipboardUiEvent>("clipboard-event", (event) => {
      if (disposed) return;
      const ev = event.payload;
      if (ev.kind === "loopback_skipped") return;
      if (clipToastTimerRef.current !== null) {
        window.clearTimeout(clipToastTimerRef.current);
        clipToastTimerRef.current = null;
      }
      setClipToast(ev);
      if (ev.kind !== "offer_pending" && ev.kind !== "progress") {
        clipToastTimerRef.current = window.setTimeout(() => {
          setClipToast((cur) => (cur === ev ? null : cur));
        }, 3200);
      }
    }).then((fn) => {
      if (disposed) {
        fn();
      } else {
        unlisten = fn;
      }
    });
    return () => {
      disposed = true;
      if (unlisten) unlisten();
      if (clipToastTimerRef.current !== null) {
        window.clearTimeout(clipToastTimerRef.current);
      }
    };
  }, []);

  function formatBytesUi(bytes: number): string {
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
    if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
    return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
  }

  async function toggleClipboardSync() {
    const next = !clipboardEnabled;
    setClipboardEnabled(next);
    try {
      await api.setClipboardSyncEnabled(next);
    } catch {}
  }

  async function handleAcceptClipOffer(offerId: string) {
    try {
      await api.acceptClipboardOffer(offerId);
    } catch {}
  }

  async function handleDismissClipOffer(offerId: string) {
    setClipToast(null);
    try {
      await api.dismissClipboardOffer(offerId);
    } catch {}
  }

  function renderClipToastMessage(ev: ClipboardUiEvent): string {
    if (ev.kind === "synced_text") {
      return ev.direction === "inbound"
        ? t("clipboardSyncedTextIn")
        : t("clipboardSyncedTextOut");
    }
    if (ev.kind === "synced_image") {
      return ev.direction === "inbound"
        ? t("clipboardSyncedImgIn", { info: ev.label })
        : t("clipboardSyncedImgOut", { info: ev.label });
    }
    if (ev.kind === "synced_files") {
      const size = formatBytesUi(ev.total_bytes);
      return ev.direction === "inbound"
        ? t("clipboardSyncedFilesIn", { count: ev.file_count, size })
        : t("clipboardSyncedFilesOut", { count: ev.file_count, size });
    }
    if (ev.kind === "progress") {
      const pct =
        ev.total_bytes > 0
          ? Math.min(100, Math.round((ev.transferred_bytes / ev.total_bytes) * 100))
          : 0;
      const done = formatBytesUi(ev.transferred_bytes);
      const total = formatBytesUi(ev.total_bytes);
      return ev.direction === "inbound"
        ? t("clipboardProgressIn", { pct, done, total })
        : t("clipboardProgressOut", { pct, done, total });
    }
    if (ev.kind === "offer_pending") {
      const size = formatBytesUi(ev.total_bytes);
      return ev.direction === "inbound"
        ? t("clipboardOfferIn", { count: ev.file_count, size, name: ev.label })
        : t("clipboardOfferOut", { count: ev.file_count, size, name: ev.label });
    }
    return ev.label;
  }

  sharpnessModeRef.current = sharpnessMode;

  function syncCanvasToStage(canvas: HTMLCanvasElement): { width: number; height: number } | null {
    const target = stageRef.current ?? canvas;
    const rect = target.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return null;
    const dpr = window.devicePixelRatio || 1;
    const physW = Math.max(1, Math.round(rect.width * dpr));
    const physH = Math.max(1, Math.round(rect.height * dpr));
    canvasPhysSizeRef.current = { width: physW, height: physH };
    if (glRendererRef.current && (canvas.width !== physW || canvas.height !== physH)) {
      canvas.width = physW;
      canvas.height = physH;
    }
    return { width: physW, height: physH };
  }

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const renderer = WebGlCasRenderer.tryCreate(canvas);
    glRendererRef.current = renderer;
    setUse2dFallback(!renderer);

    const syncPhysicalCanvas = () => {
      const phys = syncCanvasToStage(canvas);
      if (!phys) return;
      if (glRendererRef.current && !glRendererRef.current.isLost()) {
        const eff = computeEffectiveSharpness(
          sharpnessModeRef.current,
          currentStreamSizeRef.current.width,
          phys.width,
        );
        glRendererRef.current.redraw(eff);
      }
    };
    syncPhysicalCanvasRef.current = syncPhysicalCanvas;

    const onContextLost = (e: Event) => {
      e.preventDefault();
      glRendererRef.current?.dispose();
      glRendererRef.current = null;
      setUse2dFallback(true);
    };

    syncPhysicalCanvas();
    const ro = new ResizeObserver(syncPhysicalCanvas);
    if (stageRef.current) {
      ro.observe(stageRef.current);
    }
    ro.observe(canvas);
    window.addEventListener("resize", syncPhysicalCanvas);
    canvas.addEventListener("webglcontextlost", onContextLost);

    // Re-sync physical canvas & CAS sharpness when dragging across monitors with different DPI scaling
    let dprMql: MediaQueryList | null = null;
    const onDprChange = () => {
      syncPhysicalCanvas();
      bindDprWatcher();
    };
    const bindDprWatcher = () => {
      dprMql?.removeEventListener("change", onDprChange);
      if (typeof window.matchMedia === "function") {
        dprMql = window.matchMedia(`(resolution: ${window.devicePixelRatio || 1}dppx)`);
        dprMql.addEventListener("change", onDprChange);
      }
    };
    bindDprWatcher();

    return () => {
      syncPhysicalCanvasRef.current = null;
      ro.disconnect();
      window.removeEventListener("resize", syncPhysicalCanvas);
      canvas.removeEventListener("webglcontextlost", onContextLost);
      dprMql?.removeEventListener("change", onDprChange);
      glRendererRef.current?.dispose();
      glRendererRef.current = null;
    };
  }, []);

  useEffect(() => {
    const phys = canvasPhysSizeRef.current;
    const eff = computeEffectiveSharpness(
      sharpnessMode,
      currentStreamSizeRef.current.width,
      phys.width,
    );
    glRendererRef.current?.redraw(eff);
  }, [sharpnessMode]);

  const resolutionOptions = useMemo(() => {
    if (!hostSrcSize) {
      return [{ key: "native", label: "..." }];
    }
    const { width, height } = hostSrcSize;
    const tag = classifyResolutionTag(width, height);
    const nativeLabel = tag
      ? t("nativeResolution", { tag, w: width, h: height })
      : t("nativeResolutionPlain", { w: width, h: height });

    const opts = [{ key: "native", label: nativeLabel }];
    for (const step of STANDARD_RES_STEPS) {
      if (width > step.width && height > step.height) {
        opts.push({ key: step.key, label: step.label });
      }
    }
    return opts;
  }, [hostSrcSize, t]);

  useEffect(() => {
    let closed = false;
    let decodedFramesInWindow = 0;
    let decodedSinceConfig = 0;
    let fallbackSent = false;
    let hasKeyframe = false;
    let configuredCodec = "";
    let configuredWidth = 0;
    let configuredHeight = 0;
    let lastReportedFps = 0;
    let activeWs: WebSocket | null = null;

    const fpsTimer = setInterval(() => {
      lastReportedFps = decodedFramesInWindow;
      setLiveFps(decodedFramesInWindow);
      decodedFramesInWindow = 0;
    }, 1000);

    const statsTimer = setInterval(() => {
      if (activeWs && activeWs.readyState === WebSocket.OPEN) {
        activeWs.send(
          JSON.stringify({
            type: "client_stats",
            decode_queue: decoderRef.current?.decodeQueueSize ?? 0,
            recv_fps: lastReportedFps,
          }),
        );
      }
    }, 250);

    function ensureDecoder(codec: string, width = 0, height = 0) {
      const effWidth = width > 0 ? width : currentStreamSizeRef.current.width;
      const effHeight = height > 0 ? height : currentStreamSizeRef.current.height;
      const sameConfig =
        decoderRef.current &&
        decoderRef.current.state === "configured" &&
        configuredCodec === codec &&
        (effWidth <= 0 || configuredWidth === effWidth) &&
        (effHeight <= 0 || configuredHeight === effHeight);
      if (sameConfig) {
        return;
      }
      if (decoderRef.current && decoderRef.current.state !== "closed") {
        try {
          decoderRef.current.close();
        } catch {}
      }
      hasKeyframe = false;
      decodedSinceConfig = 0;
      configuredCodec = codec;
      configuredWidth = effWidth;
      configuredHeight = effHeight;
      const decoder = new VideoDecoder({
        output: (frame) => {
          const isHevc = configuredCodec.startsWith("hev1") || configuredCodec.startsWith("hvc1");
          // Safety net: if a Windows hardware HEVC decoder still crops >720p frames to a smaller
          // visibleRect (e.g. 1280x720), immediately fall back to H.264 instead of showing a cropped screen.
          if (
            isHevc &&
            configuredWidth > 0 &&
            configuredHeight > 0 &&
            (frame.displayWidth + 16 < configuredWidth || frame.displayHeight + 16 < configuredHeight)
          ) {
            frame.close();
            if (!fallbackSent && activeWs?.readyState === WebSocket.OPEN) {
              fallbackSent = true;
              activeWs.send(JSON.stringify({ type: "fallback_h264" }));
            }
            return;
          }

          const canvas = canvasRef.current;
          if (canvas) {
            const prevSize = currentStreamSizeRef.current;
            if (prevSize.width !== frame.displayWidth || prevSize.height !== frame.displayHeight) {
              currentStreamSizeRef.current = {
                width: frame.displayWidth,
                height: frame.displayHeight,
              };
              setResolutionLabel(`${frame.displayWidth}×${frame.displayHeight}`);
            }

            let rendered = false;
            const glRenderer = glRendererRef.current;
            if (glRenderer && !glRenderer.isLost()) {
              const phys = canvasPhysSizeRef.current;
              const eff = computeEffectiveSharpness(
                sharpnessModeRef.current,
                frame.displayWidth,
                phys.width,
              );
              rendered = glRenderer.renderFrame(frame, eff);
              if (!rendered) {
                glRenderer.dispose();
                glRendererRef.current = null;
                setUse2dFallback(true);
              }
            }
            if (!rendered) {
              if (canvas.width !== frame.displayWidth || canvas.height !== frame.displayHeight) {
                canvas.width = frame.displayWidth;
                canvas.height = frame.displayHeight;
              }
              const ctx = canvas.getContext("2d", { alpha: false });
              if (ctx) {
                ctx.imageSmoothingEnabled = true;
                ctx.imageSmoothingQuality = "high";
                ctx.drawImage(frame, 0, 0, canvas.width, canvas.height);
              }
            }
          }
          decodedFramesInWindow += 1;
          decodedSinceConfig += 1;
          frame.close();
        },
        error: (err) => {
          hasKeyframe = false;
          const isHevc = configuredCodec.startsWith("hev1") || configuredCodec.startsWith("hvc1");
          if (isHevc && decodedSinceConfig === 0 && !fallbackSent) {
            fallbackSent = true;
            if (activeWs?.readyState === WebSocket.OPEN) {
              activeWs.send(JSON.stringify({ type: "fallback_h264" }));
            }
            return;
          }
          setStatusError(String(err));
          if (activeWs?.readyState === WebSocket.OPEN) {
            activeWs.send(JSON.stringify({ type: "request_keyframe" }));
          }
        },
      });
      const decoderConfig: VideoDecoderConfig = {
        codec,
        hardwareAcceleration: "prefer-hardware",
        optimizeForLatency: true,
      };
      if (effWidth > 0 && effHeight > 0) {
        decoderConfig.codedWidth = effWidth;
        decoderConfig.codedHeight = effHeight;
        decoderConfig.displayAspectWidth = effWidth;
        decoderConfig.displayAspectHeight = effHeight;
      }
      decoder.configure(decoderConfig);
      decoderRef.current = decoder;
    }

    async function probeSupportedCodecs(): Promise<string> {
      try {
        if (typeof VideoDecoder?.isConfigSupported === "function") {
          for (const hevc of ["hev1.1.6.L150.B0", "hev1.1.6.L123.B0", "hev1.1.6.L120.B0"]) {
            const res = await VideoDecoder.isConfigSupported({
              codec: hevc,
              codedWidth: 1920,
              codedHeight: 1080,
              hardwareAcceleration: "prefer-hardware",
              optimizeForLatency: true,
            });
            if (res.supported) {
              return "hevc,h264";
            }
          }
        }
      } catch {}
      return "h264";
    }

    void (async () => {
      const codecs = await probeSupportedCodecs();
      if (closed) return;

      const wsUrl =
        `ws://${targetIp}:${streamPort}/stream` +
        `?secret=${encodeURIComponent(secret)}` +
        `&controller=${encodeURIComponent(controllerName)}` +
        `&width=${initWidth}&height=${initHeight}&fps=${initFps}&bitrate=${initBitrate}` +
        `&codecs=${encodeURIComponent(codecs)}&abr=${initMode === "auto" ? 1 : 0}` +
        `&view_only=${viewOnly ? 1 : 0}`;

      const ws = new WebSocket(wsUrl);
      ws.binaryType = "arraybuffer";
      activeWs = ws;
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
              codec_family?: string;
              encoder?: string;
              width?: number;
              height?: number;
              src_width?: number;
              src_height?: number;
              ts_ms?: number;
              actual_kbps?: number;
              target_kbps?: number;
              rtt_ms?: number;
              active?: boolean;
              reason?: string;
              message?: string;
            };
            if (msg.type === "privacy_screen_state") {
              const active = Boolean(msg.active);
              setPrivacyActive(active);
              if (active && msg.reason === "enabled") {
                showPrivacyNotice(t("privacyEnabledToast"));
              } else if (!active && msg.reason === "local_hotkey") {
                showPrivacyNotice(t("privacyExitedLocal"));
              } else if (msg.reason === "error") {
                showPrivacyNotice(t("privacyError", { msg: msg.message || "unknown" }));
              }
              return;
            }
            if (msg.type === "ping") {
              if (typeof msg.ts_ms === "number" && ws.readyState === WebSocket.OPEN) {
                ws.send(JSON.stringify({ type: "pong", ts_ms: msg.ts_ms }));
              }
              return;
            }
            if (msg.type === "telemetry") {
              if (typeof msg.actual_kbps === "number") {
                setLiveKbps(msg.actual_kbps);
              }
              if (typeof msg.rtt_ms === "number") {
                setLiveRtt(msg.rtt_ms);
              }
              if (msg.codec) {
                setLiveCodecFamily(msg.codec);
              }
              if (msg.encoder) {
                setEncoderLabel(msg.encoder);
              }
              return;
            }
            if (msg.type === "hello") {
              if (msg.encoder) setEncoderLabel(msg.encoder);
              if (msg.codec_family) setLiveCodecFamily(msg.codec_family);
              if (msg.src_width && msg.src_height) {
                setHostSrcSize({ width: msg.src_width, height: msg.src_height });
              }
              if (msg.width && msg.height) {
                currentStreamSizeRef.current = { width: msg.width, height: msg.height };
                setResolutionLabel(`${msg.width}×${msg.height}`);
                if (msg.src_width && msg.src_height) {
                  const isNative =
                    Math.abs(msg.width - msg.src_width) <= 1 &&
                    Math.abs(msg.height - msg.src_height) <= 1;
                  setSelectedRes(isNative ? "native" : `${msg.width}x${msg.height}`);
                }
                if (!initialFittedRef.current) {
                  initialFittedRef.current = true;
                  void api
                    .fitViewerWindow(msg.width, msg.height, 44)
                    .then((fitMode) => {
                      if (!closed) {
                        setIsFullscreen(fitMode === "fullscreen");
                        requestAnimationFrame(() => syncPhysicalCanvasRef.current?.());
                        setTimeout(() => syncPhysicalCanvasRef.current?.(), 80);
                      }
                    })
                    .catch(() => {});
                }
              }
              ensureDecoder(msg.codec || "avc1.4D0028", msg.width ?? 0, msg.height ?? 0);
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
        const pktWidth = view.getUint16(2, true);
        const pktHeight = view.getUint16(4, true);
        const tsLo = view.getUint32(6, true);
        const tsHi = view.getUint32(10, true);
        const timestampUs = tsHi * 4294967296 + tsLo;

        const dimChangedOnKey =
          isKey &&
          pktWidth > 0 &&
          pktHeight > 0 &&
          (configuredWidth !== pktWidth || configuredHeight !== pktHeight);
        if (!decoderRef.current || decoderRef.current.state !== "configured" || dimChangedOnKey) {
          ensureDecoder(configuredCodec || "avc1.4D0028", pktWidth, pktHeight);
        }
        const decoder = decoderRef.current;
        if (!decoder) return;

        if (!hasKeyframe) {
          if (!isKey) {
            return;
          }
          hasKeyframe = true;
        }

        if (decoder.decodeQueueSize > 8 && !isKey) {
          hasKeyframe = false;
          ws.send(JSON.stringify({ type: "request_keyframe" }));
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
          setPrivacyActive(false);
          setConnState("closed");
        }
      };
    })();

    return () => {
      closed = true;
      clearInterval(fpsTimer);
      clearInterval(statsTimer);
      try {
        activeWs?.close();
      } catch {}
      if (decoderRef.current && decoderRef.current.state !== "closed") {
        try {
          decoderRef.current.close();
        } catch {}
      }
    };
  }, [targetIp, streamPort, secret, controllerName, initWidth, initHeight, initFps, initBitrate, initMode]);

  useEffect(() => {
    if (connState !== "streaming") {
      audioPlayerRef.current?.dispose();
      audioPlayerRef.current = null;
      setAudioConnected(false);
      return;
    }

    const audioCodec = routeKind === "lan" ? "pcm16" : "ima_adpcm";
    const muteHostParam = viewOnly ? "0" : "1";
    const audioUrl =
      `ws://${targetIp}:${streamPort}/audio` +
      `?secret=${encodeURIComponent(secret)}&mute_host=${muteHostParam}&codec=${audioCodec}`;

    const player = new RemoteAudioPlayer(audioUrl, !viewOnly, (st) => {
      setAudioConnected(st.connected);
      setHostAudioMuted(st.hostMuted);
    });
    player.setLocalMuted(audioMuted);
    audioPlayerRef.current = player;

    return () => {
      player.dispose();
      if (audioPlayerRef.current === player) {
        audioPlayerRef.current = null;
      }
      setAudioConnected(false);
    };
  }, [connState, targetIp, streamPort, secret, routeKind, viewOnly]);

  useEffect(() => {
    const onPointerLockChange = () => {
      const locked = document.pointerLockElement === canvasRef.current;
      setGameMode(locked);
      if (locked) {
        setTopbarHovered(false);
        setShowGameHint(true);
        if (gameHintTimerRef.current !== null) {
          window.clearTimeout(gameHintTimerRef.current);
        }
        gameHintTimerRef.current = window.setTimeout(() => {
          setShowGameHint(false);
        }, 2800);
      } else {
        setShowGameHint(false);
      }
    };
    document.addEventListener("pointerlockchange", onPointerLockChange);
    return () => {
      document.removeEventListener("pointerlockchange", onPointerLockChange);
      if (gameHintTimerRef.current !== null) {
        window.clearTimeout(gameHintTimerRef.current);
      }
    };
  }, []);

  function toggleGameMode() {
    if (viewOnly) return;
    const canvas = canvasRef.current;
    if (!canvas) return;
    if (document.pointerLockElement === canvas) {
      document.exitPointerLock?.();
    } else {
      canvas.focus();
      try {
        const res = canvas.requestPointerLock?.() as unknown as Promise<void> | undefined;
        if (res && typeof res.catch === "function") {
          res.catch(() => {});
        }
      } catch {}
    }
  }

  useEffect(() => {
    const isLocalInputFocused = (evTarget: EventTarget | null) => {
      const el = (evTarget as HTMLElement | null) ?? (document.activeElement as HTMLElement | null);
      if (!el) return false;
      return (
        el.tagName === "SELECT" ||
        el.tagName === "INPUT" ||
        el.tagName === "TEXTAREA" ||
        el.isContentEditable
      );
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (ocrSelectingRef.current) {
        if (e.code === "Escape") {
          e.preventDefault();
          setOcrSelecting(false);
          setOcrDrag(null);
        }
        return;
      }
      if (viewOnly) return;
      if (e.ctrlKey && e.altKey && e.code === "KeyG") {
        e.preventDefault();
        toggleGameMode();
        return;
      }
      if (!wsRef.current || wsRef.current.readyState !== WebSocket.OPEN) return;
      if (isLocalInputFocused(e.target)) return;
      audioPlayerRef.current?.unlock();
      const mapped = mapKeyboardVk(e);
      if (!mapped) return;
      e.preventDefault();
      sendKeyPacket(wsRef.current, mapped.vk, true, mapped.extended);
    };

    const onKeyUp = (e: KeyboardEvent) => {
      if (ocrSelectingRef.current || viewOnly) return;
      if (!wsRef.current || wsRef.current.readyState !== WebSocket.OPEN) return;
      if (isLocalInputFocused(e.target)) return;
      audioPlayerRef.current?.unlock();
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
    const target = stageRef.current ?? canvasRef.current;
    const streamSize = currentStreamSizeRef.current;
    if (!target || streamSize.width <= 0 || streamSize.height <= 0) return null;
    const rect = target.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return null;

    const videoAspect = streamSize.width / streamSize.height;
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
    if (viewOnly || !wsRef.current) return;
    if (document.pointerLockElement === canvasRef.current) {
      sendMouseMoveRelativePacket(wsRef.current, e.movementX, e.movementY);
      return;
    }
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
    audioPlayerRef.current?.unlock();
    if (viewOnly || !wsRef.current) return;
    if (document.pointerLockElement === canvasRef.current) {
      sendMouseButtonRelativePacket(wsRef.current, e.button, true);
      return;
    }
    const coords = getNormalizedCoords(e.clientX, e.clientY);
    if (coords) {
      sendMouseButtonPacket(wsRef.current, e.button, true, coords[0], coords[1]);
    }
  }

  function handleMouseUp(e: React.MouseEvent<HTMLCanvasElement>) {
    e.preventDefault();
    if (viewOnly || !wsRef.current) return;
    if (document.pointerLockElement === canvasRef.current) {
      sendMouseButtonRelativePacket(wsRef.current, e.button, false);
      return;
    }
    const coords = getNormalizedCoords(e.clientX, e.clientY);
    if (coords) {
      sendMouseButtonPacket(wsRef.current, e.button, false, coords[0], coords[1]);
    }
  }

  function handleWheel(e: React.WheelEvent<HTMLCanvasElement>) {
    e.preventDefault();
    if (viewOnly || !wsRef.current) return;
    const dy = e.deltaY !== 0 ? Math.sign(-e.deltaY) * 120 : 0;
    const dx = e.deltaX !== 0 ? Math.sign(e.deltaX) * 120 : 0;
    if (dx !== 0 || dy !== 0) {
      sendWheelPacket(wsRef.current, dx, dy);
    }
  }

  function sendStreamConfig(resKey: string, nextMode: QualityMode) {
    if (!wsRef.current || wsRef.current.readyState !== WebSocket.OPEN) return;
    const { maxWidth, maxHeight } = parseResolutionKey(resKey, hostSrcSize);
    const rate =
      nextMode === "auto"
        ? { fps: initFps, bitrate_kbps: initBitrate }
        : QUALITY_PRESETS[nextMode];
    wsRef.current.send(
      JSON.stringify({
        type: "config",
        max_width: maxWidth,
        max_height: maxHeight,
        fps: rate.fps,
        bitrate_kbps: rate.bitrate_kbps,
        auto_abr: nextMode === "auto",
        user_res_locked: resKey !== "native" || nextMode !== "auto",
      }),
    );
  }

  function cycleSharpness() {
    setSharpnessMode((prev) => (prev === "auto" ? "strong" : prev === "strong" ? "off" : "auto"));
  }

  function handleQualityChange(nextMode: QualityMode) {
    setQualityMode(nextMode);
    sendStreamConfig(selectedRes, nextMode);
  }

  function handleResolutionChange(nextRes: string) {
    setSelectedRes(nextRes);
    sendStreamConfig(nextRes, qualityMode);
  }

  async function handleFitNativeWindow() {
    const size = currentStreamSizeRef.current;
    try {
      const mode = await api.fitViewerWindow(size.width, size.height, 44);
      setIsFullscreen(mode === "fullscreen");
      requestAnimationFrame(() => syncPhysicalCanvasRef.current?.());
      setTimeout(() => syncPhysicalCanvasRef.current?.(), 80);
    } catch {}
  }

  async function toggleFullscreen() {
    const next = !isFullscreen;
    try {
      await api.setViewerFullscreen(next);
      setIsFullscreen(next);
      if (!next) {
        setTopbarHovered(false);
      }
      requestAnimationFrame(() => syncPhysicalCanvasRef.current?.());
      setTimeout(() => syncPhysicalCanvasRef.current?.(), 80);
    } catch {}
  }

  function toggleLocalAudioMute() {
    const next = !audioMuted;
    setAudioMuted(next);
    audioPlayerRef.current?.setLocalMuted(next);
  }

  function toggleHostSpeakerMute() {
    if (viewOnly) return;
    const next = !hostAudioMuted;
    setHostAudioMuted(next);
    audioPlayerRef.current?.setHostMuted(next);
  }

  async function handleDisconnect() {
    audioPlayerRef.current?.dispose();
    audioPlayerRef.current = null;
    try {
      wsRef.current?.close();
    } catch {}
    try {
      termWsRef.current?.close();
    } catch {}
    await api.disconnectSession();
    await api.closeCurrentWindow();
  }

  const showTopbar = !isFullscreen || topbarHovered || connState !== "streaming";

  return (
    <div className={`viewer-shell ${isFullscreen ? "fullscreen-mode" : ""}`}>
      {isFullscreen && (
        <div
          className="viewer-top-pill"
          onMouseEnter={() => setTopbarHovered(true)}
          title={targetName}
        >
          <span className="pill-grip" />
        </div>
      )}

      <header
        className={`viewer-topbar ${showTopbar ? "visible" : ""}`}
        onMouseEnter={() => setTopbarHovered(true)}
        onMouseLeave={() => setTopbarHovered(false)}
      >
        <div className="viewer-title-group">
          <span
            className={`dot-label viewer-target-label ${connState === "streaming" ? "online" : "warn"}`}
            title={targetName}
          >
            <i className="dot" />
            <span className="viewer-target-name">{targetName}</span>
          </span>
          <span className="viewer-stat">
            <Activity size={13} />
            {resolutionLabel} · {liveFps}fps ·{" "}
            {liveKbps !== null
              ? liveKbps >= 1000
                ? `${(liveKbps / 1000).toFixed(1)}Mbps`
                : `${liveKbps}Kbps`
              : `${measuredMbps}Mbps`}{" "}
            · {liveRtt !== null ? liveRtt : measuredRtt}ms
          </span>
          <span
            className="viewer-badge"
            title={liveCodecFamily ? `${liveCodecFamily} · ${encoderLabel}` : encoderLabel}
          >
            {liveCodecFamily ? `${liveCodecFamily} · ${encoderLabel}` : encoderLabel}
          </span>
          {routeKind === "lan" && (
            <span className="viewer-badge lan">{t("lanDirectBadge")}</span>
          )}
          {viewOnly && (
            <span className="viewer-badge view-only">{t("viewOnlyBadge")}</span>
          )}
        </div>

        <div className="viewer-controls">
          {!viewOnly && (
            <>
              <button
                type="button"
                className={`toolbar-btn ${clipboardEnabled ? "active" : ""}`}
                onClick={() => void toggleClipboardSync()}
                title={t("clipboardSyncTitle")}
              >
                <Clipboard size={14} />
                <span className="btn-label-collapsible">{t("clipboardSync")}</span>
              </button>

              <button
                type="button"
                className={`toolbar-btn ${privacyActive ? "active" : ""}`}
                disabled={connState !== "streaming"}
                onClick={togglePrivacyScreen}
                title={t("privacyScreenTitle")}
              >
                {privacyActive ? <EyeOff size={14} /> : <Eye size={14} />}
                <span className="btn-label-collapsible">
                  {privacyActive ? t("privacyScreenOn") : t("privacyScreen")}
                </span>
              </button>
            </>
          )}

          <button
            type="button"
            className={`toolbar-btn ${ocrSelecting || ocrResult ? "active" : ""}`}
            disabled={connState !== "streaming" || ocrBusy}
            onClick={() => {
              if (ocrSelecting) {
                setOcrSelecting(false);
                setOcrDrag(null);
              } else {
                startOcrSelection();
              }
            }}
            title={t("ocrBtnTitle")}
          >
            <ScanText size={14} />
            <span className="btn-label-collapsible">{t("ocrBtn")}</span>
          </button>

          {!viewOnly && (
            <>
              <button
                type="button"
                className={`toolbar-btn ${terminalOpen ? "active" : ""}`}
                disabled={connState !== "streaming"}
                onClick={() => setTerminalOpen((prev) => !prev)}
                title={t("terminalBtnTitle")}
              >
                <Terminal size={14} />
                <span className="btn-label-collapsible">{t("terminalBtn")}</span>
              </button>

              <button
                type="button"
                className={`toolbar-btn ${gameMode ? "active" : ""}`}
                onClick={toggleGameMode}
                title={t("gameModeTitle")}
              >
                <Gamepad2 size={14} />
                <span className="btn-label-collapsible">
                  {gameMode ? t("gameModeOn") : t("gameMode")}
                </span>
              </button>
            </>
          )}

          <button
            type="button"
            className={`toolbar-btn ${!audioMuted && audioConnected ? "active" : ""}`}
            disabled={connState !== "streaming"}
            onClick={toggleLocalAudioMute}
            title={
              audioMuted
                ? t("unmute")
                : hostAudioMuted
                  ? `${t("mute")} · ${t("audioBadge")}`
                  : t("mute")
            }
          >
            {audioMuted ? <VolumeX size={14} /> : <Volume2 size={14} />}
            <span className="btn-label-collapsible">
              {audioMuted ? t("mute") : t("audioTitle")}
            </span>
          </button>

          {!viewOnly && audioConnected && (
            <button
              type="button"
              className={`toolbar-btn ${hostAudioMuted ? "active" : ""}`}
              onClick={toggleHostSpeakerMute}
              title={t("audioDesc")}
            >
              {hostAudioMuted ? <VolumeX size={13} /> : <Volume2 size={13} />}
              <span className="btn-label-collapsible">
                {hostAudioMuted ? "被控静音" : "被控外放"}
              </span>
            </button>
          )}

          <button
            type="button"
            className="toolbar-btn"
            onClick={cycleSharpness}
            title={`CAS: ${
              sharpnessMode === "auto"
                ? t("sharpnessAuto")
                : sharpnessMode === "strong"
                  ? t("sharpnessStrong")
                  : t("sharpnessOff")
            }`}
          >
            <Sparkles size={14} />
            <span className="btn-label-collapsible">
              {sharpnessMode === "auto"
                ? t("sharpnessAuto")
                : sharpnessMode === "strong"
                  ? t("sharpnessStrong")
                  : t("sharpnessOff")}
            </span>
          </button>

          <select
            className="toolbar-select"
            value={selectedRes}
            disabled={!hostSrcSize}
            onChange={(e) => handleResolutionChange(e.target.value)}
          >
            {resolutionOptions.map((opt) => (
              <option key={opt.key} value={opt.key}>
                {opt.label}
              </option>
            ))}
          </select>

          <select
            className="toolbar-select"
            value={qualityMode}
            onChange={(e) => handleQualityChange(e.target.value as QualityMode)}
          >
            <option value="auto">{t("qualityAuto")}</option>
            <option value="lan">{t("qualityLan")}</option>
            <option value="ultra">{t("qualityUltra")}</option>
            <option value="high">{t("qualityHigh")}</option>
            <option value="balanced">{t("qualityBalanced")}</option>
            <option value="smooth">{t("qualitySmooth")}</option>
          </select>

          <button
            type="button"
            className="toolbar-btn"
            onClick={() => void handleFitNativeWindow()}
            title={t("fitWindow1to1")}
          >
            <Monitor size={14} />
            <span className="btn-label-collapsible">{t("fitWindow1to1")}</span>
          </button>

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
            title={t("disconnect")}
          >
            <Power size={14} />
            <span className="btn-label-collapsible">{t("disconnect")}</span>
          </button>
        </div>
      </header>

      <div className="viewer-stage" ref={stageRef}>
        <canvas
          ref={canvasRef}
          tabIndex={0}
          className={`viewer-canvas ${use2dFallback ? "canvas-2d" : ""} ${viewOnly ? "view-only" : ""}`}
          onMouseMove={handleMouseMove}
          onMouseDown={handleMouseDown}
          onMouseUp={handleMouseUp}
          onWheel={handleWheel}
          onContextMenu={(e) => e.preventDefault()}
        />

        {showGameHint && (
          <div className="viewer-game-toast">
            <Gamepad2 size={15} />
            <span>{t("gameModeHint")}</span>
          </div>
        )}

        {privacyToast && (
          <div className="viewer-game-toast" style={{ top: showGameHint ? 56 : 18 }}>
            <EyeOff size={15} />
            <span>{privacyToast}</span>
          </div>
        )}

        {ocrSelecting && (
          <div
            className="viewer-ocr-overlay"
            onMouseDown={handleOcrMouseDown}
            onMouseMove={handleOcrMouseMove}
            onMouseUp={handleOcrMouseUp}
          >
            <div
              className="viewer-ocr-banner"
              onMouseDown={(e) => e.stopPropagation()}
              onMouseUp={(e) => e.stopPropagation()}
            >
              <ScanText size={14} style={{ color: "#38bdf8" }} />
              <span>{t("ocrSelectHint")}</span>
              <button
                type="button"
                className="toolbar-btn active"
                onClick={() => void runOcrCapture()}
              >
                {t("ocrFullScreen")}
              </button>
              <button
                type="button"
                className="toolbar-btn"
                onClick={() => {
                  setOcrSelecting(false);
                  setOcrDrag(null);
                }}
              >
                {t("ocrCancel")}
              </button>
            </div>
            {ocrDrag && (
              <div
                className="viewer-ocr-selection-box"
                style={{
                  left: Math.min(ocrDrag.startX, ocrDrag.curX),
                  top: Math.min(ocrDrag.startY, ocrDrag.curY),
                  width: Math.abs(ocrDrag.curX - ocrDrag.startX),
                  height: Math.abs(ocrDrag.curY - ocrDrag.startY),
                }}
              />
            )}
          </div>
        )}

        {(ocrBusy || ocrResult || ocrError) && (
          <div className="viewer-ocr-panel" onMouseDown={(e) => e.stopPropagation()}>
            <div className="viewer-ocr-panel-head">
              <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
                <ScanText size={14} style={{ color: "#38bdf8" }} />
                {t("ocrTitle")}
                {ocrResult && (
                  <span className="viewer-ocr-meta">
                    {t("ocrMeta", {
                      lang: ocrResult.language,
                      lines: ocrResult.line_count,
                      ms: ocrResult.elapsed_ms,
                    })}
                  </span>
                )}
              </span>
              <button
                type="button"
                className="toolbar-btn"
                onClick={() => {
                  setOcrResult(null);
                  setOcrError(null);
                }}
                title={t("ocrCancel")}
              >
                <X size={13} />
              </button>
            </div>

            {ocrBusy ? (
              <div style={{ fontSize: 12, color: "#cbd5e1", padding: "12px 4px" }}>
                {t("ocrRecognizing")}
              </div>
            ) : ocrError ? (
              <div style={{ fontSize: 12, color: "#fca5a5", padding: "6px 2px" }}>{ocrError}</div>
            ) : (
              <textarea
                className="viewer-ocr-textarea"
                value={ocrResult?.text || ""}
                placeholder={t("ocrEmpty")}
                onChange={(e) =>
                  setOcrResult((prev) => (prev ? { ...prev, text: e.target.value } : prev))
                }
              />
            )}

            {!ocrBusy && (
              <div className="viewer-ocr-actions">
                <button type="button" className="toolbar-btn" onClick={startOcrSelection}>
                  <ScanText size={13} />
                  {t("ocrReselect")}
                </button>
                {ocrResult?.text && (
                  <button
                    type="button"
                    className="toolbar-btn active"
                    onClick={() => void handleCopyOcrText()}
                  >
                    {ocrCopied ? <Check size={13} /> : <Copy size={13} />}
                    {ocrCopied ? t("ocrCopied") : t("ocrCopyBtn")}
                  </button>
                )}
              </div>
            )}
          </div>
        )}

        {terminalOpen && (
          <div className="viewer-terminal-drawer" onMouseDown={(e) => e.stopPropagation()}>
            <div className="viewer-terminal-head">
              <div className="viewer-terminal-head-left">
                <Terminal size={14} style={{ color: "#38bdf8" }} />
                <span>{t("terminalTitle")}</span>
                <span className="viewer-ocr-meta">
                  {terminalStatus === "connecting"
                    ? t("terminalConnecting")
                    : terminalStatus === "ready"
                      ? "PowerShell UTF-8"
                      : t("terminalDisconnected")}
                </span>
              </div>
              <div className="viewer-terminal-head-actions">
                <button
                  type="button"
                  className="toolbar-btn"
                  onClick={handleInterruptTerminal}
                  disabled={terminalStatus !== "ready"}
                >
                  {t("terminalInterrupt")}
                </button>
                <button
                  type="button"
                  className="toolbar-btn"
                  onClick={() => setTerminalChunks([])}
                >
                  {t("terminalClear")}
                </button>
                <button
                  type="button"
                  className="toolbar-btn"
                  onClick={() => setTerminalOpen(false)}
                >
                  <X size={13} />
                </button>
              </div>
            </div>

            <div className="viewer-terminal-output" ref={termOutRef}>
              {terminalChunks.map((c) => (
                <span key={c.id} className={`viewer-terminal-chunk ${c.stream}`}>
                  {c.text}
                </span>
              ))}
            </div>

            <form className="viewer-terminal-input-row" onSubmit={handleSendTerminalCommand}>
              <span className="viewer-terminal-prompt">PS&gt;</span>
              <input
                ref={termInputRef}
                type="text"
                className="viewer-terminal-input"
                value={terminalInput}
                onChange={(e) => setTerminalInput(e.target.value)}
                onKeyDown={handleTerminalInputKeyDown}
                placeholder={t("terminalPlaceholder")}
                disabled={terminalStatus !== "ready"}
                autoComplete="off"
                spellCheck={false}
              />
              <button
                type="submit"
                className="toolbar-btn active"
                disabled={terminalStatus !== "ready"}
              >
                {t("terminalSend")}
              </button>
            </form>
          </div>
        )}

        {clipToast && (
          <div className="viewer-clip-toast">
            <div className="viewer-clip-toast-row">
              <Clipboard size={15} style={{ flexShrink: 0, color: "#38bdf8" }} />
              <span>{renderClipToastMessage(clipToast)}</span>
            </div>
            {clipToast.kind === "progress" && clipToast.total_bytes > 0 && (
              <div className="viewer-clip-progress">
                <div
                  className="viewer-clip-progress-bar"
                  style={{
                    width: `${Math.min(100, Math.round((clipToast.transferred_bytes / clipToast.total_bytes) * 100))}%`,
                  }}
                />
              </div>
            )}
            {clipToast.kind === "offer_pending" && clipToast.offer_id && (
              <div className="viewer-clip-toast-actions">
                <button
                  type="button"
                  className="toolbar-btn active"
                  onClick={() => void handleAcceptClipOffer(clipToast.offer_id!)}
                >
                  {clipToast.direction === "inbound"
                    ? t("clipboardAcceptIn")
                    : t("clipboardAcceptOut")}
                </button>
                <button
                  type="button"
                  className="toolbar-btn"
                  onClick={() => void handleDismissClipOffer(clipToast.offer_id!)}
                >
                  {t("clipboardDismiss")}
                </button>
              </div>
            )}
          </div>
        )}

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
