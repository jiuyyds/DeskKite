import assert from "node:assert/strict";
import net from "node:net";

/**
 * FreeDesk Quality Ladder (ordered from highest to lowest)
 */
export const QUALITY_TIERS = [
  {
    id: "ultra",
    label: "原画 (1080p60)",
    width: 1920,
    height: 1080,
    fps: 60,
    bitrateKbps: 20_000,
    requireP2P: true,
    minThroughputMbps: 28,
    maxRttMs: 60,
    maxPacketLossPct: 0.5,
  },
  {
    id: "high",
    label: "高清 (1080p60)",
    width: 1920,
    height: 1080,
    fps: 60,
    bitrateKbps: 10_000,
    requireP2P: false,
    minThroughputMbps: 14,
    maxRttMs: 100,
    maxPacketLossPct: 1.5,
  },
  {
    id: "balanced",
    label: "均衡 (1080p30)",
    width: 1920,
    height: 1080,
    fps: 30,
    bitrateKbps: 5_000,
    requireP2P: false,
    minThroughputMbps: 7,
    maxRttMs: 160,
    maxPacketLossPct: 3.0,
  },
  {
    id: "smooth",
    label: "流畅保底 (720p30)",
    width: 1280,
    height: 720,
    fps: 30,
    bitrateKbps: 2_500,
    requireP2P: false,
    minThroughputMbps: 0,
    maxRttMs: Infinity,
    maxPacketLossPct: Infinity,
  },
];

export function selectBestTier(sample) {
  for (let i = 0; i < QUALITY_TIERS.length; i++) {
    const t = QUALITY_TIERS[i];
    if (t.requireP2P && !sample.isP2P) continue;
    if (sample.throughputMbps < t.minThroughputMbps) continue;
    if (sample.rttMs > t.maxRttMs) continue;
    if ((sample.packetLossPct ?? 0) > t.maxPacketLossPct) continue;
    return i;
  }
  return QUALITY_TIERS.length - 1;
}

/**
 * Hysteresis Adaptive Controller:
 * - Downgrades after `downgradeStreakRequired` consecutive worse samples (or immediate on relay fallback from ultra).
 * - Upgrades only after `upgradeStreakRequired` consecutive better samples AND `upgradeCooldownMs` elapsed.
 */
export class AdaptiveQualityController {
  constructor(initialSample, opts = {}) {
    this.tierIndex = selectBestTier(initialSample);
    this.downgradeStreakRequired = opts.downgradeStreakRequired ?? 3;
    this.upgradeStreakRequired = opts.upgradeStreakRequired ?? 5;
    this.upgradeCooldownMs = opts.upgradeCooldownMs ?? 30_000;
    this.lastSwitchAt = opts.nowMs ?? Date.now();
    this.worseStreak = 0;
    this.betterStreak = 0;
  }

  get currentTier() {
    return QUALITY_TIERS[this.tierIndex];
  }

  update(sample, nowMs = Date.now()) {
    const recommendedIndex = selectBestTier(sample);

    if (recommendedIndex > this.tierIndex) {
      // Worse network (higher index = lower quality)
      this.betterStreak = 0;
      this.worseStreak += 1;

      const forceImmediateRelayDowngrade = !sample.isP2P && this.currentTier.requireP2P;
      if (forceImmediateRelayDowngrade || this.worseStreak >= this.downgradeStreakRequired) {
        const previous = this.currentTier;
        this.tierIndex = recommendedIndex;
        this.worseStreak = 0;
        this.lastSwitchAt = nowMs;
        return {
          changed: true,
          action: "downgrade",
          from: previous.id,
          to: this.currentTier.id,
          tier: this.currentTier,
        };
      }
      return { changed: false, action: "hold_degrading", tier: this.currentTier };
    }

    if (recommendedIndex < this.tierIndex) {
      // Better network (lower index = higher quality)
      this.worseStreak = 0;
      this.betterStreak += 1;
      const cooldownElapsed = nowMs - this.lastSwitchAt >= this.upgradeCooldownMs;

      if (cooldownElapsed && this.betterStreak >= this.upgradeStreakRequired) {
        const previous = this.currentTier;
        // Step up one tier at a time conservatively
        this.tierIndex = Math.max(recommendedIndex, this.tierIndex - 1);
        this.betterStreak = 0;
        this.lastSwitchAt = nowMs;
        return {
          changed: true,
          action: "upgrade",
          from: previous.id,
          to: this.currentTier.id,
          tier: this.currentTier,
        };
      }
      return { changed: false, action: "hold_recovering", tier: this.currentTier };
    }

    this.worseStreak = 0;
    this.betterStreak = 0;
    return { changed: false, action: "steady", tier: this.currentTier };
  }
}

/**
 * Live TCP burst throughput & RTT probe (to verify virtual-LAN probe mechanics)
 */
