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

// Protect account and proxy credentials together at the settings file boundary.
pub fn protect_settings(data: &mut Value) -> std::io::Result<bool> {
    let mut changed = false;
    for path in [
        "/googleAuth/accessToken", "/googleAuth/refreshToken",
        "/gsyncAuth/accessToken", "/gsyncAuth/refreshToken",
        "/spotifyAuth/refreshToken", "/proxyUrl", "/googleClientSecret",
    ] {
        if let Some(value) = data.pointer_mut(path)
            && !value.is_null()
        {
            let raw = value.as_str().ok_or_else(|| std::io::Error::other("invalid account setting"))?;
            if raw.is_empty() || raw.starts_with(SECRET_PREFIX) {
                continue;
            }
            *value = Value::String(seal_str(raw).ok_or_else(|| std::io::Error::other("could not protect credentials"))?);
            changed = true;
        }
    }
    Ok(changed)
}

// The renderer needs these values during use, but the on-disk profile should not expose them.
const PRIVATE_FIELDS: &[&str] = &[
    "jeem_lastfm_sk", "jeem_lastfm_apikey", "jeem_lastfm_apisecret", "jeem_deepl_api_key",
    "jeem_proxy_list", "jeem_owner_profile_backup",
];

pub fn transform_profile(data: &mut Value, encrypt: bool) -> std::io::Result<()> {
    let Some(map) = data.as_object_mut() else {
        return Err(std::io::Error::other("invalid profile"));
    };
    for &field in PRIVATE_FIELDS {
        if let Some(value) = map.get_mut(field) {
            let Some(text) = value.as_str() else {
                return Err(std::io::Error::other("invalid private profile field"));
            };
            let result = if encrypt { seal_str(text) } else { open_str(text) };
            *value = Value::String(result.ok_or_else(|| std::io::Error::other("profile protection failed"))?);
        }
    }
    Ok(())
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
    shell::set(ctx, FIELD, stored)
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
    fn settings_protect_credentials_once_and_keep_public_fields() {
        let mut data = serde_json::json!({
            "googleAuth": {"accessToken":"sample-a", "refreshToken":"sample-b"},
            "gsyncAuth": {"accessToken":"sample-c", "refreshToken":"sample-d", "name":"user"},
            "spotifyAuth": {"clientId":"id", "refreshToken":"sample-e"},
            "proxyUrl":"sample-f", "googleClientSecret":"sample-g",
        });
        assert!(protect_settings(&mut data).unwrap());
        assert!(!data.to_string().contains("sample-"));
        assert!(!protect_settings(&mut data).unwrap());
        assert_eq!(data["gsyncAuth"]["name"], "user");
        assert_eq!(data["spotifyAuth"]["clientId"], "id");
        assert_eq!(open_str(data["googleAuth"]["refreshToken"].as_str().unwrap()).as_deref(), Some("sample-b"));
        data["proxyUrl"] = serde_json::json!(["invalid"]);
        assert!(protect_settings(&mut data).is_err());
    }

    #[test]
    fn profile_protects_only_private_fields_and_fails_closed() {
        let mut data = serde_json::json!({"jeem_lastfm_sk": "test-session", "jeem_proxy_list": "test-proxy", "devsize_favorites": "[]"});
        let original = data.clone();
        transform_profile(&mut data, true).unwrap();
        assert!(!data.to_string().contains("test-session"));
        assert!(!data.to_string().contains("test-proxy"));
        assert_eq!(data["devsize_favorites"], "[]");
        transform_profile(&mut data, false).unwrap();
        assert_eq!(data, original);
        data["jeem_lastfm_sk"] = Value::String("dpapi:invalid".into());
        assert!(transform_profile(&mut data, false).is_err());
    }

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
