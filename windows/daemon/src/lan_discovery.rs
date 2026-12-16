use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use freedesk_core::lan::{
    compute_account_tag, compute_pairing_tag, LanBeaconPacket, LanPeerTable,
    DEFAULT_LAN_DISCOVERY_PORT, LAN_BEACON_MAGIC,
};
use tokio::net::UdpSocket;
use tracing::{info, warn};

use crate::host_gateway::gateway_port;
use crate::ipc_server::DaemonContext;
use crate::lan_network::collect_lan_interfaces;
use crate::native_stream::server::stream_port;

pub fn lan_discovery_port() -> u16 {
    std::env::var("FREEDESK_LAN_DISCOVERY_PORT")
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(DEFAULT_LAN_DISCOVERY_PORT)
}

pub fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Clone)]
struct LocalBeaconSnapshot {
    device_id: String,
    device_name: String,
    hostname: String,
    allow_remote: bool,
    busy: bool,
    discoverable: bool,
    logged_in: bool,
    account_tag: Option<String>,
    pairing_code_tag: Option<String>,
    lan_ips: Vec<String>,
    broadcasts: Vec<Ipv4Addr>,
}

async fn build_snapshot(ctx: &DaemonContext) -> LocalBeaconSnapshot {
    let interfaces = collect_lan_interfaces();
    let lan_ips: Vec<String> = interfaces.iter().map(|i| i.ip.to_string()).collect();
    let mut broadcasts: Vec<Ipv4Addr> = Vec::new();
    let mut seen_bcast = HashSet::new();
    for iface in &interfaces {
        if seen_bcast.insert(iface.broadcast) {
            broadcasts.push(iface.broadcast);
        }
    }
    // Avoid sending 255.255.255.255 when directed physical subnet broadcasts exist,
    // otherwise EasyTier's virtual Wintun adapter forwards LAN beacons across P2P WAN peers.
    if broadcasts.is_empty() && seen_bcast.insert(Ipv4Addr::BROADCAST) {
        broadcasts.push(Ipv4Addr::BROADCAST);
    }

    let hostname = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "WINDOWS-PC".to_string());

    let mut guard = ctx.state.write().await;
    guard.lan_ips = lan_ips.clone();

    let (device_id, device_name, allow_remote, logged_in, account_tag) = match &guard.session {
        Some(s) => (
            s.device_id.clone(),
            s.device_name.clone(),
            s.allow_remote,
            true,
            Some(compute_account_tag(&s.user_id)),
        ),
        None => (
            guard.local_machine_id.clone(),
            hostname.clone(),
            true,
            false,
            None,
        ),
    };

    let pairing_code_tag = guard
        .active_pairing_code
        .as_deref()
        .map(compute_pairing_tag);
    let busy = guard.active_controlled_by.is_some() || guard.active_controlling.is_some();
    let discoverable = guard.lan_discoverable;

    LocalBeaconSnapshot {
        device_id,
        device_name,
        hostname,
        allow_remote,
        busy,
        discoverable,
        logged_in,
        account_tag,
        pairing_code_tag,
        lan_ips,
        broadcasts,
    }
}

fn make_beacon_packet(snap: &LocalBeaconSnapshot, kind: &str) -> LanBeaconPacket {
    LanBeaconPacket {
        magic: LAN_BEACON_MAGIC.to_string(),
        kind: kind.to_string(),
        device_id: snap.device_id.clone(),
        device_name: snap.device_name.clone(),
        hostname: snap.hostname.clone(),
        os: freedesk_core::api::PLATFORM.to_string(),
        gateway_port: gateway_port(),
        stream_port: stream_port(),
        allow_remote: snap.allow_remote,
        busy: snap.busy,
        discoverable: snap.discoverable,
        account_tag: snap.account_tag.clone(),
        pairing_code_tag: snap.pairing_code_tag.clone(),
        lan_ips: snap.lan_ips.clone(),
    }
}

fn should_broadcast_announce(snap: &LocalBeaconSnapshot) -> bool {
    snap.discoverable || snap.logged_in || snap.pairing_code_tag.is_some()
}

