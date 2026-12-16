//! Synchronous JSON boundary for the Swift clients. Only the app's worker queues call this.
use freedesk_core::{
    adaptive::NetworkSample,
    api::{ApiClient, ApiError, PatchDeviceRequest, PublicNode, RegisterDeviceRequest, PLATFORM},
    connection::{fetch_host_capabilities, probe_remote_bandwidth, select_tier},
    mesh::derive_deterministic_ipv4,
    session::{ActiveTempPairing, PairingRole},
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::ffi::{c_char, CStr, CString};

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

fn pairing(session: ActiveTempPairing, nodes: &[PublicNode]) -> Value {
    json!({
        "code": session.code, "role": session.role, "session_token": session.session_token,
        "cidr": session.role.ipv4_cidr(), "expires_at": session.expires_at,
        "host_ip": PairingRole::Host.ipv4_cidr().split('/').next(),
        "peer_name": session.peer_name, "peers": peers(nodes),
        "mesh": {"network_name": session.mesh_network_name, "network_secret": session.mesh_network_secret}
    })
}

// Route type comes from EasyTier, not the loopback address of the TCP forward.
async fn prepare(port: u16, secret: &str, quality: &str, direct: bool) -> Result<Value, String> {
    let host = "127.0.0.1";
    let probe = probe_remote_bandwidth(host, port).await?;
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
    Ok(json!({"stream_port": caps.stream_port, "tier":tier}))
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
                        virtual_ip: Some(ip),
                        lan_ips: Vec::new(),
                        allow_remote: allow,
                        prefer_virtual_display: false,
                        device_pubkey: None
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
            api.heartbeat(&token, &id, Some(&ip)).await?;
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
            let p = api.create_temp_pairing(&name, false).await?;
            pairing(ActiveTempPairing::from(&p), &p.public_nodes)
        }
        Join { code, name } => {
            let p = api.join_temp_pairing(&code, &name).await?;
            pairing(ActiveTempPairing::from(&p), &p.public_nodes)
        }
        Status { code, token, ip } => json!(
            api.get_temp_pairing_status(&code, &token, Some(&ip))
                .await?
        ),
        Destroy { code, token } => json!(api.destroy_temp_pairing(&code, &token).await?),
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
        Err(ApiError::Transport(_)) => json!({"error":"无法连接 SteedDesk 服务，请检查网络后重试"}),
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
