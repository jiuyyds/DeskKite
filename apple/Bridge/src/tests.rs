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
        "expires_at":600, "host":{"host_name":"pc","prefer_virtual_display":false},
        "mesh":{"network_name":"mesh","network_secret":"shared"},
        "public_nodes":[{"uri":"tcp://peer:1234","region":"cn","priority":1}]
    }))
    .unwrap();
    let result = pairing(ActiveTempPairing::from(&response), &response.public_nodes);
    assert_eq!(result["cidr"], "10.144.252.2/16");
    assert_eq!(result["host_ip"], "10.144.252.1");
    assert_eq!(result["session_token"], "controller");
    assert_eq!(result["mesh"]["network_secret"], "shared");
    assert_eq!(result["peers"][0], "tcp://peer:1234");
}
