use aes::cipher::{generic_array::GenericArray, BlockDecrypt, BlockEncrypt, KeyInit};
use aes::Aes128;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::adaptive::QualityTier;

#[derive(Debug, Error)]
pub enum PairingError {
    #[error("invalid hex input: {0}")]
    InvalidHex(#[from] hex::FromHexError),
    #[error("ciphertext/plaintext must be a non-empty multiple of 16 bytes")]
    InvalidBlockLength,
    #[error("missing required XML tag: {0}")]
    MissingXmlTag(&'static str),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostServerInfo {
    pub hostname: String,
    pub unique_id: String,
    pub https_port: u16,
    pub external_port: u16,
    pub pair_status: String,
    pub state: String,
}

fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].to_string())
}

pub fn parse_server_info(xml: &str) -> Result<HostServerInfo, PairingError> {
    let hostname = extract_xml_tag(xml, "hostname").ok_or(PairingError::MissingXmlTag("hostname"))?;
    let unique_id =
        extract_xml_tag(xml, "uniqueid").ok_or(PairingError::MissingXmlTag("uniqueid"))?;
    let https_port = extract_xml_tag(xml, "HttpsPort")
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(47984);
    let external_port = extract_xml_tag(xml, "ExternalPort")
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(47989);
    let pair_status = extract_xml_tag(xml, "PairStatus").unwrap_or_else(|| "0".to_string());
    let state = extract_xml_tag(xml, "state").unwrap_or_default();

    Ok(HostServerInfo {
        hostname,
        unique_id,
        https_port,
        external_port,
        pair_status,
        state,
    })
}

/// GameStream / Sunshine key derivation: SHA-256(saltBytes || ascii(pin)), truncated to 16 bytes.
pub fn derive_pairing_aes_key(salt_hex: &str, pin: &str) -> Result<[u8; 16], PairingError> {
    let salt_bytes = hex::decode(salt_hex)?;
    let mut hasher = Sha256::new();
    hasher.update(&salt_bytes);
    hasher.update(pin.as_bytes());
    let digest = hasher.finalize();
    let mut key = [0u8; 16];
    key.copy_from_slice(&digest[..16]);
    Ok(key)
}

pub fn aes128_ecb_encrypt(key: &[u8; 16], plaintext: &[u8]) -> Result<Vec<u8>, PairingError> {
    if plaintext.is_empty() || plaintext.len() % 16 != 0 {
        return Err(PairingError::InvalidBlockLength);
    }
    let cipher = Aes128::new(GenericArray::from_slice(key));
    let mut out = plaintext.to_vec();
    for chunk in out.chunks_exact_mut(16) {
        cipher.encrypt_block(GenericArray::from_mut_slice(chunk));
    }
    Ok(out)
}

pub fn aes128_ecb_decrypt(key: &[u8; 16], ciphertext: &[u8]) -> Result<Vec<u8>, PairingError> {
    if ciphertext.is_empty() || ciphertext.len() % 16 != 0 {
        return Err(PairingError::InvalidBlockLength);
    }
    let cipher = Aes128::new(GenericArray::from_slice(key));
    let mut out = ciphertext.to_vec();
    for chunk in out.chunks_exact_mut(16) {
        cipher.decrypt_block(GenericArray::from_mut_slice(chunk));
    }
    Ok(out)
}

/// Builds Moonlight-Qt CLI arguments for borderless low-latency streaming.
pub fn build_moonlight_stream_args(
    host_ip: &str,
    app_name: &str,
    tier: &QualityTier,
    audio_on_host: bool,
) -> Vec<String> {
    let mut args = vec![
        "stream".to_string(),
        host_ip.to_string(),
        app_name.to_string(),
        "--display-mode".to_string(),
        "borderless".to_string(),
        "--resolution".to_string(),
        format!("{}x{}", tier.width, tier.height),
        "--fps".to_string(),
        tier.fps.to_string(),
        "--bitrate".to_string(),
        tier.bitrate_kbps.to_string(),
        "--capture-system-keys".to_string(),
        "fullscreen".to_string(),
    ];
    if audio_on_host {
        args.push("--audio-on-host".to_string());
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adaptive::QUALITY_TIERS;

    #[test]
    fn pairing_aes_ecb_roundtrip() {
        let salt_hex = "00112233445566778899aabbccddeeff";
        let key = derive_pairing_aes_key(salt_hex, "4829").unwrap();
        let challenge = [0x42u8; 16];
        let enc = aes128_ecb_encrypt(&key, &challenge).unwrap();
        let dec = aes128_ecb_decrypt(&key, &enc).unwrap();
        assert_eq!(dec, challenge);
    }

    #[test]
    fn parses_sunshine_serverinfo_xml() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<root status_code="200"><hostname>jiu</hostname><uniqueid>48C7B62C-0E7E-DA20-0F12-E5AEF6638119</uniqueid><HttpsPort>47984</HttpsPort><ExternalPort>47989</ExternalPort><PairStatus>0</PairStatus><state>SUNSHINE_SERVER_BUSY</state></root>"#;
        let info = parse_server_info(xml).unwrap();
        assert_eq!(info.hostname, "jiu");
        assert_eq!(info.https_port, 47984);
        assert_eq!(info.external_port, 47989);
        assert_eq!(info.pair_status, "0");
    }

    #[test]
    fn builds_moonlight_args_muting_host_audio_by_default() {
        let args = build_moonlight_stream_args(
            "10.144.0.10",
            "Desktop-Virtual",
            &QUALITY_TIERS[0].to_tier(),
            false,
        );
        assert!(args.contains(&"borderless".to_string()));
        assert!(!args.contains(&"--audio-on-host".to_string()));
    }
}
