//! One nonblocking UDP socket, driven by the foreground app's ticks.
use freedesk_core::{
    api::PLATFORM,
    connection::DEFAULT_GATEWAY_PORT,
    lan::{
        compute_account_tag, compute_pairing_tag, directed_broadcast_ipv4, is_valid_lan_ipv4,
        LanBeaconPacket, LanPeerTable, DEFAULT_LAN_DISCOVERY_PORT, LAN_BEACON_MAGIC, MAX_LAN_IPS,
    },
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    io,
    net::{Ipv4Addr, SocketAddr, UdpSocket},
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Deserialize)]
pub struct Config {
    pub device_id: String,
    pub name: String,
    pub user_id: Option<String>,
    pub pairing_code: Option<String>,
    pub allow_remote: bool,
    pub busy: bool,
    pub discoverable: bool,
    pub scan: bool,
}

#[derive(PartialEq, Eq)]
struct Interface {
    ip: Ipv4Addr,
    network: Ipv4Addr,
    broadcast: Ipv4Addr,
}

impl Interface {
    fn new(name: &str, ip: Ipv4Addr, mask: Ipv4Addr) -> Option<Self> {
        // Apple Wi-Fi and Ethernet use enN. Never advertise tunnel, cellular,
        // VM bridge or peer-to-peer interfaces, even when their IP is private.
        let suffix = name.strip_prefix("en")?;
        let mask = u32::from(mask);
        let prefix = mask.leading_ones();
        if suffix.is_empty()
            || !suffix.bytes().all(|c| c.is_ascii_digit())
            || !is_valid_lan_ipv4(ip)
            || prefix != mask.count_ones()
        {
            return None;
        }
        let network = Ipv4Addr::from(u32::from(ip) & mask);
        let broadcast = directed_broadcast_ipv4(ip, prefix as u8)?;
        (ip != network && ip != broadcast).then_some(Self {
            ip,
            network,
            broadcast,
        })
    }
}

#[cfg(unix)]
fn interfaces() -> Vec<Interface> {
    let mut links = Vec::new();
    let mut head = std::ptr::null_mut();
    // SAFETY: getifaddrs owns the list and strings until freeifaddrs. Copy
    // only AF_INET addresses, whose in_addr bytes are in network order.
    unsafe {
        if libc::getifaddrs(&mut head) != 0 {
            return links;
        }
        let mut next = head;
        while let Some(entry) = next.as_ref() {
            next = entry.ifa_next;
            let flags = entry.ifa_flags as i32;
            let required = libc::IFF_UP | libc::IFF_RUNNING | libc::IFF_BROADCAST;
            if flags & required != required
                || flags & (libc::IFF_LOOPBACK | libc::IFF_POINTOPOINT) != 0
                || entry.ifa_name.is_null()
                || entry.ifa_addr.is_null()
                || entry.ifa_netmask.is_null()
                || (*entry.ifa_addr).sa_family as i32 != libc::AF_INET
                || (*entry.ifa_netmask).sa_family as i32 != libc::AF_INET
            {
                continue;
            }
            let Ok(name) = std::ffi::CStr::from_ptr(entry.ifa_name).to_str() else {
                continue;
            };
            let ipv4 = |addr: *const libc::sockaddr| {
                Ipv4Addr::from(
                    (*addr.cast::<libc::sockaddr_in>())
                        .sin_addr
                        .s_addr
                        .to_ne_bytes(),
                )
            };
            if let Some(link) = Interface::new(name, ipv4(entry.ifa_addr), ipv4(entry.ifa_netmask))
            {
                links.push(link);
            }
        }
        libc::freeifaddrs(head);
    }
    links.sort_by_key(|link| link.ip);
    links.dedup_by_key(|link| link.ip);
    links.truncate(MAX_LAN_IPS);
    links
}

#[cfg(not(unix))]
fn interfaces() -> Vec<Interface> {
    Vec::new()
}

fn accepts(links: &[Interface], ip: Ipv4Addr) -> bool {
    is_valid_lan_ipv4(ip)
        && !links.iter().any(|link| ip == link.ip)
        && links
            .iter()
            .any(|link| link.network < ip && ip < link.broadcast)
}

pub fn is_local_peer(ip: Ipv4Addr) -> bool {
    accepts(&interfaces(), ip)
}

fn addresses(links: &[Interface]) -> Vec<String> {
    links.iter().map(|link| link.ip.to_string()).collect()
}

pub fn local_ips() -> Vec<String> {
    addresses(&interfaces())
}

impl Config {
    fn account_tag(&self) -> Option<String> {
        self.user_id
            .as_deref()
            .filter(|id| !id.trim().is_empty())
            .map(compute_account_tag)
    }

