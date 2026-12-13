use std::time::Duration;

use freedesk_core::pairing::{parse_server_info, HostServerInfo};
use tracing::{info, warn};

use crate::credentials::SunshineAuth;

const SUNSHINE_HTTP_URL: &str = "http://127.0.0.1:47989";
const SUNSHINE_WEBUI_URL: &str = "https://127.0.0.1:47990";

fn build_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(4))
        .danger_accept_invalid_certs(true)
        .build()
        .map_err(|e| format!("sunshine http client build: {e}"))
}

pub async fn probe_local_sunshine() -> Result<HostServerInfo, String> {
    let client = build_client()?;
    let res = client
        .get(format!("{SUNSHINE_HTTP_URL}/serverinfo"))
        .send()
        .await
        .map_err(|e| format!("sunshine /serverinfo unreachable: {e}"))?;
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
    auth: &SunshineAuth,
    pin: &str,
    client_name: &str,
) -> Result<(), String> {
    let client = build_client()?;
    let res = client
        .post(format!("{SUNSHINE_WEBUI_URL}/api/pin"))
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

pub async fn close_active_app(auth: &SunshineAuth) -> Result<(), String> {
    let client = build_client()?;
    let res = client
        .post(format!("{SUNSHINE_WEBUI_URL}/api/apps/close"))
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
/// Vanilla Sunshine does not have `perm` on clients and will ignore or 404 this gracefully.
pub async fn grant_apollo_client_permissions(auth: &SunshineAuth, client_name: &str) {
    let Ok(client) = build_client() else {
        return;
    };

    let Ok(res) = client
        .get(format!("{SUNSHINE_WEBUI_URL}/api/clients/list"))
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

    // Match all entries with `client_name` that expose a `perm` field, or fall back to the latest entry with `perm`.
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
            .post(format!("{SUNSHINE_WEBUI_URL}/api/clients/update"))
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
