use std::env;
use std::fs;
use std::path::PathBuf;

const CRED_FILE_NAME: &str = "telemetry.cred";
#[cfg(target_os = "windows")]
const DPAPI_ENTROPY: &[u8] = b"StarCitizenPresence.TelemetryPassphrase.v1";

pub fn credential_file_path() -> PathBuf {
    if let Ok(appdata) = env::var("APPDATA") {
        if !appdata.trim().is_empty() {
            return PathBuf::from(appdata)
                .join("StarCitizenPresence")
                .join(CRED_FILE_NAME);
        }
    }
    PathBuf::from(CRED_FILE_NAME)
}

#[allow(dead_code)]
pub fn has_passphrase() -> bool {
    load_passphrase().is_some_and(|p| !p.trim().is_empty())
}

pub fn load_passphrase() -> Option<String> {
    let path = credential_file_path();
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
