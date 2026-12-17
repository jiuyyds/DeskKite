import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { promisify } from "node:util";

const execFileAsync = promisify(execFile);
const BASE_URL = process.env.FREEDESK_API_URL ?? "http://127.0.0.1:8787";

function shouldUseCurlProxy(url) {
  const hasProxy = Boolean(
    process.env.HTTPS_PROXY ||
      process.env.https_proxy ||
      process.env.HTTP_PROXY ||
      process.env.http_proxy,
  );
  if (!hasProxy) return false;
  const host = new URL(url).hostname;
  return host !== "127.0.0.1" && host !== "localhost";
}

async function curlRequest(url, { method, headers, body }) {
  const args = ["-sS", "--max-time", "15", "-X", method, "-w", "\n%{http_code}"];
  for (const [k, v] of Object.entries(headers)) {
    args.push("-H", `${k}: ${v}`);
  }
  if (body !== undefined) {
    args.push("--data-raw", body);
  }
  args.push(url);
  const curl = process.platform === "win32" ? "curl.exe" : "curl";
  const { stdout } = await execFileAsync(curl, args, { maxBuffer: 1024 * 1024 });
  const lastNewline = stdout.lastIndexOf("\n");
  const text = lastNewline >= 0 ? stdout.slice(0, lastNewline) : "";
  const status = Number.parseInt(stdout.slice(lastNewline + 1).trim(), 10);
  return { status, text };
}

async function req(path, { method = "GET", token, body } = {}) {
  const headers = {};
  if (token) headers["Authorization"] = `Bearer ${token}`;
  if (body !== undefined) headers["Content-Type"] = "application/json";

  const url = `${BASE_URL}${path}`;
  const serialized = body !== undefined ? JSON.stringify(body) : undefined;

  let status;
  let text;
  if (shouldUseCurlProxy(url)) {
    ({ status, text } = await curlRequest(url, { method, headers, body: serialized }));
  } else {
    const res = await fetch(url, { method, headers, body: serialized });
    status = res.status;
    text = await res.text();
  }

  let json = null;
  try {
    json = text ? JSON.parse(text) : null;
  } catch {
    throw new Error(`Non-JSON response (${status}) from ${path}: ${text}`);
  }
  return { status, json };
}