pub async fn run_lan_discovery(ctx: DaemonContext) {
    let port = lan_discovery_port();
    let bind_addr = format!("0.0.0.0:{port}");
    let socket = match UdpSocket::bind(&bind_addr).await {
        Ok(s) => s,
        Err(e) => {
            warn!("LAN discovery UDP bind {bind_addr} failed: {e}");
            return;
        }
    };
    if let Err(e) = socket.set_broadcast(true) {
        warn!("LAN discovery set_broadcast failed: {e}");
    }
    info!("FreeDesk LAN discovery listening on udp://0.0.0.0:{port}");

    let scan_notify = ctx.state.read().await.lan_scan_notify.clone();
    let mut table = LanPeerTable::new(String::new(), None);
    let mut recv_buf = [0u8; 4096];
    let mut tick = tokio::time::interval(Duration::from_secs(3));

    loop {
        tokio::select! {
            _ = tick.tick() => {
                let snap = build_snapshot(&ctx).await;
                table.set_identity(snap.device_id.clone(), snap.account_tag.clone());
                if should_broadcast_announce(&snap) {
                    let pkt = make_beacon_packet(&snap, "announce");
                    if let Ok(bytes) = serde_json::to_vec(&pkt) {
                        for bcast in &snap.broadcasts {
                            let target = SocketAddr::new(IpAddr::V4(*bcast), port);
                            let _ = socket.send_to(&bytes, target).await;
                        }
                    }
                }
                let peers = table.list_peers(now_epoch_ms());
                let mut guard = ctx.state.write().await;
                guard.lan_peers = peers;
            }
            _ = scan_notify.notified() => {
                let snap = build_snapshot(&ctx).await;
                table.set_identity(snap.device_id.clone(), snap.account_tag.clone());
                let discover_pkt = make_beacon_packet(&snap, "discover");
                if let Ok(bytes) = serde_json::to_vec(&discover_pkt) {
                    for bcast in &snap.broadcasts {
                        let target = SocketAddr::new(IpAddr::V4(*bcast), port);
                        let _ = socket.send_to(&bytes, target).await;
                    }
                }
                if should_broadcast_announce(&snap) {
                    let announce_pkt = make_beacon_packet(&snap, "announce");
                    if let Ok(bytes) = serde_json::to_vec(&announce_pkt) {
                        for bcast in &snap.broadcasts {
                            let target = SocketAddr::new(IpAddr::V4(*bcast), port);
                            let _ = socket.send_to(&bytes, target).await;
                        }
                    }
                }
            }
            recv = socket.recv_from(&mut recv_buf) => {
                let Ok((n, src)) = recv else {
                    continue;
                };
                let Ok(pkt) = serde_json::from_slice::<LanBeaconPacket>(&recv_buf[..n]) else {
                    continue;
                };
                if pkt.magic != LAN_BEACON_MAGIC {
                    continue;
                }
                let src_v4 = match src.ip() {
                    IpAddr::V4(v4) if freedesk_core::lan::is_valid_lan_ipv4(v4) => v4,
                    _ => continue,
                };

                let snap = build_snapshot(&ctx).await;
                table.set_identity(snap.device_id.clone(), snap.account_tag.clone());
                if pkt.device_id == snap.device_id {
                    continue;
                }

                if pkt.kind == "discover" {
                    if should_broadcast_announce(&snap) {
                        let reply = make_beacon_packet(&snap, "announce");
                        if let Ok(bytes) = serde_json::to_vec(&reply) {
                            let _ = socket.send_to(&bytes, src).await;
                        }
                    }
                    continue;
                }

                if table.upsert_from_beacon(&pkt, Some(src_v4), now_epoch_ms()) {
                    let peers = table.list_peers(now_epoch_ms());
                    let mut guard = ctx.state.write().await;
                    guard.lan_peers = peers;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn udp_discover_and_announce_roundtrip_on_loopback() {
        let host_sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let ctrl_sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let host_addr = host_sock.local_addr().unwrap();

        let host_pkt = LanBeaconPacket {
            magic: LAN_BEACON_MAGIC.into(),
            kind: "announce".into(),
            device_id: "host-dev-1".into(),
            device_name: "Host-PC".into(),
            hostname: "HOST-PC".into(),
            os: "windows".into(),
            gateway_port: 48190,
            stream_port: 48191,
            allow_remote: true,
            busy: false,
            discoverable: true,
            account_tag: Some(compute_account_tag("acct-1")),
            pairing_code_tag: None,
            lan_ips: vec!["192.168.10.22".into()],
        };
        let host_bytes = serde_json::to_vec(&host_pkt).unwrap();

        let server = tokio::spawn(async move {
            let mut buf = [0u8; 2048];
            let (n, src) = host_sock.recv_from(&mut buf).await.unwrap();
            let req: LanBeaconPacket = serde_json::from_slice(&buf[..n]).unwrap();
            assert_eq!(req.kind, "discover");
            host_sock.send_to(&host_bytes, src).await.unwrap();
        });

        let discover = LanBeaconPacket {
            kind: "discover".into(),
            device_id: "ctrl-dev-2".into(),
            device_name: "Ctrl-PC".into(),
            hostname: "CTRL-PC".into(),
            lan_ips: vec!["192.168.10.33".into()],
            ..host_pkt.clone()
        };
        ctrl_sock
            .send_to(&serde_json::to_vec(&discover).unwrap(), host_addr)
            .await
            .unwrap();

        let mut buf = [0u8; 2048];
        let (n, _) = ctrl_sock.recv_from(&mut buf).await.unwrap();
        let reply: LanBeaconPacket = serde_json::from_slice(&buf[..n]).unwrap();
        server.await.unwrap();

        let mut table = LanPeerTable::new("ctrl-dev-2", Some(compute_account_tag("acct-1")));
        assert!(table.upsert_from_beacon(&reply, None, 1000));
        let peers = table.list_peers(1000);
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].lan_ip, "192.168.10.22");
        assert!(peers[0].same_account);
    }
}
