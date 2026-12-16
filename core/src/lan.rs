//! LAN discovery, IP validation, and consent state machines shared across platforms.
use std::collections::{HashMap, HashSet};
use std::net::Ipv4Addr;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const DEFAULT_LAN_DISCOVERY_PORT: u16 = 48193;
pub const LAN_BEACON_MAGIC: &str = "DESKKITE_LAN_V1";
pub const LAN_CONSENT_TTL_MS: u64 = 45_000;
pub const LAN_REJECT_COOLDOWN_MS: u64 = 15_000;
pub const LAN_GRANT_CONNECT_TTL_MS: u64 = 120_000;
pub const LAN_PEER_TTL_MS: u64 = 15_000;
pub const MAX_LAN_IPS: usize = 8;

/// Returns true only for private RFC1918 LAN IPv4 addresses, excluding EasyTier's `10.144.0.0/16`,
/// loopback, link-local (`169.254.0.0/16`), CGNAT (`100.64.0.0/10`), multicast, and broadcast.
pub fn is_valid_lan_ipv4(ip: Ipv4Addr) -> bool {
    if ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_broadcast()
        || ip.is_documentation()
    {
        return false;
    }
    let [a, b, _, _] = ip.octets();
    // Exclude EasyTier virtual LAN range (10.144.0.0/16)
    if a == 10 && b == 144 {
        return false;
    }
    // RFC1918: 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16
    a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168)
}

/// Identifies virtual, tunnel, container, or VPN adapters that should not be advertised as physical LAN IPs.
pub fn is_virtual_adapter_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    const PATTERNS: &[&str] = &[
        "wintun",
        "easytier",
        "loopback",
        "vethernet",
        "hyper-v",
        "wsl",
        "docker",
        "vmware",
        "virtualbox",
        "vbox",
        "tailscale",
        "zerotier",
        "wireguard",
        "clash",
        "mihomo",
        "sing-box",
        "tap-windows",
        "openvpn",
        "hamachi",
        "radmin",
        "nordlynx",
        "teredo",
        "isatap",
        "bluetooth",
    ];
    PATTERNS.iter().any(|p| lower.contains(p))
}

/// Parses, filters, and deduplicates LAN IPv4 strings while preserving order.
pub fn sanitize_lan_ips(raw: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in raw {
        let trimmed = item.trim();
        let Ok(ip) = trimmed.parse::<Ipv4Addr>() else {
            continue;
        };
        if !is_valid_lan_ipv4(ip) {
            continue;
        }
        let s = ip.to_string();
        if seen.insert(s.clone()) {
            out.push(s);
            if out.len() >= MAX_LAN_IPS {
                break;
            }
        }
    }
    out
}

/// Computes the directed subnet broadcast IPv4 address for prefix lengths `1..=30`.
pub fn directed_broadcast_ipv4(ip: Ipv4Addr, prefix_len: u8) -> Option<Ipv4Addr> {
    if !(1..=30).contains(&prefix_len) {
        return None;
    }
    let mask = u32::MAX << (32 - u32::from(prefix_len));
    let addr = u32::from(ip);
    Some(Ipv4Addr::from(addr | !mask))
}

/// Derives an irreversible anonymous tag for same-account LAN discovery matching.
pub fn compute_account_tag(user_id: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"freedesk-acct-v1:");
    hasher.update(user_id.trim().as_bytes());
    let digest = hasher.finalize();
    hex::encode(&digest[..8])
}

/// Derives an irreversible anonymous tag for temporary pairing code LAN matching.
pub fn compute_pairing_tag(code: &str) -> String {
    let normalized: String = code
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .flat_map(|c| c.to_uppercase())
        .collect();
    let mut hasher = Sha256::new();
    hasher.update(b"freedesk-pair-v1:");
    hasher.update(normalized.as_bytes());
    let digest = hasher.finalize();
    hex::encode(&digest[..8])
}

