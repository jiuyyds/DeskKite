//! Deterministic addressing and EasyTier telemetry without process management.
use crate::model::MeshPeerStatus;
use serde::Deserialize;
use sha2::{Digest, Sha256};

/// Derives a collision-resistant virtual LAN CIDR (`10.144.<10..249>.<2..251>/16`)
/// from a stable seed (such as `device_id`) so the node immediately gets a virtual IP
/// without waiting for remote DHCP discovery.
pub fn derive_deterministic_ipv4(seed: &str) -> String {
    let digest = Sha256::digest(seed.as_bytes());
    let o1 = (digest[0] % 240) + 10;
    let o2 = (digest[1] % 250) + 2;
    format!("10.144.{o1}.{o2}/16")
}

pub fn parse_easytier_node_ipv4(json_str: &str) -> Option<String> {
    let val: serde_json::Value = serde_json::from_str(json_str).ok()?;
    let raw = val
        .get("ipv4_addr")
        .or_else(|| val.get("ipv4"))
        .and_then(|v| v.as_str())
        .or_else(|| {
            val.get("ipv4_addr")
                .and_then(|v| v.get("addr"))
                .and_then(|v| v.as_str())
        })?;
    let ip = raw.split('/').next()?.trim();
    if ip.is_empty() || ip == "0.0.0.0" {
        None
    } else {
        Some(ip.to_string())
    }
}

#[derive(Debug, Deserialize)]
struct RawEasyTierPeer {
    #[serde(default)]
    ipv4: String,
    #[serde(default)]
    hostname: String,
    #[serde(default)]
    cost: String,
    #[serde(default)]
    lat_ms: String,
    #[serde(default)]
    loss_rate: String,
}

pub fn parse_easytier_peer_json(json_str: &str) -> Result<Vec<MeshPeerStatus>, String> {
    let raw: Vec<RawEasyTierPeer> =
        serde_json::from_str(json_str).map_err(|e| format!("invalid easytier json: {e}"))?;

    let mut peers = Vec::with_capacity(raw.len());
    for item in raw {
        let ipv4 = item
            .ipv4
            .split('/')
            .next()
            .unwrap_or(&item.ipv4)
            .trim()
            .to_string();
        if ipv4.is_empty() {
            continue;
        }
        let lower_cost = item.cost.trim().to_ascii_lowercase();
        let is_p2p = lower_cost == "p2p" || lower_cost == "local";
        let route_label = if is_p2p {
            "P2P直连".to_string()
        } else if item.cost.trim().is_empty() {
            "未知".to_string()
        } else {
            format!("中继 ({})", item.cost.trim())
        };

        let latency_ms = item
            .lat_ms
            .trim()
            .trim_end_matches("ms")
            .trim()
            .parse::<f64>()
            .ok();

        let loss_rate_pct = item
            .loss_rate
            .trim()
            .trim_end_matches('%')
            .trim()
            .parse::<f64>()
            .ok()
            .map(|v| {
                if v <= 1.0 && !item.loss_rate.contains('%') {
                    v * 100.0
                } else {
                    v
                }
            });

        peers.push(MeshPeerStatus {
            ipv4,
            hostname: item.hostname,
            is_p2p,
            route_label,
            latency_ms,
            loss_rate_pct,
        });
    }

    Ok(peers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_easytier_cli_peer_json() {
        let sample = r#"[
            {"ipv4":"10.144.0.10/24","hostname":"HOME-PC","cost":"p2p","lat_ms":"16.4","loss_rate":"0.00%"},
            {"ipv4":"10.144.0.11/24","hostname":"OFFICE-LAPTOP","cost":"relay","lat_ms":"72.0ms","loss_rate":"0.5%"}
        ]"#;
        let peers = parse_easytier_peer_json(sample).unwrap();
        assert_eq!(peers.len(), 2);
        assert_eq!(peers[0].ipv4, "10.144.0.10");
        assert!(peers[0].is_p2p);
        assert_eq!(peers[0].latency_ms, Some(16.4));
        assert!(!peers[1].is_p2p);
        assert_eq!(peers[1].latency_ms, Some(72.0));
        assert_eq!(peers[1].loss_rate_pct, Some(0.5));
    }

    #[test]
    fn parses_easytier_node_ipv4() {
        assert_eq!(
            parse_easytier_node_ipv4(r#"{"ipv4_addr":"10.144.0.5/24","hostname":"PC"}"#),
            Some("10.144.0.5".to_string())
        );
        assert_eq!(parse_easytier_node_ipv4(r#"{"ipv4_addr":""}"#), None);
    }

    #[test]
    fn derives_deterministic_mesh_ipv4() {
        let a = derive_deterministic_ipv4("device-uuid-1");
        let b = derive_deterministic_ipv4("device-uuid-1");
        let c = derive_deterministic_ipv4("device-uuid-2");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert!(a.starts_with("10.144."));
        assert!(a.ends_with("/16"));
    }
}