    fn announce(&self, ips: &[String]) -> Option<LanBeaconPacket> {
        if !cfg!(target_os = "macos") || !self.allow_remote || self.device_id.is_empty() {
            return None;
        }
        let account_tag = self.account_tag();
        let pairing_code_tag = self
            .pairing_code
            .as_deref()
            .filter(|code| !code.trim().is_empty())
            .map(compute_pairing_tag);
        if !self.discoverable && account_tag.is_none() && pairing_code_tag.is_none() {
            return None;
        }
        // Same-account and pairing lookups only need the ID or tag and
        // observed UDP source. Avoid broadcasting a hidden Mac's identity.
        let name = if self.discoverable {
            self.name.clone()
        } else {
            String::new()
        };
        Some(LanBeaconPacket {
            magic: LAN_BEACON_MAGIC.into(),
            kind: "announce".into(),
            device_id: self.device_id.clone(),
            device_name: name.clone(),
            hostname: name,
            os: PLATFORM.into(),
            gateway_port: DEFAULT_GATEWAY_PORT,
            stream_port: 48191,
            allow_remote: true,
            busy: self.busy,
            discoverable: self.discoverable,
            account_tag,
            pairing_code_tag,
            lan_ips: if self.discoverable {
                ips.to_vec()
            } else {
                Vec::new()
            },
        })
    }
}

// Windows replies to the source socket. A scan needs no identifying fields.
fn discover() -> LanBeaconPacket {
    LanBeaconPacket {
        magic: LAN_BEACON_MAGIC.into(),
        kind: "discover".into(),
        device_id: "controller".into(),
        device_name: String::new(),
        hostname: String::new(),
        os: String::new(),
        gateway_port: 0,
        stream_port: 0,
        allow_remote: false,
        busy: false,
        discoverable: false,
        account_tag: None,
        pairing_code_tag: None,
        lan_ips: Vec::new(),
    }
}

/// Returns true only for a discovery probe needing a unicast reply.
fn ingest(
    table: &mut LanPeerTable,
    links: &[Interface],
    source: Ipv4Addr,
    bytes: &[u8],
    now: u64,
) -> bool {
    if !accepts(links, source) {
        return false;
    }
    let Ok(packet) = serde_json::from_slice::<LanBeaconPacket>(bytes) else {
        return false;
    };
    if packet.magic != LAN_BEACON_MAGIC {
        return false;
    }
    if packet.kind == "discover" {
        return true;
    }
    if packet.gateway_port != 0 && packet.stream_port != 0 {
        table.upsert_from_beacon(&packet, Some(source), now);
    }
    false
}

struct Discovery {
    socket: UdpSocket,
    links: Vec<Interface>,
    device_id: String,
    account_tag: Option<String>,
    peers: LanPeerTable,
    last_announce: Option<Vec<u8>>,
    last_sent: Instant,
}

impl Discovery {
    fn open(
        links: Vec<Interface>,
        device_id: String,
        account_tag: Option<String>,
    ) -> io::Result<Self> {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, DEFAULT_LAN_DISCOVERY_PORT))?;
        socket.set_nonblocking(true)?;
        socket.set_broadcast(true)?;
        Ok(Self {
            socket,
            links,
            peers: LanPeerTable::new(&device_id, account_tag.clone()),
            device_id,
            account_tag,
            last_announce: None,
            last_sent: Instant::now(),
        })
    }

    fn update(
        &mut self,
        scan: bool,
        announcement: Option<LanBeaconPacket>,
        now: u64,
    ) -> Option<String> {
        let mut issue = None;
        let mut send = |bytes: &[u8], target: SocketAddr| {
            if let Err(err) = self.socket.send_to(bytes, target) {
                issue = Some(format!("无法发送局域网发现消息：{err}"));
            }
        };
        let announce = announcement.and_then(|packet| serde_json::to_vec(&packet).ok());
        if scan
            || self.last_announce != announce
            || self.last_sent.elapsed() >= Duration::from_secs(3)
        {
            let probe = scan.then(|| serde_json::to_vec(&discover()).unwrap());
            for link in &self.links {
                let target = SocketAddr::from((link.broadcast, DEFAULT_LAN_DISCOVERY_PORT));
                if let Some(bytes) = &probe {
                    send(bytes, target);
                }
                if let Some(bytes) = &announce {
                    send(bytes, target);
                }
            }
            self.last_sent = Instant::now();
            self.last_announce = announce;
        }
        // Bound work per tick even on a busy Wi-Fi network.
        let mut bytes = [0; 4096];
        for _ in 0..64 {
            match self.socket.recv_from(&mut bytes) {
                Ok((n, SocketAddr::V4(src))) => {
                    if ingest(&mut self.peers, &self.links, *src.ip(), &bytes[..n], now) {
                        if let Some(reply) = &self.last_announce {
                            send(reply, src.into());
                        }
                    }
                }
                Ok(_) => continue,
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => break,
                Err(err) => return Some(format!("无法接收局域网发现消息：{err}")),
            }
        }
        issue
    }
}

static STATE: Mutex<Option<Discovery>> = Mutex::new(None);

