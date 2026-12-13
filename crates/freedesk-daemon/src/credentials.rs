use std::fs;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use freedesk_core::api::MeshCredentials;
use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{LocalFree, HLOCAL};
use windows_sys::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_LOCAL_MACHINE, CRYPTPROTECT_UI_FORBIDDEN,
    CRYPT_INTEGER_BLOB,
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredSession {
    pub email: String,
    pub user_id: String,
    pub device_id: String,
    pub device_name: String,
    pub refresh_token: String,
    pub mesh: MeshCredentials,
    pub allow_remote: bool,
    pub keep_awake: bool,
    pub prefer_virtual_display: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SunshineAuth {
    pub username: String,
    pub password: String,
}

pub fn default_session_path() -> PathBuf {
    let base = std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("FreeDesk").join("session.dpapi.bin")
}

pub fn default_sunshine_auth_path() -> PathBuf {
    let base = std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("FreeDesk").join("sunshine.dpapi.bin")
}

pub fn default_embedded_sunshine_auth_path() -> PathBuf {
    let base = std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("FreeDesk").join("embedded_sunshine.dpapi.bin")
}

pub fn dpapi_protect(plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: plaintext.len() as u32,
        pbData: plaintext.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };

    let ok = unsafe {
        CryptProtectData(
            &input,
            null(),
            null(),
            null(),
            null(),
            CRYPTPROTECT_UI_FORBIDDEN | CRYPTPROTECT_LOCAL_MACHINE,
            &mut output,
        )
    };
    if ok == 0 {
        return Err("CryptProtectData failed".to_string());
    }

    let protected =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec();
    unsafe {
        LocalFree(output.pbData as HLOCAL);
    }
    Ok(protected)
}

pub fn dpapi_unprotect(ciphertext: &[u8]) -> Result<Vec<u8>, String> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: ciphertext.len() as u32,
        pbData: ciphertext.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };

    let ok = unsafe {
        CryptUnprotectData(
            &input,
            null_mut(),
            null(),
            null(),
            null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 {
        return Err("CryptUnprotectData failed".to_string());
    }

    let plain =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec();
    unsafe {
        LocalFree(output.pbData as HLOCAL);
    }
    Ok(plain)
}

pub fn save_session(path: &Path, session: &StoredSession) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create_dir_all failed: {e}"))?;
    }
    let json = serde_json::to_vec(session).map_err(|e| format!("serialize failed: {e}"))?;
    let encrypted = dpapi_protect(&json)?;
    fs::write(path, encrypted).map_err(|e| format!("write session failed: {e}"))?;
    Ok(())
}

pub fn load_session(path: &Path) -> Result<Option<StoredSession>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let encrypted = fs::read(path).map_err(|e| format!("read session failed: {e}"))?;
    let plain = dpapi_unprotect(&encrypted)?;
    let session =
        serde_json::from_slice(&plain).map_err(|e| format!("parse session failed: {e}"))?;
    Ok(Some(session))
}

pub fn clear_session(path: &Path) -> Result<(), String> {
    if path.exists() {
        fs::remove_file(path).map_err(|e| format!("remove session failed: {e}"))?;
    }
    Ok(())
}

pub fn save_sunshine_auth(path: &Path, auth: &SunshineAuth) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create_dir_all failed: {e}"))?;
    }
    let json = serde_json::to_vec(auth).map_err(|e| format!("serialize sunshine auth: {e}"))?;
    let encrypted = dpapi_protect(&json)?;
    fs::write(path, encrypted).map_err(|e| format!("write sunshine auth: {e}"))?;
    Ok(())
}

pub fn load_sunshine_auth(path: &Path) -> Result<Option<SunshineAuth>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let encrypted = fs::read(path).map_err(|e| format!("read sunshine auth: {e}"))?;
    let plain = dpapi_unprotect(&encrypted)?;
    let auth =
        serde_json::from_slice(&plain).map_err(|e| format!("parse sunshine auth: {e}"))?;
    Ok(Some(auth))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_session_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("freedesk-dpapi-{}.bin", uuid::Uuid::new_v4()));
        let session = StoredSession {
            email: "test@example.com".to_string(),
            user_id: "user-123".to_string(),
            device_id: "dev-456".to_string(),
            device_name: "Study PC".to_string(),
            refresh_token: "fdrt_secret".to_string(),
            mesh: MeshCredentials {
                network_name: "freedesk-123".to_string(),
                network_secret: "secret-abc".to_string(),
            },
            allow_remote: true,
            keep_awake: true,
            prefer_virtual_display: false,
        };

        save_session(&tmp, &session).unwrap();
        let loaded = load_session(&tmp).unwrap().unwrap();
        assert_eq!(loaded, session);
        clear_session(&tmp).unwrap();
        assert!(load_session(&tmp).unwrap().is_none());
    }
}
