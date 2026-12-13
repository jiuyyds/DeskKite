import { useEffect, useMemo, useRef, useState } from "react";
import { Activity, Maximize2, Minimize2, Monitor, Power, ShieldAlert, Sparkles } from "lucide-react";
import { useI18n } from "../i18n";
import { api } from "../tauriApi";
import type { QualityMode } from "../types";

type SharpnessMode = "auto" | "strong" | "off";

const QUALITY_PRESETS: Record<
  Exclude<QualityMode, "auto">,
  { fps: number; bitrate_kbps: number }
> = {
  ultra: { fps: 60, bitrate_kbps: 16000 },
  high: { fps: 60, bitrate_kbps: 6000 },
  balanced: { fps: 60, bitrate_kbps: 3000 },
  smooth: { fps: 30, bitrate_kbps: 1200 },
};

const CAS_VERTEX_SHADER = `#version 300 es
out vec2 v_uv;
void main() {
  vec2 pos;
  if (gl_VertexID == 0) pos = vec2(-1.0, -1.0);
  else if (gl_VertexID == 1) pos = vec2(1.0, -1.0);
  else if (gl_VertexID == 2) pos = vec2(-1.0, 1.0);
  else pos = vec2(1.0, 1.0);
  v_uv = vec2(pos.x * 0.5 + 0.5, 0.5 - pos.y * 0.5);
  gl_Position = vec4(pos, 0.0, 1.0);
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
  private uTexSizeLoc: WebGLUniformLocation | null;
  private uSharpnessLoc: WebGLUniformLocation | null;
  private hasFrame = false;
  private texWidth = 0;
  private texHeight = 0;

  private constructor(
    gl: WebGL2RenderingContext,
    program: WebGLProgram,
    texture: WebGLTexture,
    vao: WebGLVertexArrayObject,
  ) {
    this.gl = gl;
    this.program = program;
    this.texture = texture;
    this.vao = vao;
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
    if (!texture || !vao) {
      if (texture) gl.deleteTexture(texture);
      if (vao) gl.deleteVertexArray(vao);
      gl.deleteProgram(program);
      return null;
    }

    gl.bindTexture(gl.TEXTURE_2D, texture);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);

    return new WebGlCasRenderer(gl, program, texture, vao);
  }

  renderFrame(frame: VideoFrame, canvasW: number, canvasH: number, sharpness: number) {
    const gl = this.gl;
    gl.bindTexture(gl.TEXTURE_2D, this.texture);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, frame);
    this.texWidth = frame.displayWidth;
    this.texHeight = frame.displayHeight;
    this.hasFrame = true;
    this.redraw(canvasW, canvasH, sharpness);
  }

  redraw(canvasW: number, canvasH: number, sharpness: number) {
    if (!this.hasFrame || canvasW <= 0 || canvasH <= 0 || this.texWidth <= 0 || this.texHeight <= 0) {
      return;
    }
    const gl = this.gl;
    const videoAspect = this.texWidth / this.texHeight;
    const canvasAspect = canvasW / canvasH;
    let vpW = canvasW;
    let vpH = canvasH;
    let vpX = 0;
    let vpY = 0;
    if (canvasAspect > videoAspect) {
      vpW = Math.max(1, Math.round(canvasH * videoAspect));
      vpX = Math.floor((canvasW - vpW) / 2);
    } else {
      vpH = Math.max(1, Math.round(canvasW / videoAspect));
      vpY = Math.floor((canvasH - vpH) / 2);
    }

    gl.viewport(0, 0, canvasW, canvasH);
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
  const controllerName = params.get("controller") || "DeskKite";
  const initWidth = Number(params.get("width") ?? 0);
  const initHeight = Number(params.get("height") ?? 0);
  const initFps = Number(params.get("fps") || 60);
  const initBitrate = Number(params.get("bitrate") || 12000);
  const initMode = (params.get("mode") || "auto") as QualityMode;
  const measuredMbps = params.get("mbps") || "-";
  const measuredRtt = params.get("rtt") || "-";

  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const glRendererRef = useRef<WebGlCasRenderer | null>(null);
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

  sharpnessModeRef.current = sharpnessMode;

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const renderer = WebGlCasRenderer.tryCreate(canvas);
    glRendererRef.current = renderer;

    const syncPhysicalCanvas = () => {
      const rect = canvas.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) return;
      const dpr = window.devicePixelRatio || 1;
      const physW = Math.max(1, Math.round(rect.width * dpr));
      const physH = Math.max(1, Math.round(rect.height * dpr));
      canvasPhysSizeRef.current = { width: physW, height: physH };
      if (glRendererRef.current) {
        if (canvas.width !== physW || canvas.height !== physH) {
          canvas.width = physW;
          canvas.height = physH;
        }
        const eff = computeEffectiveSharpness(
          sharpnessModeRef.current,
          currentStreamSizeRef.current.width,
          physW,
        );
        glRendererRef.current.redraw(physW, physH, eff);
      }
    };

    syncPhysicalCanvas();
    const ro = new ResizeObserver(syncPhysicalCanvas);
    ro.observe(canvas);
    window.addEventListener("resize", syncPhysicalCanvas);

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
      ro.disconnect();
      window.removeEventListener("resize", syncPhysicalCanvas);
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
    glRendererRef.current?.redraw(phys.width, phys.height, eff);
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
    }, 500);

    function ensureDecoder(codec: string, width = 0, height = 0) {
      const sameConfig =
        decoderRef.current &&
        decoderRef.current.state === "configured" &&
        configuredCodec === codec &&
        (width === 0 || configuredWidth === width) &&
        (height === 0 || configuredHeight === height);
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
      configuredWidth = width;
      configuredHeight = height;
      const decoder = new VideoDecoder({
        output: (frame) => {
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

            const glRenderer = glRendererRef.current;
            if (glRenderer) {
              const phys = canvasPhysSizeRef.current;
              if (canvas.width !== phys.width || canvas.height !== phys.height) {
                canvas.width = phys.width;
                canvas.height = phys.height;
              }
              const eff = computeEffectiveSharpness(
                sharpnessModeRef.current,
                frame.displayWidth,
                phys.width,
              );
              glRenderer.renderFrame(frame, phys.width, phys.height, eff);
            } else {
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
      decoder.configure({
        codec,
        hardwareAcceleration: "prefer-hardware",
        optimizeForLatency: true,
      });
      decoderRef.current = decoder;
    }

    async function probeSupportedCodecs(): Promise<string> {
      try {
        if (typeof VideoDecoder?.isConfigSupported === "function") {
          for (const hevc of ["hev1.1.6.L153.B0", "hev1.1.6.L120.B0"]) {
            const res = await VideoDecoder.isConfigSupported({
              codec: hevc,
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
        `&codecs=${encodeURIComponent(codecs)}&abr=${initMode === "auto" ? 1 : 0}`;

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
              message?: string;
            };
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
    const streamSize = currentStreamSizeRef.current;
    if (!canvas || streamSize.width <= 0 || streamSize.height <= 0) return null;
    const rect = canvas.getBoundingClientRect();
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
    } catch {}
  }

  async function handleDisconnect() {
    try {
      wsRef.current?.close();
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
        </div>

        <div className="viewer-controls">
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
