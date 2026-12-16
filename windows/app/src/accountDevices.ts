import type { DaemonStatus, DeviceRecord } from "./types";

// Match the daemon's LAN_PEER_TTL_MS even if its last snapshot is still cached.
const LAN_PEER_TTL_MS = 15_000;

export function createDeviceResolver(status: DaemonStatus, now = Date.now()) {
  const localVirtualIp = status.virtual_ip?.trim();
  const localLanIps = new Set((status.lan_ips ?? []).map((ip) => ip.trim()));
  const mesh = status.mesh_peers.filter((p) => p.ipv4 !== localVirtualIp);
  const byIp = new Map(mesh.map((p) => [p.ipv4, p]));
  const byName = new Map(mesh.filter((p) => p.hostname).map((p) => [p.hostname.toLowerCase(), p]));
  const lanById = new Map(
    (status.lan_peers ?? [])
      .filter((p) => p.same_account && !p.pairing_code_tag &&
        p.last_seen_ms <= now && now - p.last_seen_ms <= LAN_PEER_TTL_MS &&
        p.lan_ip.trim() && !localLanIps.has(p.lan_ip.trim()))
      .map((p) => [p.device_id, p]),
  );

  return (dev: DeviceRecord) => {
    // Different LANs can assign the same private IP. Only exclude it as a route.
    const virtualIp = dev.virtual_ip?.trim();
    const isSelf = status.device_id
      ? dev.id === status.device_id
      : Boolean(localVirtualIp && virtualIp === localVirtualIp);
    const peer = (virtualIp ? byIp.get(virtualIp) : undefined) ??
      byName.get(dev.hostname.toLowerCase()) ?? byName.get(dev.device_name.toLowerCase());
    const targetIp = virtualIp && virtualIp !== localVirtualIp ? virtualIp : peer?.ipv4 ?? null;
    const lanPeer = lanById.get(dev.id);
    const candidates = new Set<string>();
    if (lanPeer) candidates.add(lanPeer.lan_ip.trim());
    for (const address of dev.lan_ips ?? []) {
      const ip = address.trim();
      if (ip && !localLanIps.has(ip)) candidates.add(ip);
    }
    const recentHeartbeat = Math.floor(now / 1000) - dev.last_seen_at <= 300;
    const online = isSelf || (!dev.is_offline && (Boolean(peer || lanPeer) || recentHeartbeat));
    const allowRemote = lanPeer?.allow_remote ?? dev.allow_remote;
    const busy = lanPeer?.busy ?? false;
    const canConnect = !isSelf && online && allowRemote && !busy;
    return { isSelf, peer, lanPeer, online, allowRemote, busy, canConnect, targetIp, lanIps: [...candidates] };
  };
}