export async function runLoopbackBandwidthProbe(durationMs = 250) {
  const server = net.createServer((socket) => {
    socket.on("data", (chunk) => {
      // Echo small 8-byte ping packets; drain larger burst payloads
      if (chunk.length <= 16) {
        socket.write(chunk);
      }
    });
  });

  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const addr = server.address();
  const port = typeof addr === "object" && addr ? addr.port : 0;

  try {
    const socket = await new Promise((resolve, reject) => {
      const s = net.createConnection({ host: "127.0.0.1", port }, () => resolve(s));
      s.on("error", reject);
    });

    // 1. Measure RTT with 3 small pings
    let totalRttMs = 0;
    for (let i = 0; i < 3; i++) {
      const t0 = performance.now();
      await new Promise((resolve) => {
        socket.once("data", () => resolve());
        socket.write(Buffer.from("PING1234"));
      });
      totalRttMs += performance.now() - t0;
    }
    const rttMs = Number((totalRttMs / 3).toFixed(2));

    // 2. Burst write for `durationMs` to estimate throughput
    const payload = Buffer.alloc(64 * 1024, 0x61);
    const start = performance.now();
    let bytesSent = 0;

    while (performance.now() - start < durationMs) {
      const canContinue = socket.write(payload);
      bytesSent += payload.length;
      if (!canContinue) {
        await new Promise((resolve) => socket.once("drain", resolve));
      }
    }

    const elapsedSec = Math.max((performance.now() - start) / 1000, 0.001);
    const throughputMbps = Number(((bytesSent * 8) / elapsedSec / 1_000_000).toFixed(2));
    socket.destroy();

    return { rttMs, throughputMbps, bytesSent };
  } finally {
    await new Promise((resolve) => server.close(resolve));
  }
}

async function runTests() {
  console.log("1) Running live loopback TCP burst + RTT probe...");
  const probe = await runLoopbackBandwidthProbe(200);
  console.log("   Live probe result:", probe);
  assert.ok(probe.throughputMbps > 10, "Loopback probe should measure > 10 Mbps");
  assert.ok(probe.rttMs >= 0 && probe.rttMs < 50, "Loopback RTT should be < 50ms");

  const initialTierIdx = selectBestTier({
    isP2P: true,
    throughputMbps: probe.throughputMbps,
    rttMs: probe.rttMs,
    packetLossPct: 0,
  });
  assert.equal(QUALITY_TIERS[initialTierIdx].id, "ultra");

  console.log("2) Testing AdaptiveQualityController hysteresis & relay fallback...");
  let now = 1_000_000;
  const ctrl = new AdaptiveQualityController(
    { isP2P: true, throughputMbps: 45, rttMs: 18, packetLossPct: 0 },
    { nowMs: now, downgradeStreakRequired: 3, upgradeStreakRequired: 4, upgradeCooldownMs: 30_000 },
  );
  assert.equal(ctrl.currentTier.id, "ultra");

  // Single transient dip should NOT trigger downgrade (anti-flapping)
  let ev = ctrl.update({ isP2P: true, throughputMbps: 16, rttMs: 75, packetLossPct: 0.2 }, (now += 2000));
  assert.equal(ev.changed, false);
  assert.equal(ctrl.currentTier.id, "ultra");

  // 2nd dip still holds
  ev = ctrl.update({ isP2P: true, throughputMbps: 16, rttMs: 75, packetLossPct: 0.2 }, (now += 2000));
  assert.equal(ev.changed, false);

  // 3rd consecutive dip triggers downgrade to high
  ev = ctrl.update({ isP2P: true, throughputMbps: 16, rttMs: 75, packetLossPct: 0.2 }, (now += 2000));
  assert.equal(ev.changed, true);
  assert.equal(ev.action, "downgrade");
  assert.equal(ev.to, "high");

  // Relay fallback with low throughput -> drops to smooth after 3 bad ticks
  ctrl.update({ isP2P: false, throughputMbps: 3.5, rttMs: 120, packetLossPct: 2.0 }, (now += 2000));
  ctrl.update({ isP2P: false, throughputMbps: 3.5, rttMs: 120, packetLossPct: 2.0 }, (now += 2000));
  ev = ctrl.update({ isP2P: false, throughputMbps: 3.5, rttMs: 120, packetLossPct: 2.0 }, (now += 2000));
  assert.equal(ev.changed, true);
  assert.equal(ev.to, "smooth");

  // Recovery before 30s cooldown must NOT upgrade yet
  for (let i = 0; i < 5; i++) {
    ev = ctrl.update({ isP2P: true, throughputMbps: 60, rttMs: 15, packetLossPct: 0 }, (now += 2000));
    assert.equal(ev.changed, false);
  }

  // After cooldown passes, upgrades conservatively one step at a time (smooth -> balanced)
  now += 25_000;
  ev = ctrl.update({ isP2P: true, throughputMbps: 60, rttMs: 15, packetLossPct: 0 }, now);
  assert.equal(ev.changed, true);
  assert.equal(ev.action, "upgrade");
  assert.equal(ev.to, "balanced");

  console.log("ALL ADAPTIVE QUALITY POC TESTS PASSED.");
}

if (process.argv.includes("--test")) {
  runTests().catch((err) => {
    console.error("ADAPTIVE TEST FAILED:", err);
    process.exit(1);
  });
}
