use crate::alerts::EndpointSecret;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

const CRED_FILE_NAME: &str = "telemetry.cred";
const ALERT_SECRETS_FILE_NAME: &str = "alert_secrets.cred";
const BLUEPRINT_SECRETS_FILE_NAME: &str = "blueprint_secrets.cred";
const CITIZENLINK_TOKEN_FILE_NAME: &str = "citizenlink_token.cred";
// Kept unchanged for Windows DPAPI backwards compatibility with existing StarCitizenPresence credentials.
#[cfg(target_os = "windows")]
const DPAPI_ENTROPY: &[u8] = b"StarCitizenPresence.TelemetryPassphrase.v1";

pub fn credential_file_path() -> PathBuf {
    crate::config::appdata_dir()
        .map(|dir| dir.join(CRED_FILE_NAME))
        .unwrap_or_else(|| PathBuf::from(CRED_FILE_NAME))
}

fn legacy_credential_file_path() -> Option<PathBuf> {
    crate::config::legacy_appdata_dir().map(|dir| dir.join(CRED_FILE_NAME))
}

#[allow(dead_code)]
pub fn has_passphrase() -> bool {
    load_passphrase().is_some_and(|p| !p.trim().is_empty())
}

pub fn load_passphrase() -> Option<String> {
    let path = credential_file_path();
    let encrypted = fs::read(&path)
        .ok()
        .or_else(|| legacy_credential_file_path().and_then(|p| fs::read(p).ok()))?;
    if encrypted.is_empty() {
        return None;
    }
    let plain = unprotect_bytes(&encrypted).ok()?;
    let text = String::from_utf8(plain).ok()?;
    let trimmed = text.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

pub fn save_passphrase(passphrase: &str) -> Result<(), String> {
    let trimmed = passphrase.trim();
    if trimmed.is_empty() {
        return clear_passphrase();
    }

    let protected = protect_bytes(trimmed.as_bytes())?;
    let path = credential_file_path();
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Konnte Ordner für Zugangsdaten nicht erstellen: {e}"))?;
        }
    }
    fs::write(&path, protected)
        .map_err(|e| format!("Konnte verschlüsselte Passphrase nicht speichern: {e}"))
}

pub fn clear_passphrase() -> Result<(), String> {
    let path = credential_file_path();
    if path.exists() {
        fs::remove_file(&path)
            .map_err(|e| format!("Konnte gespeicherte Passphrase nicht entfernen: {e}"))?;
    }
    if let Some(legacy) = legacy_credential_file_path() {
        if legacy.exists() {
            let _ = fs::remove_file(legacy);
        }
    }
    Ok(())
}

pub fn alert_secrets_file_path() -> PathBuf {
    crate::config::appdata_dir()
        .map(|dir| dir.join(ALERT_SECRETS_FILE_NAME))
        .unwrap_or_else(|| PathBuf::from(ALERT_SECRETS_FILE_NAME))
}

fn legacy_alert_secrets_file_path() -> Option<PathBuf> {
    crate::config::legacy_appdata_dir().map(|dir| dir.join(ALERT_SECRETS_FILE_NAME))
}

pub fn load_alert_secrets() -> HashMap<String, EndpointSecret> {
    let path = alert_secrets_file_path();
    let Some(encrypted) = fs::read(&path)
        .ok()
        .or_else(|| legacy_alert_secrets_file_path().and_then(|p| fs::read(p).ok()))
    else {
        return HashMap::new();
    };
    if encrypted.is_empty() {
        return HashMap::new();
    }
    let Ok(plain) = unprotect_bytes(&encrypted) else {
        return HashMap::new();
    };
    serde_json::from_slice(&plain).unwrap_or_default()
}

pub fn save_alert_secrets(secrets: &HashMap<String, EndpointSecret>) -> Result<(), String> {
    let cleaned: HashMap<&String, &EndpointSecret> = secrets
        .iter()
        .filter(|(_, v)| !v.is_empty())
        .collect();
    let path = alert_secrets_file_path();
    if cleaned.is_empty() {
        if path.exists() {
            fs::remove_file(&path)
                .map_err(|e| format!("Konnte gespeicherte Notruf-Secrets nicht entfernen: {e}"))?;
        }
        if let Some(legacy) = legacy_alert_secrets_file_path() {
            if legacy.exists() {
                let _ = fs::remove_file(legacy);
            }
        }
        return Ok(());
    }
    let json = serde_json::to_vec(&cleaned)
        .map_err(|e| format!("Konnte Notruf-Secrets nicht serialisieren: {e}"))?;
    let protected = protect_bytes(&json)?;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Konnte Ordner für Zugangsdaten nicht erstellen: {e}"))?;
        }
    }
    fs::write(&path, protected)
        .map_err(|e| format!("Konnte verschlüsselte Notruf-Secrets nicht speichern: {e}"))
}

pub fn blueprint_secrets_file_path() -> PathBuf {
    crate::config::appdata_dir()
        .map(|dir| dir.join(BLUEPRINT_SECRETS_FILE_NAME))
        .unwrap_or_else(|| PathBuf::from(BLUEPRINT_SECRETS_FILE_NAME))
}