pub fn constant_time_eq_bytes(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LanBeaconPacket {
    pub magic: String,
    pub kind: String,
    pub device_id: String,
    pub device_name: String,
    pub hostname: String,
    pub os: String,
    pub gateway_port: u16,
    pub stream_port: u16,
    pub allow_remote: bool,
    pub busy: bool,
    pub discoverable: bool,
    #[serde(default)]
    pub account_tag: Option<String>,
    #[serde(default)]
    pub pairing_code_tag: Option<String>,
    #[serde(default)]
    pub lan_ips: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LanPeer {
    pub device_id: String,
    pub device_name: String,
    pub hostname: String,
    pub os: String,
    pub lan_ip: String,
    pub gateway_port: u16,
    pub stream_port: u16,
    pub allow_remote: bool,
    pub busy: bool,
    pub discoverable: bool,
    pub same_account: bool,
    #[serde(default)]
    pub pairing_code_tag: Option<String>,
    pub last_seen_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PendingLanRequest {
    pub request_id: String,
    pub controller_name: String,
    pub controller_ip: String,
    #[serde(default)]
    pub controller_device_id: Option<String>,
    pub created_at_ms: u64,
    pub expires_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum LanConsentStatus {
    Pending {
        remaining_ms: u64,
    },
    Approved {
        session_secret: String,
        stream_port: u16,
        host_name: String,
        device_id: String,
    },
    Rejected {
        reason: String,
    },
    Expired,
}

#[derive(Debug, Default)]
pub struct LanPeerTable {
    self_device_id: String,
    local_account_tag: Option<String>,
    peers: HashMap<String, LanPeer>,
}

impl LanPeerTable {
    pub fn new(self_device_id: impl Into<String>, local_account_tag: Option<String>) -> Self {
        Self {
            self_device_id: self_device_id.into(),
            local_account_tag,
            peers: HashMap::new(),
        }
    }

    pub fn set_identity(
        &mut self,
        self_device_id: impl Into<String>,
        local_account_tag: Option<String>,
    ) {
        self.self_device_id = self_device_id.into();
        self.local_account_tag = local_account_tag;
        self.peers.remove(&self.self_device_id);
        for peer in self.peers.values_mut() {
            // Re-evaluating same_account happens on fresh beacons; clearing stale flag on account change.
            if self.local_account_tag.is_none() {
                peer.same_account = false;
            }
        }
    }

    /// Upserts a peer from a received beacon packet. Returns `true` if updated/inserted.
    pub fn upsert_from_beacon(
        &mut self,
        packet: &LanBeaconPacket,
        observed_source_ip: Option<Ipv4Addr>,
        now_ms: u64,
    ) -> bool {
        if packet.magic != LAN_BEACON_MAGIC
            || packet.kind != "announce"
            || packet.device_id.trim().is_empty()
            || packet.device_id == self.self_device_id
        {
            return false;
        }

        let chosen_ip = match observed_source_ip {
            Some(src_ip) => {
                // Reject beacons forwarded over EasyTier virtual subnet (10.144/16), VPN, or WAN.
                // Never fall back to packet.lan_ips when the actual UDP sender is not on physical LAN.
                if !is_valid_lan_ipv4(src_ip) {
                    return false;
                }
                Some(src_ip.to_string())
            }
            None => sanitize_lan_ips(&packet.lan_ips).into_iter().next(),
        };

        let Some(lan_ip) = chosen_ip else {
            return false;
        };

        let same_account = match (&self.local_account_tag, &packet.account_tag) {
            (Some(local), Some(remote)) if !local.is_empty() => {
                constant_time_eq_bytes(local.as_bytes(), remote.as_bytes())
            }
            _ => false,
        };

        let peer = LanPeer {
            device_id: packet.device_id.clone(),
            device_name: packet.device_name.clone(),
            hostname: packet.hostname.clone(),
            os: packet.os.clone(),
            lan_ip,
            gateway_port: packet.gateway_port,
            stream_port: packet.stream_port,
            allow_remote: packet.allow_remote,
            busy: packet.busy,
            discoverable: packet.discoverable,
            same_account,
            pairing_code_tag: packet.pairing_code_tag.clone(),
            last_seen_ms: now_ms,
        };
        self.peers.insert(packet.device_id.clone(), peer);
        true
    }

    pub fn prune(&mut self, now_ms: u64) {
        self.peers
            .retain(|_, p| now_ms.saturating_sub(p.last_seen_ms) <= LAN_PEER_TTL_MS);
    }

    pub fn list_peers(&mut self, now_ms: u64) -> Vec<LanPeer> {
        self.prune(now_ms);
        let mut out: Vec<LanPeer> = self.peers.values().cloned().collect();
        out.sort_by(|a, b| {
            b.same_account
                .cmp(&a.same_account)
                .then_with(|| a.device_name.cmp(&b.device_name))
                .then_with(|| a.device_id.cmp(&b.device_id))
        });
        out
    }

    pub fn lan_ip_for_device(&mut self, device_id: &str, now_ms: u64) -> Option<String> {
        self.prune(now_ms);
        self.peers.get(device_id).map(|p| p.lan_ip.clone())
    }

    pub fn lan_ip_for_pairing_code(&mut self, code: &str, now_ms: u64) -> Option<String> {
        self.prune(now_ms);
        let target = compute_pairing_tag(code);
        self.peers
            .values()
            .find(|p| p.pairing_code_tag.as_deref() == Some(target.as_str()))
            .map(|p| p.lan_ip.clone())
    }
}

#[derive(Debug, Clone)]
struct StoredDecision {
    controller_ip: String,
    status: LanConsentStatus,
    expires_at_ms: u64,
}

#[derive(Debug, Clone)]
struct ActiveLanGrant {
    secret: String,
    controller_name: String,
    #[allow(dead_code)]
    controller_ip: String,
    expires_at_ms: u64,
    in_use: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubmitRequestError {
    BusyWithAnotherRequest,
    RejectCooldown { retry_after_ms: u64 },
}

/// Deterministic state machine for cross-account LAN control approval and one-time session secrets.
#[derive(Debug, Default)]
pub struct LanConsentManager {
    pending: Option<PendingLanRequest>,
    decisions: HashMap<String, StoredDecision>,
    reject_cooldowns: HashMap<String, u64>,
    active_grant: Option<ActiveLanGrant>,
}

impl LanConsentManager {
    pub fn new() -> Self {
        Self::default()
    }

    fn gc(&mut self, now_ms: u64) {
        if let Some(ref req) = self.pending {
            if now_ms >= req.expires_at_ms {
                let expired = self.pending.take().unwrap();
                self.decisions.insert(
                    expired.request_id,
                    StoredDecision {
                        controller_ip: expired.controller_ip,
                        status: LanConsentStatus::Expired,
                        expires_at_ms: now_ms + 30_000,
                    },
                );
            }
        }
        self.decisions.retain(|_, d| now_ms < d.expires_at_ms);
        self.reject_cooldowns
            .retain(|_, until_ms| now_ms < *until_ms);
        if let Some(ref grant) = self.active_grant {
            if !grant.in_use && now_ms >= grant.expires_at_ms {
                self.active_grant = None;
            }
        }
    }

    pub fn submit_request(
        &mut self,
        request_id: String,
        controller_name: String,
        controller_ip: String,
        controller_device_id: Option<String>,
        now_ms: u64,
    ) -> Result<PendingLanRequest, SubmitRequestError> {
        self.gc(now_ms);

        if let Some(&until_ms) = self.reject_cooldowns.get(&controller_ip) {
            if now_ms < until_ms {
                return Err(SubmitRequestError::RejectCooldown {
                    retry_after_ms: until_ms - now_ms,
                });
            }
        }

        if let Some(ref existing) = self.pending {
            if existing.controller_ip == controller_ip {
                return Ok(existing.clone());
            }
            return Err(SubmitRequestError::BusyWithAnotherRequest);
        }

        let req = PendingLanRequest {
            request_id,
            controller_name,
            controller_ip,
            controller_device_id,
            created_at_ms: now_ms,
            expires_at_ms: now_ms + LAN_CONSENT_TTL_MS,
        };
        self.pending = Some(req.clone());
        Ok(req)
    }

    pub fn pending_request(&mut self, now_ms: u64) -> Option<PendingLanRequest> {
        self.gc(now_ms);
        self.pending.clone()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn respond(
        &mut self,
        request_id: &str,
        approve: bool,
        session_secret: Option<String>,
        stream_port: u16,
        host_name: String,
        device_id: String,
        now_ms: u64,
    ) -> Result<(), String> {
        self.gc(now_ms);
        let Some(ref cur) = self.pending else {
            return Err("请求已失效或超时".to_string());
        };
        if cur.request_id != request_id {
            return Err("请求标识不匹配或已过期".to_string());
        }
        let req = self.pending.take().unwrap();

        if approve {
            let secret = session_secret
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "missing generated session secret".to_string())?;
            self.active_grant = Some(ActiveLanGrant {
                secret: secret.clone(),
                controller_name: req.controller_name,
                controller_ip: req.controller_ip.clone(),
                expires_at_ms: now_ms + LAN_GRANT_CONNECT_TTL_MS,
                in_use: false,
            });
            self.decisions.insert(
                req.request_id,
                StoredDecision {
                    controller_ip: req.controller_ip,
                    status: LanConsentStatus::Approved {
                        session_secret: secret,
                        stream_port,
                        host_name,
                        device_id,
                    },
                    expires_at_ms: now_ms + LAN_GRANT_CONNECT_TTL_MS,
                },
            );
        } else {
            self.reject_cooldowns
                .insert(req.controller_ip.clone(), now_ms + LAN_REJECT_COOLDOWN_MS);
            self.decisions.insert(
                req.request_id,
                StoredDecision {
                    controller_ip: req.controller_ip,
                    status: LanConsentStatus::Rejected {
                        reason: "对方拒绝了你的局域网控制请求".to_string(),
                    },
                    expires_at_ms: now_ms + 30_000,
                },
            );
        }
        Ok(())
    }

    pub fn cancel(&mut self, request_id: &str, caller_ip: &str, now_ms: u64) -> bool {
        self.gc(now_ms);
        if let Some(ref cur) = self.pending {
            if cur.request_id == request_id && cur.controller_ip == caller_ip {
                self.pending = None;
                self.decisions.insert(
                    request_id.to_string(),
                    StoredDecision {
                        controller_ip: caller_ip.to_string(),
                        status: LanConsentStatus::Rejected {
                            reason: "请求已被控制端取消".to_string(),
                        },
                        expires_at_ms: now_ms + 15_000,
                    },
                );
                return true;
            }
        }
        false
    }

    pub fn poll_status(
        &mut self,
        request_id: &str,
        caller_ip: &str,
        now_ms: u64,
    ) -> Result<LanConsentStatus, &'static str> {
        self.gc(now_ms);
        if let Some(ref cur) = self.pending {
            if cur.request_id == request_id {
                if cur.controller_ip != caller_ip {
                    return Err("caller_mismatch");
                }
                return Ok(LanConsentStatus::Pending {
                    remaining_ms: cur.expires_at_ms.saturating_sub(now_ms),
                });
            }
        }
        if let Some(decision) = self.decisions.get(request_id) {
            if decision.controller_ip != caller_ip {
                return Err("caller_mismatch");
            }
            return Ok(decision.status.clone());
        }
        Ok(LanConsentStatus::Expired)
    }

    /// Checks whether a secret matches the active one-time LAN grant without mutating state.
    pub fn is_grant_secret_valid(&mut self, secret: &str, now_ms: u64) -> bool {
        self.gc(now_ms);
        let Some(ref grant) = self.active_grant else {
            return false;
        };
        constant_time_eq_bytes(secret.as_bytes(), grant.secret.as_bytes())
    }

    /// Verifies the one-time grant secret for starting a stream, marks it `in_use`, and returns
    /// the authorized controller name.
    pub fn verify_grant_secret(&mut self, secret: &str, now_ms: u64) -> Option<String> {
        self.gc(now_ms);
        let grant = self.active_grant.as_mut()?;
        if constant_time_eq_bytes(secret.as_bytes(), grant.secret.as_bytes()) {
            grant.in_use = true;
            Some(grant.controller_name.clone())
        } else {
            None
        }
    }

    pub fn revoke_active_grant(&mut self) {
        self.active_grant = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_and_sanitizes_lan_ipv4_addresses() {
        assert!(is_valid_lan_ipv4(Ipv4Addr::new(192, 168, 1, 20)));
        assert!(is_valid_lan_ipv4(Ipv4Addr::new(10, 0, 0, 5)));
        assert!(is_valid_lan_ipv4(Ipv4Addr::new(172, 16, 8, 9)));
        assert!(is_valid_lan_ipv4(Ipv4Addr::new(172, 31, 255, 1)));

        // Exclude EasyTier mesh, loopback, link-local, public, CGNAT, and non-RFC1918
        assert!(!is_valid_lan_ipv4(Ipv4Addr::new(10, 144, 12, 34)));
        assert!(!is_valid_lan_ipv4(Ipv4Addr::new(127, 0, 0, 1)));
        assert!(!is_valid_lan_ipv4(Ipv4Addr::new(169, 254, 10, 2)));
        assert!(!is_valid_lan_ipv4(Ipv4Addr::new(172, 32, 0, 1)));
        assert!(!is_valid_lan_ipv4(Ipv4Addr::new(8, 8, 8, 8)));
        assert!(!is_valid_lan_ipv4(Ipv4Addr::new(100, 64, 0, 1)));

        let cleaned = sanitize_lan_ips(&[
            "10.144.2.5".into(),
            " 192.168.1.10 ".into(),
            "not-an-ip".into(),
            "192.168.1.10".into(),
            "169.254.1.2".into(),
            "172.20.0.4".into(),
        ]);
        assert_eq!(cleaned, vec!["192.168.1.10", "172.20.0.4"]);
    }

    #[test]
    fn identifies_virtual_adapters_and_broadcast_addresses() {
        assert!(is_virtual_adapter_name("vEthernet (WSL)"));
        assert!(is_virtual_adapter_name("EasyTier Wintun"));
        assert!(is_virtual_adapter_name("VMware Network Adapter VMnet8"));
        assert!(is_virtual_adapter_name("Clash Meta Tunnel"));
        assert!(!is_virtual_adapter_name("以太网"));
        assert!(!is_virtual_adapter_name("WLAN"));

        assert_eq!(
            directed_broadcast_ipv4(Ipv4Addr::new(192, 168, 1, 55), 24),
            Some(Ipv4Addr::new(192, 168, 1, 255))
        );
        assert_eq!(
            directed_broadcast_ipv4(Ipv4Addr::new(10, 10, 4, 2), 16),
            Some(Ipv4Addr::new(10, 10, 255, 255))
        );
        assert_eq!(
            directed_broadcast_ipv4(Ipv4Addr::new(192, 168, 1, 1), 32),
            None
        );
    }

    #[test]
    fn account_and_pairing_tags_are_deterministic_and_case_insensitive() {
        assert_eq!(compute_account_tag("user-1"), compute_account_tag("user-1"));
        assert_ne!(compute_account_tag("user-1"), compute_account_tag("user-2"));
        assert_eq!(compute_account_tag("user-1").len(), 16);

        assert_eq!(compute_pairing_tag("ab3-cd4"), compute_pairing_tag("AB3CD4"));
        assert_ne!(compute_pairing_tag("AB3CD4"), compute_pairing_tag("XY789Z"));
    }

    #[test]
    fn peer_table_tracks_same_account_pairing_tags_and_ttl() {
        let mut table = LanPeerTable::new("self-dev", Some(compute_account_tag("user-a")));
        let pkt_same = LanBeaconPacket {
            magic: LAN_BEACON_MAGIC.into(),
            kind: "announce".into(),
            device_id: "dev-2".into(),
            device_name: "Studio".into(),
            hostname: "STUDIO-PC".into(),
            os: "windows".into(),
            gateway_port: 48190,
            stream_port: 48191,
            allow_remote: true,
            busy: false,
            discoverable: true,
            account_tag: Some(compute_account_tag("user-a")),
            pairing_code_tag: Some(compute_pairing_tag("K7M9PQ")),
            lan_ips: vec!["192.168.1.88".into()],
        };
        let pkt_other = LanBeaconPacket {
            device_id: "dev-3".into(),
            device_name: "Guest".into(),
            account_tag: Some(compute_account_tag("user-b")),
            pairing_code_tag: None,
            lan_ips: vec!["192.168.1.99".into()],
            ..pkt_same.clone()
        };

        assert!(table.upsert_from_beacon(&pkt_same, Some(Ipv4Addr::new(192, 168, 1, 88)), 1000));
        assert!(table.upsert_from_beacon(&pkt_other, Some(Ipv4Addr::new(192, 168, 1, 99)), 1200));

        // Self packet is ignored
        let mut pkt_self = pkt_same.clone();
        pkt_self.device_id = "self-dev".into();
        assert!(!table.upsert_from_beacon(&pkt_self, Some(Ipv4Addr::new(192, 168, 1, 2)), 1300));

        let peers = table.list_peers(2000);
        assert_eq!(peers.len(), 2);
        assert!(peers[0].same_account);
        assert_eq!(peers[0].device_id, "dev-2");
        assert!(!peers[1].same_account);

        assert_eq!(
            table.lan_ip_for_pairing_code("k7m9-pq", 2000).as_deref(),
            Some("192.168.1.88")
        );

        // Expires after TTL
        assert!(table.list_peers(2000 + LAN_PEER_TTL_MS + 1).is_empty());
    }

    #[test]
    fn consent_manager_enforces_ip_binding_cooldown_and_one_time_secret_revocation() {
        let mut mgr = LanConsentManager::new();
        mgr.submit_request(
            "req-1".into(),
            "Alice-PC".into(),
            "192.168.1.50".into(),
            Some("alice-dev".into()),
            1000,
        )
        .unwrap();

        // Different controller IP cannot hijack or cancel req-1
        assert_eq!(
            mgr.poll_status("req-1", "192.168.1.66", 1500),
            Err("caller_mismatch")
        );
        assert!(!mgr.cancel("req-1", "192.168.1.66", 1500));

        // Second concurrent request from another IP gets Busy
        assert_eq!(
            mgr.submit_request(
                "req-2".into(),
                "Bob-PC".into(),
                "192.168.1.66".into(),
                None,
                1600,
            ),
            Err(SubmitRequestError::BusyWithAnotherRequest)
        );

        // Rejecting triggers 15s cooldown for Alice's IP
        mgr.respond(
            "req-1",
            false,
            None,
            48191,
            "Host".into(),
            "host-1".into(),
            2000,
        )
        .unwrap();
        assert!(matches!(
            mgr.poll_status("req-1", "192.168.1.50", 2100),
            Ok(LanConsentStatus::Rejected { .. })
        ));
        assert!(matches!(
            mgr.submit_request(
                "req-3".into(),
                "Alice-PC".into(),
                "192.168.1.50".into(),
                None,
                5000,
            ),
            Err(SubmitRequestError::RejectCooldown { .. })
        ));

        // After cooldown, submit and approve
        mgr.submit_request(
            "req-4".into(),
            "Alice-PC".into(),
            "192.168.1.50".into(),
            None,
            20_000,
        )
        .unwrap();
        mgr.respond(
            "req-4",
            true,
            Some("one-time-secret-48hex".into()),
            48191,
            "Host".into(),
            "host-1".into(),
            21_000,
        )
        .unwrap();

        assert!(matches!(
            mgr.poll_status("req-4", "192.168.1.50", 21_500),
            Ok(LanConsentStatus::Approved { .. })
        ));
        assert!(mgr.is_grant_secret_valid("one-time-secret-48hex", 22_000));
        assert_eq!(
            mgr.verify_grant_secret("one-time-secret-48hex", 22_000).as_deref(),
            Some("Alice-PC")
        );

        // Active grant stays valid past connect TTL while in_use, until revoked
        assert!(mgr.is_grant_secret_valid("one-time-secret-48hex", 500_000));
        mgr.revoke_active_grant();
        assert!(!mgr.is_grant_secret_valid("one-time-secret-48hex", 500_001));
    }

    #[test]
    fn peer_table_rejects_beacons_forwarded_over_easytier_virtual_ip() {
        let acct = compute_account_tag("user-1");
        let mut table = LanPeerTable::new("dev-home", Some(acct.clone()));
        let remote_office_pkt = LanBeaconPacket {
            magic: LAN_BEACON_MAGIC.into(),
            kind: "announce".into(),
            device_id: "dev-office".into(),
            device_name: "Office-PC".into(),
            hostname: "OFFICE".into(),
            os: "windows".into(),
            gateway_port: 48190,
            stream_port: 48191,
            allow_remote: true,
            busy: false,
            discoverable: true,
            account_tag: Some(acct),
            pairing_code_tag: None,
            lan_ips: vec!["192.168.1.50".into()],
        };
        // Even though the payload contains 192.168.1.50, the UDP packet arrived via EasyTier 10.144/16
        assert!(!table.upsert_from_beacon(
            &remote_office_pkt,
            Some(Ipv4Addr::new(10, 144, 48, 179)),
            10_000
        ));
        assert!(table.list_peers(10_000).is_empty());
    }
}
