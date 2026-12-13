use std::time::Duration;

use freedesk_core::pairing::{parse_server_info, HostServerInfo};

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
