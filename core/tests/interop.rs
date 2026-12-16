//! Old Windows hosts can omit controlling_other. Test the public API as a new client would.
use freedesk_core::adaptive::{NetworkSample, QualityTierId};
use freedesk_core::api::{
    TempPairingCreateResponse, TempPairingJoinResponse, TempPairingStatusResponse,
};
use freedesk_core::connection::{fetch_host_capabilities, select_tier, HostCapabilities};
use freedesk_core::session::{apply_pairing_status, ActiveTempPairing};
use serde_json::json;

#[tokio::test]
async fn gateway_negotiation_with_a_legacy_host() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let gateway = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = gateway.local_addr().unwrap().port();
    let reply = json!({
        "allow_remote": true, "hostname": "desk", "native_stream_online": true,
        "stream_port":48191, "recommended_app":"Desktop", "used_virtual_display":false
    });
    let server = tokio::spawn(async move {
        let (mut socket, _) = gateway.accept().await.unwrap();
        let mut reader = BufReader::new(&mut socket);
        let mut headers = String::new();
        while reader.read_line(&mut headers).await.unwrap() != 0 {
            if headers.ends_with("\r\n\r\n") {
                break;
            }
        }
        assert!(headers.starts_with("GET /host/capabilities HTTP/1.1\r\n"));
        assert!(headers
            .to_ascii_lowercase()
            .contains("\r\nx-freedesk-secret: test-secret\r\n"));
        let body = reply.to_string();
        socket
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                )
                .as_bytes(),
            )
            .await
            .unwrap();
    });
    let mut host: HostCapabilities = fetch_host_capabilities("127.0.0.1", port, "test-secret")
        .await
        .unwrap();
    server.await.unwrap();
    assert_eq!(host.stream_port, 48191);
    assert!(host.check_available().is_ok());
    host.controlling_other = Some("other".into());
    assert!(host.check_available().is_err());
    host.controlling_other = None;
    host.native_stream_online = false;
    assert!(host.check_available().is_err());
    host.native_stream_online = true;
    host.allow_remote = false;
    assert!(host.check_available().is_err());
}

#[test]
fn auto_respects_route_and_manual_tiers_override_the_probe() {
    let direct = NetworkSample {
        is_p2p: true,
        rtt_ms: 14.0,
        throughput_mbps: 80.0,
        packet_loss_pct: 0.0,
    };
    assert_eq!(select_tier("auto", direct).id, QualityTierId::Ultra);
    assert_eq!(
        select_tier(
            "auto",
            NetworkSample {
                is_p2p: false,
                ..direct
            }
        )
        .id,
        QualityTierId::High
    );
    assert_eq!(select_tier("smooth", direct).id, QualityTierId::Smooth);
    assert_eq!(select_tier("balanced", direct).id, QualityTierId::Balanced);
}

#[test]
fn pairing_roles_own_distinct_addresses_and_ignore_outdated_responses() {
    let network = json!({"network_name":"pair", "network_secret":"test"});
    let create: TempPairingCreateResponse = serde_json::from_value(json!({
        "ok":true, "code":"XYZ234", "status":"waiting", "host_token":"h",
        "expires_in":90, "expires_at":123, "mesh":network, "public_nodes":[]
    }))
    .unwrap();
    let join: TempPairingJoinResponse = serde_json::from_value(json!({
        "ok":true, "code":"XYZ234", "status":"paired", "controller_token":"c",
        "expires_at":123, "mesh":network,"public_nodes":[],
        "host":{"host_name":"desk", "prefer_virtual_display":false}
    }))
    .unwrap();
    let host = ActiveTempPairing::from(&create);
    let controller = ActiveTempPairing::from(&join);
    assert_eq!(host.role.ipv4_cidr(), "10.144.252.1/16");
    assert_eq!(controller.role.ipv4_cidr(), "10.144.252.2/16");
    assert_eq!(
        serde_json::to_value(&controller).unwrap()["role"],
        "controller"
    );
    assert_eq!(host.session_token, "h");
    assert_eq!(controller.session_token, "c");
    assert_eq!(controller.peer_name.as_deref(), Some("desk"));
    let mut active = Some(host);
    let mut status: TempPairingStatusResponse = serde_json::from_value(json!({
        "ok":true,"code":"OLD234","role":"host","status":"destroyed",
        "host_name":"desk","controller_name":"phone","host_prefer_virtual_display":false,"expires_at":123
    })).unwrap();
    assert!(!apply_pairing_status(&mut active, &status));
    assert!(active.is_some());
    status.code = "XYZ234".into();
    status.status = "paired".into();
    assert!(!apply_pairing_status(&mut active, &status));
    assert_eq!(active.as_ref().unwrap().peer_name.as_deref(), Some("phone"));
    status.status = "destroyed".into();
    assert!(apply_pairing_status(&mut active, &status));
    assert!(active.is_none());
    assert!(!apply_pairing_status(&mut active, &status));
}

#[tokio::test]
async fn gateway_cannot_redirect_mesh_credentials() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let gateway = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = gateway.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let (mut socket, _) = gateway.accept().await.unwrap();
        let mut buf = [0; 4096];
        assert!(socket.read(&mut buf).await.unwrap() > 0);
        socket.write_all(b"HTTP/1.1 302 Found\r\nLocation: /other\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
    });
    let err = fetch_host_capabilities("127.0.0.1", port, "test-secret")
        .await
        .unwrap_err();
    assert!(err.starts_with("capabilities HTTP 302"));
    server.await.unwrap();
}
