//! Local Windows UI/service protocol, separate from the network protocol.

mod messages;
pub use messages::*;

pub const NAMED_PIPE_PATH: &str = r"\\.\pipe\freedesk-daemon";

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_positive_acknowledgement_activates_a_pairing() {
        assert_eq!(IpcResponse::Ok.into_ack(), Ok(()));
        let failed = IpcResponse::Error {
            code: "MESH_START_FAILED".into(),
            message: "cannot start".into(),
        };
        assert_eq!(failed.into_ack(), Err("cannot start".into()));
        assert!(IpcResponse::Pong.into_ack().is_err());
    }

    #[test]
    fn older_ui_can_still_start_a_mesh_without_an_explicit_address() {
        let request = json!({"cmd":"start_mesh", "network_name":"desk", "network_secret":"test",
                            "peer_uris":[],"hostname":"pc"});
        assert!(matches!(
            serde_json::from_value::<IpcRequest>(request).unwrap(),
            IpcRequest::StartMesh { ipv4: None, pairing_code: None, .. }
        ));
        assert_eq!(
            serde_json::to_value(IpcResponse::Pong).unwrap(),
            json!({"type":"pong"})
        );
    }

    #[test]
    fn daemon_status_deserializes_legacy_payload_with_lan_defaults_and_new_requests() {
        let legacy = json!({
            "logged_in": false,
            "user": null,
            "device_id": null,
            "virtual_ip": null,
            "allow_remote": true,
            "keep_awake": true,
            "prefer_virtual_display": false,
            "active_controlled_by": null,
            "mesh_peers": []
        });
        let status: DaemonStatus = serde_json::from_value(legacy).unwrap();
        assert!(status.lan_discoverable);
        assert!(status.lan_ips.is_empty());
        assert!(status.lan_peers.is_empty());
        assert!(status.pending_lan_request.is_none());

        let req = IpcRequest::RespondLanRequest {
            request_id: "req-1".into(),
            approve: true,
        };
        let encoded = serde_json::to_string(&req).unwrap();
        let decoded: IpcRequest = serde_json::from_str(&encoded).unwrap();
        assert!(matches!(
            decoded,
            IpcRequest::RespondLanRequest { request_id, approve: true } if request_id == "req-1"
        ));
    }
}