async function main() {
  console.log(`Running FreeDesk API integration tests against ${BASE_URL} ...`);

  // 1. Health check
  const health = await req("/api/health");
  assert.equal(health.status, 200);
  assert.equal(health.json.ok, true);
  assert.equal(health.json.service, "freedesk-api");

  // 2. Unauthorized check
  const unauth = await req("/api/me");
  assert.equal(unauth.status, 401);

  // 3. Register User A
  const suffix = `${Date.now()}-${Math.floor(Math.random() * 10000)}`;
  const emailA = `usera-${suffix}@example.com`;
  const emailB = `userb-${suffix}@example.com`;
  const password = "StrongPassword123!";

  const regA = await req("/api/auth/register", {
    method: "POST",
    body: { email: emailA, password },
  });
  assert.equal(regA.status, 201);
  assert.equal(regA.json.ok, true);
  assert.ok(regA.json.access_token);
  assert.ok(regA.json.refresh_token);
  assert.ok(regA.json.mesh.network_name.startsWith("freedesk-"));
  assert.ok(regA.json.mesh.network_secret.length >= 32);

  // 4. Duplicate registration rejected with 409
  const dupA = await req("/api/auth/register", {
    method: "POST",
    body: { email: emailA, password },
  });
  assert.equal(dupA.status, 409);

  // 5. Login User A
  const loginA = await req("/api/auth/login", {
    method: "POST",
    body: { email: emailA, password },
  });
  assert.equal(loginA.status, 200);
  assert.equal(loginA.json.mesh.network_secret, regA.json.mesh.network_secret);

  // Wrong password rejected with 401
  const badLogin = await req("/api/auth/login", {
    method: "POST",
    body: { email: emailA, password: "WrongPassword999" },
  });
  assert.equal(badLogin.status, 401);

  // 6. Refresh token rotation
  const refreshed = await req("/api/auth/refresh", {
    method: "POST",
    body: { refresh_token: loginA.json.refresh_token },
  });
  assert.equal(refreshed.status, 200);
  assert.ok(refreshed.json.access_token);
  assert.notEqual(refreshed.json.refresh_token, loginA.json.refresh_token);

  // Reusing old refresh token must fail
  const reuseOld = await req("/api/auth/refresh", {
    method: "POST",
    body: { refresh_token: loginA.json.refresh_token },
  });
  assert.equal(reuseOld.status, 401);

  const tokenA = refreshed.json.access_token;

  // 7. /api/me & /api/network/bootstrap
  const meA = await req("/api/me", { token: tokenA });
  assert.equal(meA.status, 200);
  assert.equal(meA.json.user.email, emailA);

  const bootstrap = await req("/api/network/bootstrap", { token: tokenA });
  assert.equal(bootstrap.status, 200);
  assert.equal(bootstrap.json.mesh.network_name, regA.json.mesh.network_name);
  assert.ok(Array.isArray(bootstrap.json.public_nodes));
  assert.ok(bootstrap.json.public_nodes.length >= 1);

  // 8. Device registration, list, patch, heartbeat
  const devReg = await req("/api/devices/register", {
    method: "POST",
    token: tokenA,
    body: {
      device_name: "Home Desktop",
      hostname: "HOME-PC",
      os: "windows",
      virtual_ip: "10.144.0.10",
      lan_ips: ["192.168.1.50", "10.144.99.99", "169.254.1.1", "8.8.8.8", "172.16.0.10", "192.168.1.50"],
      allow_remote: true,
      prefer_virtual_display: false,
    },
  });
  assert.equal(devReg.status, 201);
  const deviceId = devReg.json.device.id;
  assert.equal(devReg.json.device.device_name, "Home Desktop");
  assert.equal(devReg.json.device.allow_remote, true);
  assert.deepEqual(devReg.json.device.lan_ips, ["192.168.1.50", "172.16.0.10"]);

  const listA = await req("/api/devices", { token: tokenA });
  assert.equal(listA.status, 200);
  assert.equal(listA.json.devices.length, 1);
  assert.deepEqual(listA.json.devices[0].lan_ips, ["192.168.1.50", "172.16.0.10"]);

  const patched = await req(`/api/devices/${deviceId}`, {
    method: "PATCH",
    token: tokenA,
    body: {
      device_name: "Study PC",
      prefer_virtual_display: true,
    },
  });
  assert.equal(patched.status, 200);
  assert.equal(patched.json.device.device_name, "Study PC");
  assert.equal(patched.json.device.prefer_virtual_display, true);

  const hb = await req(`/api/devices/${deviceId}/heartbeat`, {
    method: "POST",
    token: tokenA,
    body: { virtual_ip: "10.144.0.11", lan_ips: ["192.168.31.77", "10.144.0.11"] },
  });
  assert.equal(hb.status, 200);
  assert.ok(hb.json.last_seen_at > 0);
  const listAfterHb = await req("/api/devices", { token: tokenA });
  assert.deepEqual(listAfterHb.json.devices[0].lan_ips, ["192.168.31.77"]);
  const windows = await req("/api/updates/latest?platform=windows&arch=x64");
  assert.equal(windows.status, 200);
  assert.deepEqual(hb.json.latest_release, windows.json.release, "legacy Windows heartbeat");

  const mac = await req("/api/devices/register", {
    method: "POST",
    token: tokenA,
    body: { hostname: "Mac", os: "macos" },
  });
  assert.equal(mac.status, 201);
  assert.equal(mac.json.device.os, "macos");
  const macPath = `/api/devices/${mac.json.device.id}`;
  for (const [body, platform, arch] of [
    [{ arch: "arm64" }, "macos", "arm64"], // use the registered OS
    [{ os: "macos", arch: "x64" }, "macos", "x64"],
    [{ os: "macos" }, "macos", null], // no implicit x64 outside Windows
    [{ os: "ios", arch: "arm64" }, "ios", "arm64"],
    [{ os: "android", arch: "arm64" }, "android", "arm64"],
    [{ os: "linux", arch: "x64" }, "linux", "x64"],
    [{ os: "windows" }, "windows", "x64"],
  ]) {
    const beat = await req(`${macPath}/heartbeat`, { method: "POST", token: tokenA, body });
    assert.equal(beat.status, 200);
    const expected = arch
      ? (await req(`/api/updates/latest?platform=${platform}&arch=${arch}`)).json.release
      : null;
    assert.deepEqual(beat.json.latest_release, expected, `heartbeat for ${platform}/${arch}`);
  }
  assert.equal((await req(macPath, { method: "DELETE", token: tokenA })).status, 200);

  // 9. Cross-user isolation check (User B cannot access/modify/delete User A's device)
  const regB = await req("/api/auth/register", {
    method: "POST",
    body: { email: emailB, password },
  });
  assert.equal(regB.status, 201);
  const tokenB = regB.json.access_token;

  const listB = await req("/api/devices", { token: tokenB });
  assert.equal(listB.status, 200);
  assert.equal(listB.json.devices.length, 0);

  const crossPatch = await req(`/api/devices/${deviceId}`, {
    method: "PATCH",
    token: tokenB,
    body: { device_name: "Hacked" },
  });
  assert.equal(crossPatch.status, 404);

  const crossDelete = await req(`/api/devices/${deviceId}`, {
    method: "DELETE",
    token: tokenB,
  });
  assert.equal(crossDelete.status, 404);

  // 10. User A deletes their own device & logs out
  const delA = await req(`/api/devices/${deviceId}`, {
    method: "DELETE",
    token: tokenA,
  });
  assert.equal(delA.status, 200);

  const logout = await req("/api/auth/logout", {
    method: "POST",
    body: { refresh_token: refreshed.json.refresh_token },
  });
  assert.equal(logout.status, 200);

  const afterLogout = await req("/api/auth/refresh", {
    method: "POST",
    body: { refresh_token: refreshed.json.refresh_token },
  });
  assert.equal(afterLogout.status, 401);

  // 11. Email OTP flow (dev_code returned in development mode)
  if (health.json.environment === "development") {
    const emailOtp = `otp-${suffix}@example.com`;
    const otpSend = await req("/api/auth/otp/send", {
      method: "POST",
      body: { email: emailOtp },
    });
    assert.equal(otpSend.status, 200);
    assert.match(otpSend.json.dev_code, /^\d{6}$/);

    // Immediate resend must be rate-limited (429)
    const otpRateLimit = await req("/api/auth/otp/send", {
      method: "POST",
      body: { email: emailOtp },
    });
    assert.equal(otpRateLimit.status, 429);

    // Wrong code rejected with 401
    const badOtp = otpSend.json.dev_code === "000000" ? "111111" : "000000";
    const otpWrong = await req("/api/auth/otp/verify", {
      method: "POST",
      body: { email: emailOtp, code: badOtp },
    });
    assert.equal(otpWrong.status, 401);

    // Correct code auto-registers user and issues valid session
    const otpVerify = await req("/api/auth/otp/verify", {
      method: "POST",
      body: { email: emailOtp, code: otpSend.json.dev_code },
    });
    assert.equal(otpVerify.status, 200);
    assert.ok(otpVerify.json.access_token);
    assert.ok(otpVerify.json.mesh.network_name.startsWith("freedesk-"));

    const meOtp = await req("/api/me", { token: otpVerify.json.access_token });
    assert.equal(meOtp.status, 200);
    assert.equal(meOtp.json.user.email, emailOtp);
    assert.equal(meOtp.json.user.has_password, false);
  }

  // 12. Single-use 6-char alphanumeric pairing flow (no login required)
  const unnamed = await req("/api/pairing/create", { method: "POST", body: {} });
  assert.equal(unnamed.status, 201);
  const unnamedSession = { code: unnamed.json.code, session_token: unnamed.json.host_token };
  const unnamedStatus = await req("/api/pairing/status", { method: "POST", body: unnamedSession });
  assert.equal(unnamedStatus.json.host_name, "SteedDesk 被控端");
  assert.equal((await req("/api/pairing/destroy", { method: "POST", body: unnamedSession })).status, 200);

  const pCreate = await req("/api/pairing/create", {
    method: "POST",
    body: {
      host_name: "Guest Host PC",
      prefer_virtual_display: true,
      lan_ips: ["192.168.50.8", "10.144.252.1", "127.0.0.1"],
    },
  });
  assert.equal(pCreate.status, 201);
  assert.match(pCreate.json.code, /^[23456789ABCDEFGHJKLMNPQRSTUVWXYZ]{6}$/);
  assert.equal(pCreate.json.status, "waiting");
  assert.ok(pCreate.json.host_token.startsWith("fdph_"));
  assert.ok(pCreate.json.mesh.network_name.startsWith("freedesk-tmp-"));
  assert.ok(Array.isArray(pCreate.json.public_nodes));

  const pStatusWaiting = await req("/api/pairing/status", {
    method: "POST",
    body: {
      code: pCreate.json.code,
      session_token: pCreate.json.host_token,
      lan_ips: ["192.168.50.8", "10.0.1.9"],
    },
  });
  assert.equal(pStatusWaiting.status, 200);
  assert.equal(pStatusWaiting.json.role, "host");
  assert.equal(pStatusWaiting.json.status, "waiting");
  assert.deepEqual(pStatusWaiting.json.host_lan_ips, ["192.168.50.8", "10.0.1.9"]);

  // Join with lowercase + space formatting
  const lowerSpacedCode = `${pCreate.json.code.slice(0, 3).toLowerCase()} ${pCreate.json.code.slice(3).toLowerCase()}`;
  const pJoin = await req("/api/pairing/join", {
    method: "POST",
    body: { code: lowerSpacedCode, controller_name: "Guest Laptop" },
  });
  assert.equal(pJoin.status, 200);
  assert.equal(pJoin.json.status, "paired");
  assert.ok(pJoin.json.controller_token.startsWith("fdpc_"));
  assert.equal(pJoin.json.mesh.network_secret, pCreate.json.mesh.network_secret);
  assert.equal(pJoin.json.host.host_name, "Guest Host PC");
  assert.equal(pJoin.json.host.prefer_virtual_display, true);
  assert.deepEqual(pJoin.json.host.host_lan_ips, ["192.168.50.8", "10.0.1.9"]);

  // Second join on same single-use code must fail with 409
  const pJoinSecond = await req("/api/pairing/join", {
    method: "POST",
    body: { code: pCreate.json.code, controller_name: "Intruder" },
  });
  assert.equal(pJoinSecond.status, 409);

  // Host polls and sees controller joined
  const pStatusPaired = await req("/api/pairing/status", {
    method: "POST",
    body: { code: pCreate.json.code, session_token: pCreate.json.host_token },
  });
  assert.equal(pStatusPaired.status, 200);
  assert.equal(pStatusPaired.json.status, "paired");
  assert.equal(pStatusPaired.json.controller_name, "Guest Laptop");

  // Wrong token rejected with 403
  const pBadToken = await req("/api/pairing/status", {
    method: "POST",
    body: { code: pCreate.json.code, session_token: "fdpc_wrong" },
  });
  assert.equal(pBadToken.status, 403);

  // Controller disconnects -> destroys pairing immediately
  const pDestroy = await req("/api/pairing/destroy", {
    method: "POST",
    body: { code: pCreate.json.code, session_token: pJoin.json.controller_token },
  });
  assert.equal(pDestroy.status, 200);
  assert.equal(pDestroy.json.status, "destroyed");

  // Host sees destroyed
  const pAfterDestroy = await req("/api/pairing/status", {
    method: "POST",
    body: { code: pCreate.json.code, session_token: pCreate.json.host_token },
  });
  assert.equal(pAfterDestroy.status, 200);
  assert.equal(pAfterDestroy.json.status, "destroyed");
  assert.deepEqual(pAfterDestroy.json.host_lan_ips, []);

  // Joining after destroy returns 404
  const pJoinAfterDestroy = await req("/api/pairing/join", {
    method: "POST",
    body: { code: pCreate.json.code, controller_name: "Late" },
  });
  assert.equal(pJoinAfterDestroy.status, 404);

  // 13. Device machine_id dedup (name overwrite), /offline, device delete -> refresh revocation, password change/reset
  const emailC = `userc-${suffix}@example.com`;
  const pwdC1 = "InitialPass123!";
  const pwdC2 = "ChangedPass456!";
  const pwdC3 = "ResetPass789!";
  const regC = await req("/api/auth/register", {
    method: "POST",
    body: { email: emailC, password: pwdC1 },
  });
  assert.equal(regC.status, 201);
  assert.equal(regC.json.user.has_password, true);

  // Login bound to a specific device_id
  const loginCDev = await req("/api/auth/login", {
    method: "POST",
    body: { email: emailC, password: pwdC1, device_id: `dev-c-${suffix}` },
  });
  assert.equal(loginCDev.status, 200);
  const tokenC = loginCDev.json.access_token;
  const rtC = loginCDev.json.refresh_token;

  // Register device with machine_id and name "Old Name"
  const regDev1 = await req("/api/devices/register", {
    method: "POST",
    token: tokenC,
    body: {
      id: `dev-c-${suffix}`,
      machine_id: `win-guid-${suffix}`,
      device_name: "Old Name",
      hostname: "OFFICE-PC",
      os: "windows",
    },
  });
  assert.equal(regDev1.status, 201);
  assert.equal(regDev1.json.device.device_name, "Old Name");
  assert.equal(regDev1.json.device.is_offline, false);

  // Re-register SAME machine_id with a different device_id and "New Name" -> must overwrite in-place, no duplicate
  const regDev2 = await req("/api/devices/register", {
    method: "POST",
    token: tokenC,
    body: {
      id: `dev-c-other-${suffix}`,
      machine_id: `win-guid-${suffix}`,
      device_name: "New Name",
      hostname: "OFFICE-PC",
      os: "windows",
    },
  });
  assert.equal(regDev2.status, 200);
  assert.equal(regDev2.json.device.id, regDev1.json.device.id);
  assert.equal(regDev2.json.device.device_name, "New Name");

  const listC = await req("/api/devices", { token: tokenC });
  assert.equal(listC.status, 200);
  assert.equal(listC.json.devices.length, 1);
  assert.equal(listC.json.devices[0].device_name, "New Name");

  // Explicit offline signal sets is_offline = true; heartbeat clears it
  const offRes = await req(`/api/devices/${regDev1.json.device.id}/offline`, {
    method: "POST",
    token: tokenC,
  });
  assert.equal(offRes.status, 200);
  const listAfterOff = await req("/api/devices", { token: tokenC });
  assert.equal(listAfterOff.json.devices[0].is_offline, true);

  const hbBack = await req(`/api/devices/${regDev1.json.device.id}/heartbeat`, {
    method: "POST",
    token: tokenC,
    body: { os: "windows", arch: "x64" },
  });
  assert.equal(hbBack.status, 200);
  const listAfterHbBack = await req("/api/devices", { token: tokenC });
  assert.equal(listAfterHbBack.json.devices[0].is_offline, false);

  // Delete device -> refresh token bound to that device must be revoked (401)
  const delC = await req(`/api/devices/${regDev1.json.device.id}`, {
    method: "DELETE",
    token: tokenC,
  });
  assert.equal(delC.status, 200);
  const refreshRevoked = await req("/api/auth/refresh", {
    method: "POST",
    body: { refresh_token: rtC },
  });
  assert.equal(refreshRevoked.status, 401);

  // Change password: wrong old password rejected, right old password accepted
  const badChange = await req("/api/auth/password/change", {
    method: "POST",
    token: tokenC,
    body: { old_password: "WrongOldPassword!", new_password: pwdC2 },
  });
  assert.equal(badChange.status, 401);

  const okChange = await req("/api/auth/password/change", {
    method: "POST",
    token: tokenC,
    body: { old_password: pwdC1, new_password: pwdC2 },
  });
  assert.equal(okChange.status, 200);

  const loginAfterChange = await req("/api/auth/login", {
    method: "POST",
    body: { email: emailC, password: pwdC2 },
  });
  assert.equal(loginAfterChange.status, 200);

  // Forgot password / reset via OTP (development mode)
  if (health.json.environment === "development") {
    const resetOtp = await req("/api/auth/otp/send", {
      method: "POST",
      body: { email: emailC },
    });
    assert.equal(resetOtp.status, 200);
    const resetRes = await req("/api/auth/password/reset", {
      method: "POST",
      body: { email: emailC, code: resetOtp.json.dev_code, new_password: pwdC3 },
    });
    assert.equal(resetRes.status, 200);
    const loginAfterReset = await req("/api/auth/login", {
      method: "POST",
      body: { email: emailC, password: pwdC3 },
    });
    assert.equal(loginAfterReset.status, 200);
  }

  // 13. Max 6 devices per user, fixed sort_order, reorder, and 7th-device eviction
  const emailQuota = `quota-${suffix}@example.com`;
  const regQuotaUser = await req("/api/auth/register", {
    method: "POST",
    body: { email: emailQuota, password },
  });
  assert.equal(regQuotaUser.status, 201);
  const quotaToken = regQuotaUser.json.access_token;

  const boundIds = [];
  for (let i = 1; i <= 6; i++) {
    const r = await req("/api/devices/register", {
      method: "POST",
      token: quotaToken,
      body: {
        id: `quota-dev-${suffix}-${i}`,
        machine_id: `machine-quota-${suffix}-${i}`,
        device_name: `PC-${i}`,
        hostname: `HOST-${i}`,
        os: "windows",
      },
    });
    assert.equal(r.status, 201);
    boundIds.push(r.json.device.id);
  }

  // Reorder devices: move PC-6 to first, PC-1 to last
  const desiredOrder = [boundIds[5], boundIds[1], boundIds[2], boundIds[3], boundIds[4], boundIds[0]];
  const reorderRes = await req("/api/devices/reorder", {
    method: "PUT",
    token: quotaToken,
    body: { device_ids: desiredOrder },
  });
  assert.equal(reorderRes.status, 200);
  assert.deepEqual(
    reorderRes.json.devices.map((d) => d.id),
    desiredOrder,
  );

  // List devices must preserve exact fixed sort_order
  const listedOrder = await req("/api/devices", { token: quotaToken });
  assert.equal(listedOrder.status, 200);
  assert.deepEqual(
    listedOrder.json.devices.map((d) => d.id),
    desiredOrder,
  );

  // Re-registering an existing machine_id must succeed without hitting quota
  const reLoginExisting = await req("/api/devices/register", {
    method: "POST",
    token: quotaToken,
    body: {
      machine_id: `machine-quota-${suffix}-2`,
      device_name: "PC-2-Renamed",
      hostname: "HOST-2",
      os: "windows",
    },
  });
  assert.equal(reLoginExisting.status, 200);

  // 7th distinct device without evict_device_id must return 409 DEVICE_LIMIT_REACHED with 6 devices
  const seventhBlocked = await req("/api/devices/register", {
    method: "POST",
    token: quotaToken,
    body: {
      id: `quota-dev-${suffix}-7`,
      machine_id: `machine-quota-${suffix}-7`,
      device_name: "PC-7",
      hostname: "HOST-7",
      os: "windows",
    },
  });
  assert.equal(seventhBlocked.status, 409);
  assert.equal(seventhBlocked.json.error.code, "DEVICE_LIMIT_REACHED");
  assert.equal(seventhBlocked.json.error.max_devices, 6);
  assert.equal(seventhBlocked.json.error.devices.length, 6);

  // 7th device with evict_device_id evicts chosen device and binds at its slot
  const evictId = boundIds[2];
  const seventhOk = await req("/api/devices/register", {
    method: "POST",
    token: quotaToken,
    body: {
      id: `quota-dev-${suffix}-7`,
      machine_id: `machine-quota-${suffix}-7`,
      device_name: "PC-7",
      hostname: "HOST-7",
      os: "windows",
      evict_device_id: evictId,
    },
  });
  assert.equal(seventhOk.status, 201);
  const afterEvict = await req("/api/devices", { token: quotaToken });
  assert.equal(afterEvict.status, 200);
  assert.equal(afterEvict.json.devices.length, 6);
  assert.ok(!afterEvict.json.devices.some((d) => d.id === evictId));
  assert.ok(afterEvict.json.devices.some((d) => d.id === `quota-dev-${suffix}-7`));

  console.log("ALL API INTEGRATION TESTS PASSED.");
}

main().catch((err) => {
  console.error("TEST FAILED:", err);
  process.exit(1);
});
