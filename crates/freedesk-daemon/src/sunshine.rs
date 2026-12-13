use std::time::Duration;

use freedesk_core::pairing::{parse_server_info, HostServerInfo};
use tracing::{info, warn};

use crate::credentials::SunshineAuth;

pub const EXTERNAL_SUNSHINE_HTTP_PORT: u16 = 47989;
pub const EXTERNAL_SUNSHINE_WEBUI_PORT: u16 = 47990;

fn build_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(4))
        .danger_accept_invalid_certs(true)
        .build()
        .map_err(|e| format!("sunshine http client build: {e}"))
}

pub async fn probe_sunshine(http_port: u16) -> Result<HostServerInfo, String> {
    let client = build_client()?;
    let url = format!("http://127.0.0.1:{http_port}/serverinfo");
    let res = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("sunshine /serverinfo ({url}) unreachable: {e}"))?;
    if !res.status().is_success() {
        return Err(format!("sunshine /serverinfo HTTP {}", res.status()));
    }
    let xml = res
        .text()
        .await
        .map_err(|e| format!("read sunshine /serverinfo: {e}"))?;
    parse_server_info(&xml).map_err(|e| e.to_string())
}

pub async fn submit_pin(
    webui_port: u16,
    auth: &SunshineAuth,
    pin: &str,
    client_name: &str,
) -> Result<(), String> {
    let client = build_client()?;
    let url = format!("https://127.0.0.1:{webui_port}/api/pin");
    let res = client
        .post(&url)
        .basic_auth(&auth.username, Some(&auth.password))
        .json(&serde_json::json!({
            "pin": pin,
            "name": client_name,
        }))
        .send()
        .await
        .map_err(|e| format!("sunshine /api/pin request failed: {e}"))?;

    if !res.status().is_success() {
        let status = res.status();
        let body = res.text().await.unwrap_or_default();
        return Err(format!("sunshine /api/pin failed ({status}): {body}"));
    }
    Ok(())
}

pub async fn close_active_app(webui_port: u16, auth: &SunshineAuth) -> Result<(), String> {
    let client = build_client()?;
    let url = format!("https://127.0.0.1:{webui_port}/api/apps/close");
    let res = client
        .post(&url)
        .basic_auth(&auth.username, Some(&auth.password))
        .send()
        .await
        .map_err(|e| format!("sunshine /api/apps/close failed: {e}"))?;

    if !res.status().is_success() {
        let status = res.status();
        let body = res.text().await.unwrap_or_default();
        return Err(format!("sunshine /api/apps/close failed ({status}): {body}"));
    }
    Ok(())
}

/// Best-effort Apollo multi-client permission grant.
/// Vanilla Sunshine does not expose `perm` on clients and degrades gracefully.
pub async fn grant_apollo_client_permissions(
    webui_port: u16,
    auth: &SunshineAuth,
    client_name: &str,
) {
    let Ok(client) = build_client() else {
        return;
    };

    let Ok(res) = client
        .get(format!("https://127.0.0.1:{webui_port}/api/clients/list"))
        .basic_auth(&auth.username, Some(&auth.password))
        .send()
        .await
    else {
        return;
    };

    if !res.status().is_success() {
        return;
    }

    let Ok(payload) = res.json::<serde_json::Value>().await else {
        return;
    };

    let Some(clients) = payload.get("named_certs").and_then(|v| v.as_array()) else {
        return;
    };

    let matched: Vec<&serde_json::Value> = clients
        .iter()
        .filter(|item| {
            item.get("perm").is_some()
                && item
                    .get("name")
                    .and_then(|n| n.as_str())
                    .map(|n| n.eq_ignore_ascii_case(client_name))
                    .unwrap_or(false)
        })
        .collect();

    let targets: Vec<&serde_json::Value> = if matched.is_empty() {
        clients
            .iter()
            .rev()
            .filter(|item| item.get("perm").is_some() && item.get("uuid").is_some())
            .take(1)
            .collect()
    } else {
        matched
    };

    for item in targets {
        let Some(uuid) = item.get("uuid").and_then(|u| u.as_str()) else {
            continue;
        };
        let name = item
            .get("name")
            .and_then(|n| n.as_str())
            .unwrap_or(client_name);

        let update_res = client
            .post(format!("https://127.0.0.1:{webui_port}/api/clients/update"))
            .basic_auth(&auth.username, Some(&auth.password))
            .json(&serde_json::json!({
                "uuid": uuid,
                "name": name,
                "perm": 0xFFFFFFFFu32,
            }))
            .send()
            .await;

        match update_res {
            Ok(r) if r.status().is_success() => {
                info!("Granted full Apollo client permissions to '{}' ({})", name, uuid);
            }
            Ok(r) => {
                warn!("Apollo /api/clients/update returned HTTP {} for '{}'", r.status(), name);
            }
            Err(e) => {
                warn!("Apollo /api/clients/update failed for '{}': {}", name, e);
            }
        }
    }
}
