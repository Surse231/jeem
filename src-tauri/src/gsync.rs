// Account sync through the user's own Google Drive (hidden "appDataFolder", scope drive.appdata).
// Sign-in is the official OAuth flow in the system browser (PKCE + loopback redirect).
// The OAuth client (type "Desktop app") comes from, in order: environment variables, build-time
// variables JEEM_GOOGLE_CLIENT_ID / JEEM_GOOGLE_CLIENT_SECRET, or googleClientId / googleClientSecret in settings.json.
use std::collections::HashMap;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tauri_plugin_opener::OpenerExt;

use crate::google::{Pending, html_escape};
use crate::ytm::urlencode;
use crate::{Ctx, identity, shell};

const SCOPE: &str = "openid email profile https://www.googleapis.com/auth/drive.appdata";
const FILE_NAME: &str = "jeem-account.json";
const MISSING: &str = "Google sign-in is not configured in this build (no OAuth client).";

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn random_b64(n: usize) -> String {
    URL_SAFE_NO_PAD.encode(crate::random_bytes(n))
}

fn client(ctx: &Ctx) -> Option<(String, String)> {
    let pick = |env: &str, built: Option<&'static str>, key: &str| -> Option<String> {
        std::env::var(env)
            .ok()
            .or_else(|| built.map(String::from))
            .or_else(|| shell::get(ctx, key).as_str().map(String::from))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let id = pick(
        "JEEM_GOOGLE_CLIENT_ID",
        option_env!("JEEM_GOOGLE_CLIENT_ID"),
        "googleClientId",
    )?;
    let raw_secret = pick(
        "JEEM_GOOGLE_CLIENT_SECRET",
        option_env!("JEEM_GOOGLE_CLIENT_SECRET"),
        "googleClientSecret",
    )
    .unwrap_or_default();
    let secret = identity::open_str(&raw_secret).unwrap_or_default();
    Some((id, secret.trim().to_string()))
}

fn redirect(ctx: &Ctx) -> String {
    format!("http://127.0.0.1:{}/api/gsync-callback", ctx.port)
}

async fn token_request(ctx: &Ctx, mut form: Vec<(&str, String)>) -> Result<Value, String> {
    let (id, secret) = client(ctx).ok_or(MISSING)?;
    form.push(("client_id", id));
    if !secret.is_empty() {
        form.push(("client_secret", secret));
    }
    let r = ctx
        .client
        .post("https://oauth2.googleapis.com/token")
        .form(&form)
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status = r.status();
    let data: Value = r.json().await.unwrap_or(Value::Null);
    if status.is_success() && data.get("access_token").is_some() {
        Ok(data)
    } else {
        let d = data
            .get("error_description")
            .or_else(|| data.get("error"))
            .and_then(Value::as_str)
            .map(String::from)
            .unwrap_or_else(|| format!("HTTP {status}"));
        Err(format!("Google token request failed: {d}"))
    }
}

fn read_tokens(ctx: &Ctx) -> (Value, String, String, u64) {
    let auth = shell::get(ctx, "gsyncAuth");
    let raw_access = auth.get("accessToken").and_then(Value::as_str).unwrap_or("");
    let raw_refresh = auth.get("refreshToken").and_then(Value::as_str).unwrap_or("");
    let expires_at = auth.get("expiresAt").and_then(Value::as_u64).unwrap_or(0);
    let access = identity::open_str(raw_access).unwrap_or_default();
    let refresh = identity::open_str(raw_refresh).unwrap_or_default();

    (auth, access, refresh, expires_at)
}

async fn save_profile(ctx: &Ctx, access: &str) {
    let r = ctx
        .client
        .get("https://openidconnect.googleapis.com/v1/userinfo")
        .bearer_auth(access)
        .timeout(Duration::from_secs(15))
        .send()
        .await;
    if let Ok(resp) = r
        && let Ok(v) = resp.json::<Value>().await
    {
        let mut auth = shell::get(ctx, "gsyncAuth");
        if auth.is_object() {
            auth["email"] = v.get("email").cloned().unwrap_or(Value::Null);
            auth["name"] = v.get("name").cloned().unwrap_or(Value::Null);
            auth["picture"] = v.get("picture").cloned().unwrap_or(Value::Null);
            shell::set(ctx, "gsyncAuth", auth);
        }
    }
}

pub fn configured(ctx: &Ctx) -> bool {
    client(ctx).is_some()
}

