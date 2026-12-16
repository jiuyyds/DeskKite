// Low-latency remote audio client for SteedDesk `/audio` WebSocket channel.
// Supports lossless PCM16 (LAN) and 4:1 IMA-ADPCM (WAN/Relay) with AudioWorklet jitter buffer.

const AUDIO_HEADER_LEN = 16;
const AUDIO_KIND = 0x02;
const CODEC_PCM16 = 0x01;
const CODEC_IMA_ADPCM = 0x02;
const FLAG_HOST_MUTED = 0x01;

const IMA_INDEX_TABLE = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];
const IMA_STEP_TABLE = [
  7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73,
  80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494,
  544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499,
  2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493, 10442, 11487,
  12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

const WORKLET_CODE = `
class SteedAudioJitterProcessor extends AudioWorkletProcessor {
  constructor() {
    super();
    // 250ms ring buffer @ 48kHz = 12000 stereo frames
    this.cap = 12000;
    this.left = new Float32Array(this.cap);
    this.right = new Float32Array(this.cap);
    this.readPos = 0;
    this.writePos = 0;
    this.available = 0;
    this.primed = false;
    this.targetFrames = 960;   // ~20ms target latency
    this.maxFrames = 3840;     // ~80ms ceiling before trimming drift
    this.lastL = 0;
    this.lastR = 0;
    this.port.onmessage = (ev) => {
      const msg = ev.data;
      if (!msg || !msg.left || !msg.right) return;
      const l = msg.left;
      const r = msg.right;
      const n = l.length;
      if (this.available + n > this.maxFrames) {
        // Trim excess queued frames back to target latency so audio stays locked to video
        const drop = Math.max(0, this.available + n - this.targetFrames);
        const actualDrop = Math.min(drop, this.available);
        this.readPos = (this.readPos + actualDrop) % this.cap;
        this.available -= actualDrop;
      }
      for (let i = 0; i < n; i++) {
        if (this.available >= this.cap) {
          this.readPos = (this.readPos + 1) % this.cap;
          this.available--;
        }
        this.left[this.writePos] = l[i];
        this.right[this.writePos] = r[i];
        this.writePos = (this.writePos + 1) % this.cap;
        this.available++;
      }
      if (!this.primed && this.available >= this.targetFrames) {
        this.primed = true;
      }
    };
  }

  process(_inputs, outputs) {
    const out = outputs[0];
    if (!out || out.length === 0) return true;
    const outL = out[0];
    const outR = out.length > 1 ? out[1] : null;
    const n = outL.length;
    if (!this.primed || this.available < n) {
      // Smooth decay to zero on underrun to prevent audible clicks
      for (let i = 0; i < n; i++) {
        this.lastL *= 0.92;
        this.lastR *= 0.92;
        outL[i] = this.lastL;
        if (outR) outR[i] = this.lastR;
      }
      if (this.available === 0) {
        this.primed = false;
      }
      return true;
    }
    for (let i = 0; i < n; i++) {
      const l = this.left[this.readPos];
      const r = this.right[this.readPos];
      this.readPos = (this.readPos + 1) % this.cap;
      outL[i] = l;
      if (outR) outR[i] = r;
      this.lastL = l;
      this.lastR = r;
    }
    this.available -= n;
    return true;
  }
}
registerProcessor("steed-audio-jitter", SteedAudioJitterProcessor);
`;

function decodeImaAdpcmStereo(bytes: Uint8Array): { left: Float32Array; right: Float32Array } | null {
  if (bytes.length < 8) return null;
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let lPred = view.getInt16(0, true);
  let lIdx = Math.max(0, Math.min(88, bytes[2]));
  let rPred = view.getInt16(4, true);
  let rIdx = Math.max(0, Math.min(88, bytes[6]));

  const bodyLen = bytes.length - 8;
  const frames = 1 + bodyLen;
  const left = new Float32Array(frames);
  const right = new Float32Array(frames);
  const scale = 1 / 32768;
  left[0] = lPred * scale;
  right[0] = rPred * scale;

  for (let i = 0; i < bodyLen; i++) {
    const b = bytes[8 + i];
    const ln = b & 0x0f;
    const rn = (b >> 4) & 0x0f;

    const lStep = IMA_STEP_TABLE[lIdx];
    let lDiff = lStep >> 3;
    if (ln & 4) lDiff += lStep;
    if (ln & 2) lDiff += lStep >> 1;
    if (ln & 1) lDiff += lStep >> 2;
    lPred = Math.max(-32768, Math.min(32767, ln & 8 ? lPred - lDiff : lPred + lDiff));
    lIdx = Math.max(0, Math.min(88, lIdx + IMA_INDEX_TABLE[ln]));

    const rStep = IMA_STEP_TABLE[rIdx];
    let rDiff = rStep >> 3;
    if (rn & 4) rDiff += rStep;
    if (rn & 2) rDiff += rStep >> 1;
    if (rn & 1) rDiff += rStep >> 2;
    rPred = Math.max(-32768, Math.min(32767, rn & 8 ? rPred - rDiff : rPred + rDiff));
    rIdx = Math.max(0, Math.min(88, rIdx + IMA_INDEX_TABLE[rn]));

    left[1 + i] = lPred * scale;
    right[1 + i] = rPred * scale;
  }

  return { left, right };
}

function decodePcm16(
  bytes: Uint8Array,
  channels: number,
): { left: Float32Array; right: Float32Array } | null {
  const bytesPerFrame = channels * 2;
  if (bytesPerFrame <= 0 || bytes.byteLength < bytesPerFrame) return null;
  const frames = Math.floor(bytes.byteLength / bytesPerFrame);
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const left = new Float32Array(frames);
  const right = new Float32Array(frames);
  const scale = 1 / 32768;
  if (channels >= 2) {
    for (let i = 0; i < frames; i++) {
      const off = i * 4;
      left[i] = view.getInt16(off, true) * scale;
      right[i] = view.getInt16(off + 2, true) * scale;
    }
  } else {
    for (let i = 0; i < frames; i++) {
      const s = view.getInt16(i * 2, true) * scale;
      left[i] = s;
      right[i] = s;
    }
  }
  return { left, right };
}

export interface RemoteAudioState {
  connected: boolean;
  hostMuted: boolean;
  captureMode: string;
  error: string | null;
}

export class RemoteAudioPlayer {
  private ws: WebSocket | null = null;
  private ctx: AudioContext | null = null;
  private gain: GainNode | null = null;
  private worklet: AudioWorkletNode | null = null;
  private workletUrl: string | null = null;
  private nextScheduleTime = 0;
  private localMuted = false;
  private hostMuted = true;
  private disposed = false;
  private onState: (st: RemoteAudioState) => void;

  constructor(
    wsUrl: string,
    initialHostMuted: boolean,
    onState: (st: RemoteAudioState) => void,
  ) {
    this.hostMuted = initialHostMuted;
    this.onState = onState;
    void this.initAudioAndConnect(wsUrl);
  }

  private async initAudioAndConnect(wsUrl: string) {
    try {
      const AudioCtx =
        window.AudioContext ||
        (window as unknown as { webkitAudioContext: typeof AudioContext }).webkitAudioContext;
      const ctx = new AudioCtx({
        sampleRate: 48000,
        latencyHint: "interactive",
      });
      this.ctx = ctx;

      const gain = ctx.createGain();
      gain.gain.value = this.localMuted ? 0 : 1;
      gain.connect(ctx.destination);
      this.gain = gain;

      if (ctx.audioWorklet && typeof Blob !== "undefined") {
        try {
          const blob = new Blob([WORKLET_CODE], { type: "application/javascript" });
          const url = URL.createObjectURL(blob);
          this.workletUrl = url;
          await ctx.audioWorklet.addModule(url);
          if (!this.disposed) {
            const node = new AudioWorkletNode(ctx, "steed-audio-jitter", {
              numberOfInputs: 0,
              numberOfOutputs: 1,
              outputChannelCount: [2],
            });
            node.connect(gain);
            this.worklet = node;
          }
        } catch {
          this.worklet = null;
        }
      }

      if (ctx.state === "suspended") {
        void ctx.resume().catch(() => {});
      }
    } catch (err) {
      this.onState({
        connected: false,
        hostMuted: this.hostMuted,
        captureMode: "",
        error: String(err),
      });
      return;
    }

    if (this.disposed) return;

    const ws = new WebSocket(wsUrl);
    ws.binaryType = "arraybuffer";
    this.ws = ws;

    ws.onmessage = (ev) => {
      if (this.disposed) return;
      if (typeof ev.data === "string") {
        try {
          const msg = JSON.parse(ev.data) as {
            type?: string;
            host_muted?: boolean;
            muted?: boolean;
            capture_mode?: string;
            message?: string;
          };
          if (msg.type === "ready") {
            this.hostMuted = Boolean(msg.host_muted);
            this.onState({
              connected: true,
              hostMuted: this.hostMuted,
              captureMode: msg.capture_mode || "",
              error: null,
            });
          } else if (msg.type === "host_mute_state") {
            this.hostMuted = Boolean(msg.muted);
            this.onState({
              connected: true,
              hostMuted: this.hostMuted,
              captureMode: "",
              error: null,
            });
          } else if (msg.type === "error") {
            this.onState({
              connected: false,
              hostMuted: this.hostMuted,
              captureMode: "",
              error: msg.message || "Audio error",
            });
          }
        } catch {}
        return;
      }

      if (!(ev.data instanceof ArrayBuffer) || ev.data.byteLength <= AUDIO_HEADER_LEN) return;
      const view = new DataView(ev.data);
      if (view.getUint8(0) !== AUDIO_KIND) return;
      const codecId = view.getUint8(1);
      const channels = view.getUint8(2);
      const flags = view.getUint8(3);
      const sampleRate = view.getUint32(4, true) || 48000;
      const pktHostMuted = (flags & FLAG_HOST_MUTED) !== 0;
      if (pktHostMuted !== this.hostMuted) {
        this.hostMuted = pktHostMuted;
        this.onState({
          connected: true,
          hostMuted: this.hostMuted,
          captureMode: "",
          error: null,
        });
      }

      if (this.localMuted) return;

      const payload = new Uint8Array(ev.data, AUDIO_HEADER_LEN);
      const decoded =
        codecId === CODEC_PCM16
          ? decodePcm16(payload, channels)
          : codecId === CODEC_IMA_ADPCM
            ? decodeImaAdpcmStereo(payload)
            : null;
      if (!decoded) return;

      if (this.worklet) {
        this.worklet.port.postMessage(
          { left: decoded.left, right: decoded.right },
          [decoded.left.buffer, decoded.right.buffer],
        );
      } else if (this.ctx && this.gain) {
        this.scheduleFallbackBuffer(decoded.left, decoded.right, sampleRate);
      }
    };

    ws.onclose = () => {
      if (!this.disposed) {
        this.onState({
          connected: false,
          hostMuted: false,
          captureMode: "",
          error: null,
        });
      }
    };
  }

  private scheduleFallbackBuffer(left: Float32Array, right: Float32Array, sampleRate: number) {
    const ctx = this.ctx;
    const gain = this.gain;
    if (!ctx || !gain) return;
    const buf = ctx.createBuffer(2, left.length, sampleRate);
    buf.getChannelData(0).set(left);
    buf.getChannelData(1).set(right);
    const src = ctx.createBufferSource();
    src.buffer = buf;
    src.connect(gain);
    const now = ctx.currentTime;
    if (this.nextScheduleTime < now || this.nextScheduleTime > now + 0.1) {
      this.nextScheduleTime = now + 0.02;
    }
    src.start(this.nextScheduleTime);
    this.nextScheduleTime += buf.duration;
  }

  unlock() {
    if (this.ctx && this.ctx.state === "suspended") {
      void this.ctx.resume().catch(() => {});
    }
  }

  setLocalMuted(muted: boolean) {
    this.localMuted = muted;
    if (this.gain && this.ctx) {
      this.gain.gain.setValueAtTime(muted ? 0 : 1, this.ctx.currentTime);
    }
    if (!muted) {
      this.unlock();
    }
  }

  setHostMuted(muted: boolean) {
    this.hostMuted = muted;
    if (this.ws && this.ws.readyState === WebSocket.OPEN) {
      this.ws.send(JSON.stringify({ type: "set_host_mute", muted }));
    }
  }

  dispose() {
    this.disposed = true;
    try {
      this.ws?.close();
    } catch {}
    this.ws = null;
    try {
      this.worklet?.disconnect();
    } catch {}
    this.worklet = null;
    if (this.workletUrl) {
      URL.revokeObjectURL(this.workletUrl);
      this.workletUrl = null;
    }
    try {
      void this.ctx?.close();
    } catch {}
    this.ctx = null;
    this.gain = null;
  }
}
