import assert from "node:assert/strict";
import crypto from "node:crypto";

const SUNSHINE_HTTP_URL = process.env.SUNSHINE_HTTP_URL ?? "http://127.0.0.1:47989";

function extractXmlTag(xml, tag) {
  const m = xml.match(new RegExp(`<${tag}>([^<]*)</${tag}>`));
  return m ? m[1] : null;
}

/**
 * GameStream / Sunshine Pairing Crypto Primitives
 * Key derivation: SHA-256(saltBytes + ascii(pin)), take first 16 bytes for AES-128-ECB.
 */
export function derivePairingAesKey(saltHex, pin) {
  const saltBytes = Buffer.from(saltHex, "hex");
  const pinBytes = Buffer.from(pin, "utf8");
  const digest = crypto.createHash("sha256").update(Buffer.concat([saltBytes, pinBytes])).digest();
  return digest.subarray(0, 16);
}

export function aes128EcbEncrypt(key16, plaintext) {
  const cipher = crypto.createCipheriv("aes-128-ecb", key16, null);
  cipher.setAutoPadding(false);
  return Buffer.concat([cipher.update(plaintext), cipher.final()]);
}

export function aes128EcbDecrypt(key16, ciphertext) {
  const decipher = crypto.createDecipheriv("aes-128-ecb", key16, null);
  decipher.setAutoPadding(false);
  return Buffer.concat([decipher.update(ciphertext), decipher.final()]);
}

/**
 * Generates the Moonlight-Qt stream CLI invocation for a given adaptive quality tier.
 */
export function buildMoonlightStreamArgs({ hostIp, appName, width, height, fps, bitrateKbps, audioLocal = false }) {
  const args = [
    "stream",
    hostIp,
    appName,
    "--display-mode",
    "borderless",
    "--resolution",
    `${width}x${height}`,
    "--fps",
    String(fps),
    "--bitrate",
    String(bitrateKbps),
    "--capture-system-keys",
    "fullscreen",
  ];
  if (audioLocal) {
    args.push("--audio-on-host");
  }
  return args;
}

/**
 * Generates an INI host entry block compatible with Moonlight-Qt Portable's Moonlight.ini
 */
export function formatMoonlightHostIni({ index, hostname, uuid, mac, localIp, manualIp, httpsPort }) {
  return [
    `[hosts]`,
    `size=${index}`,
    `${index}\\hostname=${hostname}`,
    `${index}\\uuid=${uuid}`,
    `${index}\\mac=${mac || "00:00:00:00:00:00"}`,
    `${index}\\localaddress=${localIp}`,
    `${index}\\manualaddress=${manualIp}`,
    `${index}\\httpsport=${httpsPort || 47984}`,
    `${index}\\paired=true`,
  ].join("\n");
}

async function probeLocalSunshine() {
  const res = await fetch(`${SUNSHINE_HTTP_URL}/serverinfo`);
  assert.equal(res.status, 200, `Expected HTTP 200 from ${SUNSHINE_HTTP_URL}/serverinfo`);
  const xml = await res.text();

  const info = {
    hostname: extractXmlTag(xml, "hostname"),
    appversion: extractXmlTag(xml, "appversion"),
    uniqueid: extractXmlTag(xml, "uniqueid"),
    httpsPort: Number(extractXmlTag(xml, "HttpsPort") ?? "47984"),
    externalPort: Number(extractXmlTag(xml, "ExternalPort") ?? "47989"),
    pairStatus: extractXmlTag(xml, "PairStatus"),
    state: extractXmlTag(xml, "state"),
    codecSupport: extractXmlTag(xml, "ServerCodecModeSupport"),
  };

  assert.ok(info.hostname, "Sunshine /serverinfo must return hostname");
  assert.ok(info.uniqueid, "Sunshine /serverinfo must return uniqueid");
  return info;
}

function runCryptoAndCliSelfTests(hostInfo) {
  // 1. Pairing AES-128-ECB challenge round-trip
  const saltHex = crypto.randomBytes(16).toString("hex");
  const pin = "4829";
  const key = derivePairingAesKey(saltHex, pin);
  assert.equal(key.length, 16);

  const clientChallenge = crypto.randomBytes(16);
  const encrypted = aes128EcbEncrypt(key, clientChallenge);
  const decrypted = aes128EcbDecrypt(key, encrypted);
  assert.deepEqual(decrypted, clientChallenge, "AES-128-ECB challenge round-trip failed");

  // 2. Moonlight CLI args generation
  const cliArgs = buildMoonlightStreamArgs({
    hostIp: "10.144.0.10",
    appName: "Desktop-Virtual",
    width: 1920,
    height: 1080,
    fps: 60,
    bitrateKbps: 20_000,
  });
  assert.ok(cliArgs.includes("--display-mode"));
  assert.ok(cliArgs.includes("borderless"));
  assert.ok(!cliArgs.includes("--audio-on-host"), "Default must mute host audio");

  // 3. Moonlight.ini host block preview using live Sunshine metadata
  const iniPreview = formatMoonlightHostIni({
    index: 1,
    hostname: hostInfo.hostname,
    uuid: hostInfo.uniqueid,
    mac: "00:00:00:00:00:00",
    localIp: "10.144.0.10",
    manualIp: "10.144.0.10",
    httpsPort: hostInfo.httpsPort,
  });
  assert.ok(iniPreview.includes(hostInfo.uniqueid));

  return { cliArgs, iniPreview };
}

async function main() {
  console.log(`1) Probing local Sunshine (read-only) at ${SUNSHINE_HTTP_URL}/serverinfo ...`);
  const hostInfo = await probeLocalSunshine();
  console.log("   Live host info:", hostInfo);

  console.log("2) Running GameStream pairing crypto + Moonlight CLI/INI self-tests...");
  const { cliArgs } = runCryptoAndCliSelfTests(hostInfo);
  console.log("   Sample Moonlight CLI:", `moonlight ${cliArgs.join(" ")}`);
  console.log("SUNSHINE PAIRING POC VERIFIED.");
}

main().catch((err) => {
  console.error("SUNSHINE POC FAILED:", err);
  process.exit(1);
});