pub async fn login(ctx: &Ctx) -> Value {
    let Some((client_id, _)) = client(ctx) else {
        return json!({ "success": false, "error": MISSING });
    };
    let verifier = random_b64(32);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let state = random_b64(32);
    *ctx.gsync.lock().unwrap() = Pending {
        verifier,
        state: state.clone(),
        done: None,
    };
    let url = format!(
        "https://accounts.google.com/o/oauth2/v2/auth?client_id={}&redirect_uri={}&response_type=code&scope={}&state={}&code_challenge={}&code_challenge_method=S256&access_type=offline&prompt={}",
        urlencode(&client_id),
        urlencode(&redirect(ctx)),
        urlencode(SCOPE),
        urlencode(&state),
        challenge,
        urlencode("select_account consent")
    );
    if ctx.app.opener().open_url(url, None::<&str>).is_err() {
        return json!({ "success": false, "error": "Could not open the browser" });
    }
    for _ in 0..360 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        if let Some(done) = ctx.gsync.lock().unwrap().done.clone() {
            return match done {
                Ok(()) => {
                    let mut st = status(ctx);
                    st["success"] = json!(true);
                    st
                }
                Err(e) => json!({ "success": false, "loggedIn": false, "error": e }),
            };
        }
    }
    json!({ "success": false, "error": "Google sign-in timed out. Complete the authorization in your browser and try again." })
}

pub async fn callback(ctx: &Ctx, q: &HashMap<String, String>) -> (u16, String) {
    let page = |m: &str| {
        format!(
            "<!doctype html><meta charset=\"utf-8\"><title>Jeem</title><body style=\"font-family:sans-serif;background:#111;color:#eee;display:flex;align-items:center;justify-content:center;height:100vh\"><p>{}</p></body>",
            html_escape(m)
        )
    };
    let verifier = {
        let mut p = ctx.gsync.lock().unwrap();
        let matched = !p.state.is_empty()
            && q.get("state")
                .is_some_and(|qs| crate::server::token_eq(qs, &p.state));
        if matched {
            p.state.clear();
            std::mem::take(&mut p.verifier)
        } else {
            String::new()
        }
    };
    if verifier.is_empty() {
        return (
            400,
            page("Authorization could not be verified. Return to Jeem and try again."),
        );
    }
    let finish = |r: Result<(), String>| ctx.gsync.lock().unwrap().done = Some(r);
    if let Some(err) = q.get("error") {
        finish(Err(if err == "access_denied" {
            "Google sign-in was cancelled".into()
        } else {
            format!("Google authorization failed: {err}")
        }));
        return (
            200,
            page("Google sign-in was cancelled. You can close this tab."),
        );
    }
    let Some(code) = q.get("code").filter(|c| !c.is_empty()) else {
        finish(Err("Google did not return an authorization code".into()));
        return (400, page("Google did not return an authorization code."));
    };
    let form = vec![
        ("code", code.clone()),
        ("code_verifier", verifier),
        ("grant_type", "authorization_code".to_string()),
        ("redirect_uri", redirect(ctx)),
    ];
    match token_request(ctx, form).await {
        Ok(data)
            if !data
                .get("scope")
                .and_then(Value::as_str)
                .unwrap_or("")
                .contains("auth/drive.appdata") =>
        {
            finish(Err(
                "Google did not grant access to Jeem's hidden Drive folder. Sign in again and tick the Google Drive permission."
                    .into(),
            ));
            (
                400,
                page("The Google Drive permission was not granted. Return to Jeem and try again, ticking the Drive checkbox."),
            )
        }
        Ok(data) if data.get("refresh_token").is_some() => {
            let access = data["access_token"].as_str().unwrap_or("").to_string();
            let _guard = ctx.oauth_refresh_lock.lock().await;
            if !crate::google::save_tokens(ctx, "gsyncAuth", &data, true) {
                finish(Err("Could not save Google sign-in on this device".into()));
                return (500, page("Sign-in could not be saved. Return to Jeem."));
            }
            save_profile(ctx, &access).await;
            finish(Ok(()));
            (
                200,
                page("Signed in. You can close this tab and return to Jeem."),
            )
        }
        Ok(_) => {
            finish(Err(
                "Google did not provide a refresh token. Remove Jeem from your Google account permissions and try again."
                    .into(),
            ));
            (400, page("Sign-in incomplete. Return to Jeem."))
        }
        Err(e) => {
            finish(Err(e));
            (400, page("Google sign-in failed. Return to Jeem for details."))
        }
    }
}

