//! JSON boundary for the Swift clients. Network requests run on worker queues.
#[cfg(target_os = "macos")]
mod consent;
mod discovery;
use freedesk_core::{
    adaptive::NetworkSample,
    api::{ApiClient, ApiError, PatchDeviceRequest, PublicNode, RegisterDeviceRequest, PLATFORM},
    connection::{
        cancel_lan_control, fetch_host_capabilities, poll_lan_control, prepare_lan_stream,
        probe_mesh_bandwidth, request_lan_control, select_tier, ConnectCandidates,
    },
    lan::{compute_pairing_tag, sanitize_lan_ips},
    mesh::derive_deterministic_ipv4,
    session::{ActiveTempPairing, PairingRole},
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::ffi::{c_char, CStr, CString};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum LocalRequest {
    LanTick {
        config: discovery::Config,
    },
    LanStop,
    LanIps,
    LanPeer {
        ip: std::net::Ipv4Addr,
    },
    #[cfg(target_os = "macos")]
    LanConsent {
        input: Value,
    },
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum Request {
    Address {
        id: String,
    },
    SendOtp {
        email: String,
    },
    Login {
        email: String,
        password: String,
    },
    Register {
        email: String,
        password: String,
    },
    Verify {
        email: String,
        code: String,
    },
    Refresh {
        token: String,
    },
    Logout {
        token: String,
    },
    RegisterDevice {
        token: String,
        id: String,
        name: String,
        ip: String,
        allow: bool,
    },
    Bootstrap {
        token: String,
    },
    Devices {
        token: String,
    },
    Heartbeat {
        token: String,
        id: String,
        ip: String,
    },
    Update {
        token: String,
        id: String,
        name: String,
        allow: bool,
    },
    Delete {
        token: String,
        id: String,
    },
    Create {
        name: String,
    },
    Join {
        code: String,
        name: String,
    },
    Status {
        code: String,
        token: String,
        ip: String,
    },
    Destroy {
        code: String,
        token: String,
    },
    PrepareLan {
        ips: Vec<String>,
        port: u16,
        secret: String,
        quality: String,
        device_id: Option<String>,
        pairing_code: Option<String>,
    },
    LanRequest {
        ip: String,
        port: u16,
        name: String,
        device_id: Option<String>,
    },
    LanPoll {
        ip: String,
        port: u16,
        request_id: String,
    },
    LanCancel {
        ip: String,
        port: u16,
        request_id: String,
    },
    Prepare {
        port: u16,
        secret: String,
        quality: String,
        direct: bool,
    },
}

fn peers(nodes: &[PublicNode]) -> Vec<&str> {
    nodes.iter().map(|n| n.uri.as_str()).collect()
}

fn pairing(session: ActiveTempPairing, nodes: &[PublicNode], host_ips: &[String]) -> Value {
    json!({
        "host_lan_ips": sanitize_lan_ips(host_ips), "pairing_code_tag": compute_pairing_tag(&session.code),
        "code": session.code, "role": session.role, "session_token": session.session_token,
        "cidr": session.role.ipv4_cidr(), "expires_at": session.expires_at,
        "host_ip": PairingRole::Host.ipv4_cidr().split('/').next(),
        "controller_ip": PairingRole::Controller.ipv4_cidr().split('/').next(),
        "peer_name": session.peer_name, "peers": peers(nodes),
        "mesh": {"network_name": session.mesh_network_name, "network_secret": session.mesh_network_secret}
    })
}

// Route type comes from EasyTier, not the loopback address of the TCP forward.
async fn prepare(port: u16, secret: &str, quality: &str, direct: bool) -> Result<Value, String> {
    let host = "127.0.0.1";
    let probe = probe_mesh_bandwidth(host, port, direct).await?;
    let caps = fetch_host_capabilities(host, port, secret).await?;
    caps.check_available()?;
    let tier = select_tier(
        quality,
        NetworkSample {
            is_p2p: direct,
            rtt_ms: probe.rtt_ms,
            throughput_mbps: probe.throughput_mbps,
            packet_loss_pct: 0.0,
        },
    );
    Ok(
        json!({"stream_port": caps.stream_port, "tier":tier, "rtt_ms":probe.rtt_ms,
        "route": if direct { "p2p" } else { "relay" }}),
    )
}

fn check_peer(ip: &str, port: u16) -> Result<(), ApiError> {
    if port != 0 && ip.parse().is_ok_and(discovery::is_local_peer) {
        Ok(())
    } else {
        Err(ApiError::InvalidResponse("目标不在本机物理局域网内".into()))
    }
}

async fn dispatch(req: Request) -> Result<Value, ApiError> {
    use Request::*;
    let api = ApiClient::default();
    Ok(match req {
        Address { id } => json!(derive_deterministic_ipv4(&id)),
        SendOtp { email } => json!(api.send_email_otp(&email).await?),
        Login { email, password } => json!(api.login(&email, &password, None).await?),
        Register { email, password } => json!(api.register(&email, &password).await?),
        Verify { email, code } => json!(api.verify_email_otp(&email, &code, None).await?),
        Refresh { token } => json!(api.refresh(&token).await?),
        Logout { token } => {
            api.logout(&token).await?;
            json!(true)
        }
        RegisterDevice {
            token,
            id,
            name,
            ip,
            allow,
        } => {
            json!(
                api.register_device(
                    &token,
                    &RegisterDeviceRequest {
                        id: Some(id),
                        hostname: name.clone(),
                        device_name: name,
                        os: PLATFORM.into(),
                        machine_id: None,
                        virtual_ip: Some(ip),
                        lan_ips: discovery::local_ips(),
                        allow_remote: allow,
                        prefer_virtual_display: false,
                        device_pubkey: None,
                        evict_device_id: None,
                    }
                )
                .await?
            )
        }
        Bootstrap { token } => {
            let b = api.network_bootstrap(&token).await?;
            json!({"mesh": b.mesh, "peers": peers(&b.public_nodes)})
        }
        Devices { token } => json!(api.list_devices(&token).await?),
        Heartbeat { token, id, ip } => {
            api.heartbeat_with_lan(&token, &id, Some(&ip), &discovery::local_ips())
                .await?;
            json!(true)
        }
        Update {
            token,
            id,
            name,
            allow,
        } => {
            json!(
                api.patch_device(
                    &token,
                    &id,
                    &PatchDeviceRequest {
                        device_name: Some(name),
                        allow_remote: Some(allow),
                        ..Default::default()
                    }
                )
                .await?
            )
        }
        Delete { token, id } => {
            api.delete_device(&token, &id).await?;
            json!(true)
        }
        Create { name } => {
            let p = api
                .create_temp_pairing_with_lan(&name, false, &discovery::local_ips())
                .await?;
            pairing(ActiveTempPairing::from(&p), &p.public_nodes, &[])
        }
        Join { code, name } => {
            let p = api.join_temp_pairing(&code, &name).await?;
            pairing(
                ActiveTempPairing::from(&p),
                &p.public_nodes,
                &p.host.host_lan_ips,
            )
        }
        Status { code, token, ip } => json!(
            api.get_temp_pairing_status_with_lan(&code, &token, Some(&ip), &discovery::local_ips())
                .await?
        ),
        Destroy { code, token } => json!(api.destroy_temp_pairing(&code, &token).await?),
        PrepareLan {
            ips,
            port,
            secret,
            quality,
            device_id,
            pairing_code,
        } => {
            let device_id = device_id.filter(|id| !id.trim().is_empty());
            let pairing_code = pairing_code.filter(|code| !code.trim().is_empty());
            if port == 0 || secret.is_empty() || (device_id.is_none() && pairing_code.is_none()) {
                return Err(ApiError::InvalidResponse("缺少局域网目标信息".into()));
            }
            let candidates = ConnectCandidates {
                lan_ips: sanitize_lan_ips(&ips)
                    .into_iter()
                    .filter(|ip| check_peer(ip, port).is_ok())
                    .collect(),
                expected_device_id: device_id,
                expected_pairing_code: pairing_code,
                gateway_port: Some(port),
                virtual_ip: None,
            };
            match prepare_lan_stream(&candidates, "", &secret, &quality, false)
                .await
                .map_err(ApiError::InvalidResponse)?
            {
                None => json!({"reachable":false}),
                Some(plan) => json!({"reachable":true, "plan":{
                    "target_ip":plan.target_ip, "stream_port":plan.stream_port, "tier":plan.tier,
                    "route":plan.route, "rtt_ms":plan.measured_rtt_ms
                }}),
            }
        }
        LanRequest {
            ip,
            port,
            name,
            device_id,
        } => {
            check_peer(&ip, port)?;
            json!(request_lan_control(&ip, port, &name, device_id.as_deref())
                .await
                .map_err(ApiError::InvalidResponse)?)
        }
        LanPoll {
            ip,
            port,
            request_id,
        } => {
            check_peer(&ip, port)?;
            json!(poll_lan_control(&ip, port, &request_id)
                .await
                .map_err(ApiError::InvalidResponse)?)
        }
        LanCancel {
            ip,
            port,
            request_id,
        } => {
            check_peer(&ip, port)?;
            cancel_lan_control(&ip, port, &request_id)
                .await
                .map_err(ApiError::InvalidResponse)?;
            json!(true)
        }
        Prepare {
            port,
            secret,
            quality,
            direct,
        } => prepare(port, &secret, &quality, direct)
            .await
            .map_err(ApiError::InvalidResponse)?,
    })
}

fn run(input: &[u8]) -> Value {
    // No Tokio runtime or HTTP client is needed for a discovery tick or local decision.
    if let Ok(local) = serde_json::from_slice::<LocalRequest>(input) {
        let value = match local {
            LocalRequest::LanTick { config } => discovery::tick(config),
            LocalRequest::LanStop => {
                discovery::stop();
                json!(true)
            }
            LocalRequest::LanIps => json!(discovery::local_ips()),
            LocalRequest::LanPeer { ip } => json!(discovery::is_local_peer(ip)),
            #[cfg(target_os = "macos")]
            LocalRequest::LanConsent { input } => match consent::handle(input) {
                Ok(result) => result,
                Err(message) => return json!({"error":message}),
            },
        };
        return json!({"value":value});
    }
    let Ok(request) = serde_json::from_slice::<Request>(input) else {
        return json!({"error":"请求参数无效"});
    };
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return json!({"error":"网络初始化失败"});
    };
    match runtime.block_on(dispatch(request)) {
        Ok(value) => json!({"value":value}),
        Err(ApiError::Remote {
            status,
            code,
            message,
        }) => {
            json!({"error": message, "status": status, "code": code})
        }
        Err(ApiError::InvalidResponse(message)) => json!({"error":message}),
        Err(ApiError::Transport(_)) => {
            json!({"code":"NETWORK_ERROR", "error":"无法连接 SteedDesk 服务，请检查网络后重试"})
        }
    }
}

/// # Safety
/// `request` must point to a NUL-terminated string valid for the duration of this call.
#[no_mangle]
pub unsafe extern "C" fn desk_call(request: *const c_char) -> *mut c_char {
    let response = std::panic::catch_unwind(|| run(unsafe { CStr::from_ptr(request) }.to_bytes()))
        .unwrap_or_else(|_| json!({"error":"核心服务异常"}));
    CString::new(response.to_string())
        .expect("JSON escapes NUL")
        .into_raw()
}

/// # Safety
/// `reply` must be a pointer returned by desk_call and must be freed exactly once.
#[no_mangle]
pub unsafe extern "C" fn desk_free(reply: *mut c_char) {
    drop(unsafe { CString::from_raw(reply) });
}

#[cfg(test)]
mod tests;
