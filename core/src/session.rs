//! Temporary assistance roles and state shared by the desktop and mobile clients.
//! The network adapter owns joining/leaving the mesh. Keep tokens in memory only.
use crate::api::{TempPairingCreateResponse, TempPairingJoinResponse, TempPairingStatusResponse};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PairingRole {
    Host,
    Controller,
}

impl PairingRole {
    /// These two addresses are reserved within each isolated temporary network.
    pub fn ipv4_cidr(self) -> &'static str {
        match self {
            Self::Host => "10.144.252.1/16",
            Self::Controller => "10.144.252.2/16",
        }
    }
}

#[derive(Clone, Serialize)]
pub struct ActiveTempPairing {
    pub code: String,
    pub role: PairingRole,
    pub session_token: String,
    pub mesh_network_name: String,
    pub mesh_network_secret: String,
    pub peer_name: Option<String>,
    pub expires_at: i64,
}

impl From<&TempPairingCreateResponse> for ActiveTempPairing {
    fn from(response: &TempPairingCreateResponse) -> Self {
        Self {
            code: response.code.clone(),
            role: PairingRole::Host,
            session_token: response.host_token.clone(),
            mesh_network_name: response.mesh.network_name.clone(),
            mesh_network_secret: response.mesh.network_secret.clone(),
            peer_name: None,
            expires_at: response.expires_at,
        }
    }
}

impl From<&TempPairingJoinResponse> for ActiveTempPairing {
    fn from(response: &TempPairingJoinResponse) -> Self {
        Self {
            code: response.code.clone(),
            role: PairingRole::Controller,
            session_token: response.controller_token.clone(),
            mesh_network_name: response.mesh.network_name.clone(),
            mesh_network_secret: response.mesh.network_secret.clone(),
            peer_name: Some(response.host.host_name.clone()),
            expires_at: response.expires_at,
        }
    }
}

/// Returns true exactly once when the caller must disconnect and restore the account mesh.
/// Ignore a delayed poll from an older pairing.
pub fn apply_pairing_status(
    active: &mut Option<ActiveTempPairing>,
    status: &TempPairingStatusResponse,
) -> bool {
    let Some(current) = active.as_mut().filter(|p| p.code == status.code) else {
        return false;
    };
    if status.status == "destroyed" {
        *active = None;
        return true;
    }
    current.peer_name = match current.role {
        PairingRole::Host => status.controller_name.clone(),
        PairingRole::Controller => Some(status.host_name.clone()),
    };
    false
}