pub fn status(ctx: &Ctx) -> Value {
    let (a, _, refresh, _) = read_tokens(ctx);
    let logged = !refresh.is_empty();
    json!({
        "configured": configured(ctx),
        "loggedIn": logged,
        "email": if logged { a.get("email").cloned().unwrap_or(Value::Null) } else { Value::Null },
        "name": if logged { a.get("name").cloned().unwrap_or(Value::Null) } else { Value::Null },
        "picture": if logged { a.get("picture").cloned().unwrap_or(Value::Null) } else { Value::Null }
    })
}

pub async fn logout(ctx: &Ctx) -> Value {
    let refresh = {
        let _sync = ctx.gsync_lock.lock().await;
        let _guard = ctx.oauth_refresh_lock.lock().await;
        let (_, _, refresh, _) = read_tokens(ctx);
        if !shell::set(ctx, "gsyncAuth", Value::Null) {
            return json!({ "success": false, "error": "Could not sign out on this device" });
        }
        refresh
    };
    if !refresh.is_empty() && !ctx.client
        .post("https://oauth2.googleapis.com/revoke")
        .form(&[("token", refresh.as_str())])
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .is_ok_and(|response| response.status().is_success())
    {
        return json!({ "success": true, "warning": "Signed out locally, but Google did not confirm token revocation." });
    }
    json!({ "success": true })
}

async fn access_token(ctx: &Ctx) -> Result<String, String> {
    {
        let (_, access, refresh, expires) = read_tokens(ctx);
        if refresh.is_empty() {
            return Err("Not signed in to Google".into());
        }
        if !access.is_empty() && expires > now_ms() + 60_000 {
            return Ok(access);
        }
    }
    let _guard = ctx.oauth_refresh_lock.lock().await;
    let (_, access, refresh, expires) = read_tokens(ctx);
    if refresh.is_empty() {
        return Err("Not signed in to Google".into());
    }
    if !access.is_empty() && expires > now_ms() + 60_000 {
        return Ok(access);
    }
    let data = token_request(
        ctx,
        vec![
            ("grant_type", "refresh_token".to_string()),
            ("refresh_token", refresh),
        ],
    )
    .await
    .map_err(|e| {
        if e.contains("invalid_grant") {
            shell::set(ctx, "gsyncAuth", Value::Null);
            "Google access expired. Sign in again.".to_string()
        } else {
            e
        }
    })?;
    if !crate::google::save_tokens(ctx, "gsyncAuth", &data, false) {
        return Err("Could not save Google sign-in on this device".into());
    }
    Ok(data["access_token"].as_str().unwrap_or("").to_string())
}

struct Remote {
    id: String,
    modified: String,
}

async fn find_file(ctx: &Ctx, token: &str) -> Result<Option<Remote>, String> {
    let url = format!(
        "https://www.googleapis.com/drive/v3/files?spaces=appDataFolder&pageSize=1&orderBy={}&fields={}&q={}",
        urlencode("modifiedTime desc"),
        urlencode("files(id,modifiedTime)"),
        urlencode(&format!("name='{FILE_NAME}' and trashed=false"))
    );
    let r = ctx
        .client
        .get(url)
        .bearer_auth(token)
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !r.status().is_success() {
        return Err(format!(
            "Google Drive request failed (HTTP {})",
            r.status().as_u16()
        ));
    }
    let v: Value = r.json().await.map_err(|e| e.to_string())?;
    Ok(v.pointer("/files/0").map(|f| Remote {
        id: f
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        modified: f
            .get("modifiedTime")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    }))
}

/// Information about the cloud copy without downloading it.
pub async fn info(ctx: &Ctx) -> Value {
    let _sync_guard = ctx.gsync_lock.lock().await;
    let token = match access_token(ctx).await {
        Ok(t) => t,
        Err(e) => return json!({ "success": false, "error": e }),
    };
    match find_file(ctx, &token).await {
        Ok(Some(f)) => json!({ "success": true, "exists": true, "modifiedTime": f.modified }),
        Ok(None) => json!({ "success": true, "exists": false }),
        Err(e) => json!({ "success": false, "error": e }),
    }
}