pub fn load_blueprint_secrets() -> HashMap<String, EndpointSecret> {
    let path = blueprint_secrets_file_path();
    let Ok(encrypted) = fs::read(&path) else {
        return HashMap::new();
    };
    if encrypted.is_empty() {
        return HashMap::new();
    }
    let Ok(plain) = unprotect_bytes(&encrypted) else {
        return HashMap::new();
    };
    serde_json::from_slice(&plain).unwrap_or_default()
}

pub fn save_blueprint_secrets(secrets: &HashMap<String, EndpointSecret>) -> Result<(), String> {
    let cleaned: HashMap<&String, &EndpointSecret> = secrets
        .iter()
        .filter(|(_, v)| !v.is_empty())
        .collect();
    let path = blueprint_secrets_file_path();
    if cleaned.is_empty() {
        if path.exists() {
            fs::remove_file(&path).map_err(|e| {
                format!("Konnte gespeicherte Blueprint-API-Secrets nicht entfernen: {e}")
            })?;
        }
        return Ok(());
    }
    let json = serde_json::to_vec(&cleaned)
        .map_err(|e| format!("Konnte Blueprint-API-Secrets nicht serialisieren: {e}"))?;
    let protected = protect_bytes(&json)?;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Konnte Ordner für Zugangsdaten nicht erstellen: {e}"))?;
        }
    }
    fs::write(&path, protected)
        .map_err(|e| format!("Konnte verschlüsselte Blueprint-API-Secrets nicht speichern: {e}"))
}

pub fn citizenlink_token_file_path() -> PathBuf {
    crate::config::appdata_dir()
        .map(|dir| dir.join(CITIZENLINK_TOKEN_FILE_NAME))
        .unwrap_or_else(|| PathBuf::from(CITIZENLINK_TOKEN_FILE_NAME))
}

#[allow(dead_code)]
pub fn has_client_token() -> bool {
    load_client_token().is_some_and(|t| !t.trim().is_empty())
}

pub fn load_client_token() -> Option<String> {
    let path = citizenlink_token_file_path();
    let encrypted = fs::read(&path).ok()?;
    if encrypted.is_empty() {
        return None;
    }
    let plain = unprotect_bytes(&encrypted).ok()?;
    let text = String::from_utf8(plain).ok()?;
    let trimmed = text.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

pub fn save_client_token(token: &str) -> Result<(), String> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return clear_client_token();
    }
    let protected = protect_bytes(trimmed.as_bytes())?;
    let path = citizenlink_token_file_path();
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Konnte Ordner für Zugangsdaten nicht erstellen: {e}"))?;
        }
    }
    fs::write(&path, protected)
        .map_err(|e| format!("Konnte verschlüsseltes Client-Token nicht speichern: {e}"))
}

pub fn clear_client_token() -> Result<(), String> {
    let path = citizenlink_token_file_path();
    if path.exists() {
        fs::remove_file(&path)
            .map_err(|e| format!("Konnte gespeichertes Client-Token nicht entfernen: {e}"))?;
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn protect_bytes(plain: &[u8]) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    use windows_sys::Win32::Foundation::LocalFree;

    let mut in_blob = CRYPT_INTEGER_BLOB {
        cbData: plain.len() as u32,
        pbData: plain.as_ptr() as *mut u8,
    };
    let mut entropy_blob = CRYPT_INTEGER_BLOB {
        cbData: DPAPI_ENTROPY.len() as u32,
        pbData: DPAPI_ENTROPY.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };

    let ok = unsafe {
        CryptProtectData(
            &mut in_blob,
            std::ptr::null(),
            &mut entropy_blob,
            std::ptr::null_mut(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 {
        return Err("Windows DPAPI-Verschlüsselung fehlgeschlagen.".to_string());
    }

    let result =
        unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec() };
    unsafe {
        LocalFree(out_blob.pbData as _);
    }
    Ok(result)
}

#[cfg(target_os = "windows")]
fn unprotect_bytes(cipher: &[u8]) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    use windows_sys::Win32::Foundation::LocalFree;

    let mut in_blob = CRYPT_INTEGER_BLOB {
        cbData: cipher.len() as u32,
        pbData: cipher.as_ptr() as *mut u8,
    };
    let mut entropy_blob = CRYPT_INTEGER_BLOB {
        cbData: DPAPI_ENTROPY.len() as u32,
        pbData: DPAPI_ENTROPY.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };

    let ok = unsafe {
        CryptUnprotectData(
            &mut in_blob,
            std::ptr::null_mut(),
            &mut entropy_blob,
            std::ptr::null_mut(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 {
        return Err("Windows DPAPI-Entschlüsselung fehlgeschlagen.".to_string());
    }

    let result =
        unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec() };
    unsafe {
        LocalFree(out_blob.pbData as _);
    }
    Ok(result)
}

#[cfg(not(target_os = "windows"))]
fn protect_bytes(plain: &[u8]) -> Result<Vec<u8>, String> {
    Ok(plain.to_vec())
}

#[cfg(not(target_os = "windows"))]
fn unprotect_bytes(cipher: &[u8]) -> Result<Vec<u8>, String> {
    Ok(cipher.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_roundtrip_preserves_passphrase() {
        let sample = b"Test-Passphrase-987654";
        let encrypted = protect_bytes(sample).expect("encrypt should succeed");
        #[cfg(target_os = "windows")]
        assert_ne!(encrypted.as_slice(), sample);
        let decrypted = unprotect_bytes(&encrypted).expect("decrypt should succeed");
        assert_eq!(decrypted.as_slice(), sample);
    }
}
