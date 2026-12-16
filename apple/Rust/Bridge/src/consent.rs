//! One consent state per running Mac host. The UI supplies the decision and
//! fresh random secret. All deadlines and request transitions live in core.
use freedesk_core::lan::{is_valid_lan_ipv4, LanConsentManager, SubmitRequestError};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::{LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Action {
    Peer {
        ip: Ipv4Addr,
    },
    Reset,
    Gateway {
        ip: Ipv4Addr,
        path: String,
        body: String,
        id: String,
    },
    Respond {
        id: String,
        secret: Option<String>,
        hostname: String,
        device_id: String,
    },
    Verify {
        ip: Ipv4Addr,
        secret: String,
    },
}

#[derive(Default)]
struct Session {
    consent: LanConsentManager,
    // Core checks IP for status and cancellation. Also pin the issued
    // credential to the requesting IP for capabilities and WebSocket.
    approved_ip: Option<String>,
}

#[derive(Deserialize)]
struct Payload {
    controller_name: Option<String>,
    controller_device_id: Option<String>,
    request_id: Option<String>,
}

impl Session {
    fn gateway(
        &mut self,
        ip: &str,
        path: &str,
        body: &str,
        id: &str,
        now: u64,
    ) -> Result<Value, String> {
        let data: Payload = serde_json::from_str(body).map_err(|_| "无效的请求内容")?;
        let (status, response) = match path {
            "/lan/request" => {
                let name: String = data
                    .controller_name
                    .as_deref()
                    .unwrap_or_default()
                    .trim()
                    .chars()
                    .filter(|c| {
                        !c.is_control()
                            && !matches!(c, '\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                    })
                    .take(64)
                    .collect();
                let name = if name.is_empty() {
                    format!("局域网设备 ({ip})")
                } else {
                    name
                };
                match self.consent.submit_request(
                    id.into(),
                    name,
                    ip.into(),
                    data.controller_device_id,
                    now,
                ) {
                    Ok(request) => (
                        "200 OK",
                        json!({"ok":true, "request_id":request.request_id,
                        "expires_in_ms":request.expires_at_ms.saturating_sub(now)}),
                    ),
                    Err(SubmitRequestError::BusyWithAnotherRequest) => (
                        "409 Conflict",
                        json!({"ok":false,"error":"对方正在处理另一条局域网控制请求"}),
                    ),
                    Err(SubmitRequestError::RejectCooldown { retry_after_ms }) => (
                        "429 Too Many Requests",
                        json!({"ok":false,"error":"请求已被拒绝，请稍后重试","retry_after_ms":retry_after_ms}),
                    ),
                }
            }
            "/lan/request/status" => {
                let request_id = data.request_id.ok_or("缺少请求标识")?;
                match self.consent.poll_status(&request_id, ip, now) {
                    Ok(result) => {
                        let mut reply = json!(result);
                        if let Some(secret) = reply["session_secret"].as_str() {
                            if !self.valid(ip, secret, now) {
                                reply = json!({"status":"expired"});
                            }
                        }
                        reply["ok"] = json!(true);
                        ("200 OK", reply)
                    }
                    Err(_) => (
                        "403 Forbidden",
                        json!({"ok":false,"error":"请求来源地址不匹配"}),
                    ),
                }
            }
            "/lan/request/cancel" => {
                let request_id = data.request_id.ok_or("缺少请求标识")?;
                (
                    "200 OK",
                    json!({"ok":true, "cancelled":self.consent.cancel(&request_id,ip,now)}),
                )
            }
            _ => return Err("未知请求".into()),
        };
        Ok(
            json!({"status":status, "body":response.to_string(), "pending":self.consent.pending_request(now)}),
        )
    }

    fn respond(
        &mut self,
        id: &str,
        secret: Option<String>,
        name: String,
        device: String,
        now: u64,
    ) -> Result<(), String> {
        let pending = self.consent.pending_request(now).ok_or("请求已过期")?;
        let approve = secret.is_some();
        self.consent
            .respond(id, approve, secret, 48191, name, device, now)?;
        if approve {
            self.approved_ip = Some(pending.controller_ip);
        }
        Ok(())
    }

    fn valid(&mut self, ip: &str, secret: &str, now: u64) -> bool {
        self.approved_ip.as_deref() == Some(ip) && self.consent.is_grant_secret_valid(secret, now)
    }
}

pub fn handle(input: Value) -> Result<Value, String> {
    static SESSIONS: LazyLock<Mutex<HashMap<String, Session>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    let key = input["host"].as_str().unwrap_or_default().to_owned();
    let action: Action = serde_json::from_value(input).map_err(|_| "无效的局域网授权参数")?;
    if let Action::Peer { ip } = action {
        return Ok(json!(
            is_valid_lan_ipv4(ip) && super::discovery::is_local_peer(ip)
        ));
    }
    if key.is_empty() {
        return Err("无效的本机共享会话".into());
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let mut sessions = SESSIONS.lock().map_err(|_| "无法读取局域网授权状态")?;
    match action {
        Action::Reset => {
            sessions.remove(&key);
        }
        Action::Gateway { ip, path, body, id } if is_valid_lan_ipv4(ip) => {
            return sessions.entry(key).or_default().gateway(
                &ip.to_string(),
                &path,
                &body,
                &id,
                now,
            );
        }
        Action::Respond {
            id,
            secret,
            hostname,
            device_id,
        } => {
            sessions
                .get_mut(&key)
                .ok_or("请求已过期")?
                .respond(&id, secret, hostname, device_id, now)?;
        }
        Action::Verify { ip, secret } => {
            return Ok(json!(sessions.get_mut(&key).is_some_and(|s| s.valid(
                &ip.to_string(),
                &secret,
                now
            ))));
        }
        _ => return Err("无效的局域网地址".into()),
    }
    Ok(json!(true))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(state: &mut Session, ip: &str, path: &str, data: Value, at: u64) -> (String, Value) {
        let r = state
            .gateway(ip, path, &data.to_string(), "new", at)
            .unwrap();
        (
            r["status"].as_str().unwrap().to_owned(),
            serde_json::from_str(r["body"].as_str().unwrap()).unwrap(),
        )
    }

    #[test]
    fn approvals_are_bound_to_the_requesting_ip_and_expire() {
        let mut s = Session::default();
        let addr = "192.168.1.3";
        let other = "192.168.1.4";
        let body = json!({"request_id":"new"});
        let status = "/lan/request/status";
        let (_, submitted) = post(
            &mut s,
            addr,
            "/lan/request",
            json!({"controller_name":"Win"}),
            0,
        );
        assert_eq!(submitted["request_id"], "new");
        assert_eq!(submitted["expires_in_ms"], 45_000);
        assert_eq!(
            post(&mut s, other, status, body.clone(), 1).0,
            "403 Forbidden"
        );
        assert_eq!(
            post(&mut s, other, "/lan/request/cancel", body.clone(), 2).1["cancelled"],
            false
        );
        assert_eq!(
            post(&mut s, addr, status, body.clone(), 3).1["status"],
            "pending"
        );
        s.respond("new", Some("once".into()), "Mac".into(), "test".into(), 4)
            .unwrap();
        assert_eq!(
            post(&mut s, other, status, body.clone(), 5).0,
            "403 Forbidden"
        );
        let approved = post(&mut s, addr, status, body, 6).1;
        assert_eq!(approved["status"], "approved");
        assert_eq!(approved["session_secret"], "once");
        assert_eq!(approved["device_id"], "test");
        assert_eq!(approved["stream_port"], 48191);
        assert!(!s.valid(other, "once", 7));
        assert!(!s.valid(addr, "wrong", 7));
        assert!(s.valid(addr, "once", 7));
        assert!(!s.valid(addr, "once", 120_004));
    }

    #[test]
    fn rejection_enforces_cooldown_and_cancellation_clears_pending() {
        let mut s = Session::default();
        let addr = "192.168.1.3";
        post(&mut s, addr, "/lan/request", json!({}), 0);
        s.respond("new", None, "Mac".into(), "test".into(), 5)
            .unwrap();
        assert_eq!(
            post(&mut s, addr, "/lan/request", json!({}), 10).0,
            "429 Too Many Requests"
        );
        post(&mut s, addr, "/lan/request", json!({}), 15_006);
        let (_, cancelled) = post(
            &mut s,
            addr,
            "/lan/request/cancel",
            json!({"request_id":"new"}),
            15_007,
        );
        assert_eq!(cancelled["cancelled"], true);
        assert!(s.consent.pending_request(15_008).is_none());
    }
}
