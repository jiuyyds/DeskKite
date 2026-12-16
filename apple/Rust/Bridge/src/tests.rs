use super::*;

fn invoke(request: Value) -> Value {
    let raw = CString::new(request.to_string()).unwrap();
    unsafe {
        let out = desk_call(raw.as_ptr());
        let value = serde_json::from_slice(CStr::from_ptr(out).to_bytes()).unwrap();
        desk_free(out);
        value
    }
}

#[test]
fn malformed_input_never_echoes_secrets() {
    let result = invoke(json!({"action":"login","password":"supersecret"}));
    assert!(result["error"].is_string());
    assert!(!result.to_string().contains("supersecret"));
}

#[test]
fn account_address_and_device_id_are_stable() {
    let result = invoke(json!({"action":"address","id":"desk"}));
    assert_eq!(
        result["value"],
        freedesk_core::mesh::derive_deterministic_ipv4("desk")
    );
}

#[test]
fn bridge_uses_the_core_pairing_role_and_keeps_tokens_separate() {
    let response: freedesk_core::api::TempPairingJoinResponse = serde_json::from_value(json!({
        "ok":true, "code":"ABC234","status":"paired","controller_token":"controller",
        "expires_at":600, "host":{"host_name":"pc","host_lan_ips":["192.168.1.23","10.144.1.1"],"prefer_virtual_display":false},
        "mesh":{"network_name":"mesh","network_secret":"shared"},
        "public_nodes":[{"uri":"tcp://peer:1234","region":"cn","priority":1}]
    }))
    .unwrap();
    let result = pairing(
        ActiveTempPairing::from(&response),
        &response.public_nodes,
        &response.host.host_lan_ips,
    );
    assert_eq!(result["host_lan_ips"], json!(["192.168.1.23"]));
    assert_eq!(result["pairing_code_tag"], compute_pairing_tag("ABC234"));
    assert_eq!(result["cidr"], "10.144.252.2/16");
    assert_eq!(result["host_ip"], "10.144.252.1");
    assert_eq!(result["controller_ip"], "10.144.252.2");
    assert_eq!(result["session_token"], "controller");
    assert_eq!(result["mesh"]["network_secret"], "shared");
    assert_eq!(result["peers"][0], "tcp://peer:1234");
}

#[test]
fn lan_probes_require_a_matching_physical_interface_and_an_identity() {
    let mut input = json!({"action":"prepare_lan","ips":["127.0.0.1","10.144.0.1","8.8.8.8"],
        "port":48190, "secret":"secret", "quality":"auto", "device_id":"windows-pc"});
    assert_eq!(invoke(input.clone())["value"], json!({"reachable":false}));
    input["device_id"] = Value::Null;
    assert!(invoke(input)["error"].is_string());
    for ip in ["127.0.0.1", "10.144.0.1", "8.8.8.8", "localhost"] {
        let result = invoke(json!({"action":"lan_request", "ip":ip,"port":48190, "name":"Mac"}));
        assert_eq!(result["error"], "目标不在本机物理局域网内");
    }
}

enum Burst {
    Disconnect,
    Unavailable,
    Success,
}

async fn mesh_gateway(burst: Burst) -> u16 {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let mut reader = BufReader::new(socket);
            let mut request = String::new();
            reader.read_line(&mut request).await.unwrap();
            let mut length = 0;
            let mut authorized = false;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).await.unwrap() == 0 || line == "\r\n" {
                    break;
                }
                if let Some((key, value)) = line.split_once(':') {
                    if key.eq_ignore_ascii_case("content-length") {
                        length = value.trim().parse().unwrap();
                    } else if key.eq_ignore_ascii_case("x-freedesk-secret") {
                        authorized = value.trim() == "key";
                    }
                }
            }
            let (status, body) = if request.starts_with("GET /probe/ping ") {
                ("200 OK", r#"{"ok":true}"#)
            } else if request.starts_with("POST /probe/burst ") {
                if matches!(burst, Burst::Disconnect) {
                    continue;
                }
                reader.read_exact(&mut vec![0; length]).await.unwrap();
                if matches!(burst, Burst::Unavailable) {
                    ("503 Unavailable", "{}")
                } else {
                    ("200 OK", r#"{"ok":true,"throughput_mbps":50.0}"#)
                }
            } else if request.starts_with("GET /host/capabilities ") && authorized {
                (
                    "200 OK",
                    r#"{"allow_remote":true,"hostname":"Mac","native_stream_online":true,"stream_port":49191,"recommended_app":"Desktop","used_virtual_display":false}"#,
                )
            } else {
                ("403 Forbidden", "{}")
            };
            let response = format!(
                "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            reader
                .get_mut()
                .write_all(response.as_bytes())
                .await
                .unwrap();
        }
    });
    port
}

#[tokio::test]
async fn mesh_prepare_keeps_rtt_and_uses_smooth_when_upload_disconnects() {
    let port = mesh_gateway(Burst::Disconnect).await;
    let plan = prepare(port, "key", "auto", false).await.unwrap();
    assert_eq!(plan["stream_port"], 49191);
    assert_eq!(plan["route"], "relay");
    assert!(plan["rtt_ms"].as_f64().unwrap() >= 0.0);
    assert_eq!(plan["tier"]["id"], "smooth");
}

#[tokio::test]
async fn mesh_prepare_preserves_manual_quality_and_checks_credentials_after_burst_error() {
    let port = mesh_gateway(Burst::Unavailable).await;
    let plan = prepare(port, "key", "balanced", true).await.unwrap();
    assert_eq!(plan["route"], "p2p");
    assert_eq!(plan["tier"]["id"], "balanced");
    let error = prepare(port, "wrong", "auto", true).await.unwrap_err();
    assert!(error.contains("403"), "{error}");
}

#[tokio::test]
async fn mesh_prepare_uses_the_measurement_for_auto_quality() {
    let port = mesh_gateway(Burst::Success).await;
    let plan = prepare(port, "key", "auto", false).await.unwrap();
    assert_eq!(plan["tier"]["id"], "high");
}
