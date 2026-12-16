import assert from "node:assert/strict";
import test from "node:test";
import { createDeviceResolver } from "../src/accountDevices.ts";

const now = 1_800_000_000_000;
const status = {
  device_id: "win",
  virtual_ip: "10.144.2.1",
  lan_ips: ["192.168.1.20"],
  mesh_peers: [],
};
const mac = {
  id: "mac",
  hostname: "studio",
  device_name: "Mac",
  virtual_ip: "10.144.2.2",
  lan_ips: ["192.168.1.20"],
  allow_remote: true,
  last_seen_at: now / 1000,
};
const beacon = {
  device_id: "mac",
  lan_ip: "192.168.1.51",
  same_account: true,
  discoverable: false,
  allow_remote: true,
  busy: false,
  last_seen_ms: now - 1_000,
};

test("a remote Mac with the same private IP can still use its mesh address", () => {
  const resolve = createDeviceResolver(status, now);
  const remote = resolve(mac);
  assert.equal(remote.isSelf, false);
  assert.equal(remote.canConnect, true);
  assert.equal(remote.targetIp, "10.144.2.2");
  assert.deepEqual(remote.lanIps, []);
  assert.equal(resolve({ ...mac, id: "win" }).canConnect, false);
});

test("device ID takes precedence over address collisions and local addresses are never candidates", () => {
  const collision = { ...mac, virtual_ip: status.virtual_ip, lan_ips: ["192.168.1.20", "192.168.1.51", "192.168.1.52"] };
  const remote = createDeviceResolver({ ...status, lan_peers: [beacon] }, now)(collision);
  assert.equal(remote.isSelf, false);
  assert.equal(remote.targetIp, null);
  assert.deepEqual(remote.lanIps, ["192.168.1.51", "192.168.1.52"]);
  const fallback = createDeviceResolver({ ...status, device_id: null }, now);
  assert.equal(fallback(collision).isSelf, true);
  assert.equal(fallback(mac).isSelf, false);
});

test("a fresh same-account beacon overrides cached cloud sharing and busy state", () => {
  const stale = { ...mac, allow_remote: false, last_seen_at: 0, virtual_ip: null };
  const resolve = (changes, device) =>
    createDeviceResolver({ ...status, lan_peers: [{ ...beacon, ...changes }] }, now)(device);
  const direct = resolve({}, stale);
  assert.equal(direct.online, true);
  assert.equal(direct.canConnect, true);
  assert.deepEqual(direct.lanIps, ["192.168.1.51"]);
  assert.equal(resolve({ allow_remote: false }, mac).canConnect, false);
  const busy = resolve({ busy: true }, mac);
  assert.equal(busy.online, true);
  assert.equal(busy.busy, true);
  assert.equal(busy.canConnect, false);
});

test("the five-minute heartbeat window respects explicit offline status even with a LAN beacon", () => {
  const resolve = createDeviceResolver(status, now);
  assert.equal(resolve({ ...mac, last_seen_at: now / 1000 - 300 }).online, true);
  assert.equal(resolve({ ...mac, last_seen_at: now / 1000 - 301 }).online, false);
  const offline = createDeviceResolver({ ...status, lan_peers: [beacon] }, now)({ ...mac, is_offline: true });
  assert.equal(offline.online, false);
  assert.equal(offline.canConnect, false);
});

test("unrelated, pairing, local and expired beacons cannot change an account card", () => {
  for (const changes of [
    { device_id: "another" },
    { same_account: false },
    { pairing_code_tag: "pair" },
    { lan_ip: status.lan_ips[0] },
    { last_seen_ms: now - 15_001 },
  ]) {
    const resolve = createDeviceResolver({ ...status, lan_peers: [{ ...beacon, ...changes }] }, now);
    const remote = resolve({ ...mac, last_seen_at: 0, allow_remote: false });
    assert.equal(remote.online, false);
    assert.equal(remote.canConnect, false);
    assert.deepEqual(remote.lanIps, []);
  }
});