pub async fn pull(ctx: &Ctx) -> Value {
    let _sync_guard = ctx.gsync_lock.lock().await;
    let token = match access_token(ctx).await {
        Ok(t) => t,
        Err(e) => return json!({ "success": false, "error": e }),
    };
    let remote = match find_file(ctx, &token).await {
        Ok(Some(f)) => f,
        Ok(None) => return json!({ "success": true, "exists": false }),
        Err(e) => return json!({ "success": false, "error": e }),
    };
    let url = format!(
        "https://www.googleapis.com/drive/v3/files/{}?alt=media",
        urlencode(&remote.id)
    );
    match ctx
        .client
        .get(url)
        .bearer_auth(&token)
        .timeout(Duration::from_secs(120))
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => {
            match crate::net::read_bytes_limited(r, 64 * 1024 * 1024).await {
                Ok(bytes) => {
                    let text = String::from_utf8_lossy(&bytes).into_owned();
                    json!({ "success": true, "exists": true, "data": text, "modifiedTime": remote.modified })
                }
                Err(e) => json!({ "success": false, "error": e }),
            }
        }
        Ok(r) => json!({
            "success": false,
            "error": format!("Google Drive download failed (HTTP {})", r.status().as_u16())
        }),
        Err(e) => json!({ "success": false, "error": e.to_string() }),
    }
}

fn matches_version(remote: Option<&Remote>, expected: Option<&str>) -> bool {
    match (remote, expected) {
        (None, Some("")) => true,
        (Some(file), Some(version)) => !version.is_empty() && file.modified == version,
        _ => false,
    }
}

pub async fn push(ctx: &Ctx, data: &str, expected: Option<&str>) -> Value {
    if data.trim().is_empty() || serde_json::from_str::<Value>(data).is_err() {
        return json!({ "success": false, "error": "Refusing to upload empty or invalid sync payload" });
    }
    let _sync_guard = ctx.gsync_lock.lock().await;
    let token = match access_token(ctx).await {
        Ok(t) => t,
        Err(e) => return json!({ "success": false, "error": e }),
    };
    let remote = match find_file(ctx, &token).await {
        Ok(r) => r,
        Err(e) => return json!({ "success": false, "error": e }),
    };
    if !matches_version(remote.as_ref(), expected) {
        return json!({ "success": false, "conflict": true, "error": "The cloud copy changed. Sync again to review the changes." });
    }
    let resp = match remote {
        Some(f) => {
            let url = format!(
                "https://www.googleapis.com/upload/drive/v3/files/{}?uploadType=media&fields=modifiedTime",
                urlencode(&f.id)
            );
            ctx.client
                .patch(url)
                .bearer_auth(&token)
                .header("Content-Type", "application/json")
                .body(data.to_string())
                .timeout(Duration::from_secs(120))
                .send()
                .await
        }
        None => {
            let boundary = format!("jeem{}", random_b64(12));
            let meta = json!({
                "name": FILE_NAME,
                "parents": ["appDataFolder"],
                "mimeType": "application/json"
            })
            .to_string();
            let body = format!(
                "--{b}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{meta}\r\n--{b}\r\nContent-Type: application/json\r\n\r\n{data}\r\n--{b}--",
                b = boundary
            );
            ctx.client
                .post("https://www.googleapis.com/upload/drive/v3/files?uploadType=multipart&fields=modifiedTime")
                .bearer_auth(&token)
                .header("Content-Type", format!("multipart/related; boundary={boundary}"))
                .body(body)
                .timeout(Duration::from_secs(120))
                .send()
                .await
        }
    };
    match resp {
        Ok(r) if r.status().is_success() => {
            let v: Value = r.json().await.unwrap_or(Value::Null);
            json!({
                "success": true,
                "modifiedTime": v.get("modifiedTime").cloned().unwrap_or(Value::Null)
            })
        }
        Ok(r) => json!({
            "success": false,
            "error": format!("Google Drive upload failed (HTTP {})", r.status().as_u16())
        }),
        Err(e) => json!({ "success": false, "error": e.to_string() }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uploads_require_the_version_the_user_reviewed_or_an_empty_cloud() {
        let file = Remote { id: "file".into(), modified: "new".into() };
        assert!(matches_version(Some(&file), Some("new")));
        assert!(matches_version(None, Some("")));
        assert!(!matches_version(Some(&file), Some("old")));
        assert!(!matches_version(Some(&file), Some("")));
        assert!(!matches_version(Some(&file), None));
        assert!(!matches_version(None, None));
        assert!(!matches_version(None, Some("old")));
    }
}
