use crate::{Ctx, shell};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;

const FIELD: &str = "socialIdentity";
const PREFIX: &str = "dpapi:v1:";
const SECRET_PREFIX: &str = "dpapi:";

fn valid(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(windows)]
fn protect(mut bytes: Vec<u8>, encrypt: bool) -> Option<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };

    if bytes.is_empty() {
        return None;
    }
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into().ok()?,
        pbData: bytes.as_mut_ptr(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    // The input buffer lives through the call. DPAPI owns the returned allocation until LocalFree.
    unsafe {
        let flags = CRYPTPROTECT_UI_FORBIDDEN;
        let ok = if encrypt {
            CryptProtectData(&input, null(), null(), null(), null(), flags, &mut out)
        } else {
            CryptUnprotectData(&input, null_mut(), null(), null(), null(), flags, &mut out)
        };
        if ok == 0 || out.pbData.is_null() {
            return None;
        }
        let result = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        Some(result)
    }
}

#[cfg(not(windows))]
fn protect(_: Vec<u8>, _: bool) -> Option<Vec<u8>> {
    None
}

/// Encrypts an arbitrary secret string with Windows DPAPI and returns a `"dpapi:<base64>"` token.
pub fn seal_str(secret: &str) -> Option<String> {
    if secret.is_empty() {
        return Some(String::new());
    }
    if secret.starts_with(SECRET_PREFIX) && open_str(secret).is_some() {
        return Some(secret.to_string());
    }
    let blob = protect(secret.as_bytes().to_vec(), true)?;
    Some(format!("{SECRET_PREFIX}{}", STANDARD.encode(blob)))
}

/// Decrypts a `"dpapi:..."` secret string, or transparently returns legacy plaintext values
/// not yet prefixed with `"dpapi:"` so they can be upgraded on next save.
pub fn open_str(value: &str) -> Option<String> {
    if value.is_empty() {
        return Some(String::new());
    }
    if let Some(b64) = value
        .strip_prefix(PREFIX)
        .or_else(|| value.strip_prefix(SECRET_PREFIX))
    {
        let blob = STANDARD.decode(b64).ok()?;
        String::from_utf8(protect(blob, false)?).ok()
    } else {
        Some(value.to_string())
    }
}

fn encode(key: &str) -> Option<String> {
    if !valid(key) {
        return None;
    }
    let blob = protect(key.as_bytes().to_vec(), true)?;
    Some(format!("{PREFIX}{}", STANDARD.encode(blob)))
}

fn decode(value: &str) -> Option<String> {
    let blob = STANDARD.decode(value.strip_prefix(PREFIX)?).ok()?;
    let key = String::from_utf8(protect(blob, false)?).ok()?;
    valid(&key).then_some(key)
}

pub fn save(ctx: &Ctx, key: Value) -> bool {
    let stored = match key {
        Value::Null => Value::Null,
        Value::String(s) => match encode(&s) {
            Some(value) => Value::String(value),
            None => return false,
        },
        _ => return false,
    };
    shell::set(ctx, FIELD, stored.clone());
    shell::load_settings(&ctx.data_dir)
        .get(FIELD)
        .unwrap_or(&Value::Null)
        == &stored
}

pub fn read(ctx: &Ctx) -> Value {
    let value = shell::get(ctx, FIELD);
    let Some(s) = value.as_str() else {
        return Value::Null;
    };
    if valid(s) {
        // Migrate the local preview's plaintext key on first access.
        if save(ctx, value.clone()) {
            return value;
        }
    } else if let Some(key) = decode(s) {
        return Value::String(key);
    }
    Value::Bool(false)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn private_identity_round_trip() {
        let key = "ab".repeat(32);
        let sealed = encode(&key).unwrap();
        assert!(!sealed.contains(&key));
        assert_eq!(decode(&sealed), Some(key));
        assert!(decode(&sealed[..sealed.len() - 8]).is_none());
        assert!(encode("short").is_none());
    }

    #[test]
    fn generic_secret_seal_and_legacy_plaintext_upgrade() {
        let raw = "socks5://alice:s3cr3t@127.0.0.1:1080";
        let sealed = seal_str(raw).unwrap();
        assert!(sealed.starts_with("dpapi:"));
        assert!(!sealed.contains("s3cr3t"));
        assert_eq!(open_str(&sealed).as_deref(), Some(raw));
        // Idempotent when already sealed
        assert_eq!(seal_str(&sealed).as_deref(), Some(sealed.as_str()));
        // Legacy plaintext passes through transparently
        assert_eq!(open_str(raw).as_deref(), Some(raw));
        assert_eq!(open_str("").as_deref(), Some(""));
        assert!(open_str("dpapi:not-valid-base64!!!").is_none());
    }
}
