import assert from "node:assert/strict";

const BASE_URL = process.env.FREEDESK_API_URL ?? "http://127.0.0.1:8787";
const ADMIN_USER = process.env.ADMIN_BOOTSTRAP_USER ?? "admin";
const ADMIN_PASS = process.env.ADMIN_BOOTSTRAP_PASSWORD ?? "TestAdminPass123!";

async function req(path, { method = "GET", token, body } = {}) {
  const headers = {};
  if (token) headers["Authorization"] = `Bearer ${token}`;
  if (body !== undefined) headers["Content-Type"] = "application/json";
  const res = await fetch(`${BASE_URL}${path}`, {
    method,
    headers,
    body: body !== undefined ? JSON.stringify(body) : undefined,
  });
  const text = await res.text();
  const json = text ? JSON.parse(text) : null;
  return { status: res.status, json };
}

async function main() {
  console.log(`Running SteedDesk Admin CRUD tests against ${BASE_URL} ...`);

  // 1. Unauthorized admin access blocked
  const unauth = await req("/api/admin/overview");
  assert.equal(unauth.status, 401);

  // 2. Admin login
  const login = await req("/api/admin/auth/login", {
    method: "POST",
    body: { username: ADMIN_USER, password: ADMIN_PASS },
  });
  assert.equal(login.status, 200, JSON.stringify(login.json));
  assert.equal(login.json.ok, true);
  assert.ok(login.json.access_token);
  assert.equal(login.json.admin.username, ADMIN_USER);
  const token = login.json.access_token;

  // 3. Admin JWT cannot access regular user /api/me
  const wrongAud = await req("/api/me", { token });
  assert.equal(wrongAud.status, 401);

  // 4. Overview & traffic & logs
  const ov = await req("/api/admin/overview", { token });
  assert.equal(ov.status, 200);
  assert.ok(ov.json.counts);
  assert.ok(Array.isArray(ov.json.account_devices));

  const traffic = await req("/api/admin/traffic?hours=24", { token });
  assert.equal(traffic.status, 200);
  assert.ok(Array.isArray(traffic.json.series));

  const logs = await req("/api/admin/logs?page=1&pageSize=10", { token });
  assert.equal(logs.status, 200);
  assert.ok(Array.isArray(logs.json.items));

  // 5. Users CRUD + Devices CRUD + expandable user devices
  const suffix = `${Date.now()}-${Math.floor(Math.random() * 1000)}`;
  const email = `admintest-${suffix}@example.com`;
  const createdUser = await req("/api/admin/users", {
    method: "POST",
    token,
    body: { email, password: "UserPass123!" },
  });
  assert.equal(createdUser.status, 201);
  const userId = createdUser.json.user.id;

  const createdDevice = await req("/api/admin/devices", {
    method: "POST",
    token,
    body: {
      user_id: userId,
      device_name: "Debug Host PC",
      hostname: "DBG-PC-01",
      os: "windows",
      virtual_ip: "10.144.0.88",
      lan_ips: ["192.168.10.22"],
      allow_remote: true,
    },
  });
  assert.equal(createdDevice.status, 201);
  const deviceId = createdDevice.json.id;

  const usersList = await req(`/api/admin/users?q=${encodeURIComponent(email)}`, { token });
  assert.equal(usersList.status, 200);
  assert.equal(usersList.json.items.length, 1);
  assert.equal(usersList.json.items[0].device_count, 1);
  assert.equal(usersList.json.items[0].online_device_count, 1);
  assert.equal(usersList.json.items[0].devices[0].id, deviceId);

  const devPatched = await req(`/api/admin/devices/${deviceId}`, {
    method: "PATCH",
    token,
    body: { device_name: "Debug Host Updated", allow_remote: false },
  });
  assert.equal(devPatched.status, 200);

  // 6. Public Nodes CRUD
  const nodeCreate = await req("/api/admin/public-nodes", {
    method: "POST",
    token,
    body: { uri: `tcp://test-${suffix}.example.com:11010`, region: "test-region", priority: 99, enabled: true },
  });
  assert.equal(nodeCreate.status, 201);
  const nodeId = nodeCreate.json.id;
  assert.equal(
    (await req(`/api/admin/public-nodes/${nodeId}`, { method: "PATCH", token, body: { enabled: false } })).status,
    200,
  );
  assert.equal((await req(`/api/admin/public-nodes/${nodeId}`, { method: "DELETE", token })).status, 200);

  // 7. Pairings CRUD
  const pairCreate = await req("/api/admin/pairings", {
    method: "POST",
    token,
    body: { host_name: "Admin Test Host", ttl_seconds: 600 },
  });
  assert.equal(pairCreate.status, 201);
  const pairCode = pairCreate.json.code;
  assert.equal(
    (await req(`/api/admin/pairings/${pairCode}`, { method: "PATCH", token, body: { action: "destroy" } })).status,
    200,
  );
  assert.equal((await req(`/api/admin/pairings/${pairCode}`, { method: "DELETE", token })).status, 200);

  // 8. System Settings CRUD
  const customKey = `test_param_${suffix}`;
  assert.equal(
    (
      await req("/api/admin/settings", {
        method: "POST",
        token,
        body: { key: customKey, value: "hello", value_type: "string", category: "general", label: "Test Param" },
      })
    ).status,
    201,
  );
  assert.equal(
    (
      await req("/api/admin/settings", {
        method: "PUT",
        token,
        body: { items: [{ key: customKey, value: "world" }] },
      })
    ).status,
    200,
  );
  assert.equal((await req(`/api/admin/settings/${customKey}`, { method: "DELETE", token })).status, 200);

  // 9. Database Explorer & SQL Console
  const tables = await req("/api/admin/db/tables", { token });
  assert.equal(tables.status, 200);
  assert.ok(tables.json.tables.some((t) => t.name === "users"));
  assert.ok(tables.json.tables.some((t) => t.name === "devices"));
  assert.ok(tables.json.tables.some((t) => t.name === "system_settings"));

  const sqlRead = await req("/api/admin/db/query", {
    method: "POST",
    token,
    body: { sql: "SELECT COUNT(*) AS cnt FROM users" },
  });
  assert.equal(sqlRead.status, 200);
  assert.equal(sqlRead.json.mode, "read");

  // Clean up test device & user
  assert.equal((await req(`/api/admin/devices/${deviceId}`, { method: "DELETE", token })).status, 200);
  assert.equal((await req(`/api/admin/users/${userId}`, { method: "DELETE", token })).status, 200);

  console.log("All SteedDesk Admin CRUD tests passed!");
}

main().catch((err) => {
  console.error("Admin tests failed:", err);
  process.exit(1);
});