pub fn stop() {
    *STATE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

pub fn tick(config: Config) -> Value {
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let links = interfaces();
    let ips = addresses(&links);
    if links.is_empty() {
        *state = None;
        return json!({"local_ips": ips, "peers": []});
    }
    // Flush queued datagrams and stale same-account flags on changes.
    let tag = config.account_tag();
    let reset = state.as_ref().is_none_or(|d| {
        d.links != links || d.device_id != config.device_id || d.account_tag != tag
    });
    if reset {
        *state = None;
        match Discovery::open(links, config.device_id.clone(), tag) {
            Ok(discovery) => *state = Some(discovery),
            Err(err) => {
                return json!({"local_ips": ips, "peers": [], "issue": format!("无法开启局域网发现：{err}")})
            }
        }
    }
    let current = state.as_mut().unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let issue = current.update(reset || config.scan, config.announce(&ips), now);
    json!({"local_ips": ips, "peers": current.peers.list_peers(now), "issue": issue})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> Ipv4Addr {
        s.parse().unwrap()
    }

    #[test]
    fn physical_links_filter_virtual_addresses_and_use_the_real_netmask() {
        let mask = ip("255.255.254.0");
        let local = ip("192.168.2.20");
        for name in ["utun3", "lo0", "bridge100", "en", "en0:1", "awdl0"] {
            assert!(Interface::new(name, local, mask).is_none());
        }
        assert!(Interface::new("en0", ip("10.144.2.1"), mask).is_none());
        assert!(Interface::new("en0", local, ip("255.0.255.0")).is_none());
        let links = [Interface::new("en10", local, mask).unwrap()];
        assert_eq!(links[0].broadcast, ip("192.168.3.255"));
        assert!(accepts(&links, ip("192.168.3.22")));
        for addr in [
            "192.168.2.0",
            "192.168.2.20",
            "192.168.3.255",
            "192.168.4.2",
            "10.144.1.2",
        ] {
            assert!(!accepts(&links, ip(addr)), "{addr}");
        }
    }

    #[test]
    fn scans_are_anonymous_and_only_enabled_hosts_announce() {
        let probe = discover();
        assert_eq!(probe.kind, "discover");
        assert!(probe.device_name.is_empty() && probe.hostname.is_empty());
        assert!(probe.account_tag.is_none() && probe.pairing_code_tag.is_none());
        assert!(!probe.allow_remote && !probe.discoverable);
        let mut config = Config {
            device_id: "mac-1".into(),
            name: "Mac".into(),
            user_id: Some("user-local".into()),
            pairing_code: Some("K7M9PQ".into()),
            allow_remote: false,
            busy: false,
            discoverable: false,
            scan: true,
        };
        assert!(config.announce(&[]).is_none());
        config.allow_remote = true;
        if cfg!(target_os = "macos") {
            let host = config.announce(&["192.168.1.3".into()]).unwrap();
            assert_eq!(host.account_tag.as_deref(), Some("76164ab862579383"));
            assert_eq!(host.pairing_code_tag.as_deref(), Some("0520e3b67c0b5751"));
            assert_eq!((host.gateway_port, host.stream_port), (48190, 48191));
            assert!(!host.discoverable);
            assert!(
                host.device_name.is_empty() && host.hostname.is_empty() && host.lan_ips.is_empty()
            );
        } else {
            assert!(config.announce(&[]).is_none());
        }
        config.user_id = None;
        config.pairing_code = None;
        assert!(config.announce(&[]).is_none());
    }

    #[test]
    fn windows_beacons_use_observed_ip_and_expire_and_only_probes_trigger_replies() {
        let links = [Interface::new("en0", ip("192.168.2.1"), ip("255.255.255.0")).unwrap()];
        let mut table = LanPeerTable::new("mac", Some("76164ab862579383".into()));
        let windows = br#"{
            "magic":"DESKKITE_LAN_V1","kind":"announce","device_id":"win","device_name":"Studio",
            "hostname":"PC","os":"windows","gateway_port":48190,"stream_port":48191,
            "allow_remote":true,"busy":false,"discoverable":true,"account_tag":"76164ab862579383",
            "lan_ips":["192.168.2.7"]
        }"#;
        assert!(!ingest(&mut table, &links, ip("10.144.0.7"), windows, 1));
        assert!(table.list_peers(1).is_empty());
        let remote = ip("192.168.2.9");
        assert!(!ingest(&mut table, &links, remote, windows, 2));
        let peers = table.list_peers(3);
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].lan_ip, "192.168.2.9");
        assert!(peers[0].same_account);
        assert!(table.list_peers(15_003).is_empty());
        let bytes = serde_json::to_vec(&discover()).unwrap();
        assert!(ingest(&mut table, &links, remote, &bytes, 20_000));
        assert!(!ingest(&mut table, &links, links[0].ip, &bytes, 20_000));
        assert!(table.list_peers(20_000).is_empty());
    }
}
