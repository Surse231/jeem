// Last.fm scrobbling. Uses the user's own API key and secret (nothing is bundled).
use std::collections::BTreeMap;
use std::time::Duration;

use serde_json::{Value, json};

use crate::Ctx;
use crate::ytm::urlencode;

const MISSING_KEY: &str =
    "Add your own Last.fm API key and secret in the settings (create them at last.fm/api/account/create)";

fn filter_and_sign(params: &mut BTreeMap<String, String>, secret: &str) -> String {
    params.retain(|_, v| !v.trim().is_empty());
    sign(params, secret)
}

fn sign(params: &BTreeMap<String, String>, secret: &str) -> String {
    let mut s = String::new();
    for (k, v) in params {
        if k != "format" && k != "callback" && !v.trim().is_empty() {
            s.push_str(k);
            s.push_str(v);
        }
    }
    s.push_str(secret);
    format!("{:x}", md5::compute(s.as_bytes()))
}

async fn call(ctx: &Ctx, mut params: BTreeMap<String, String>, secret: &str, post: bool) -> Value {
    let sig = filter_and_sign(&mut params, secret);
    params.insert("api_sig".into(), sig);
    params.insert("format".into(), "json".into());
    let url = "https://ws.audioscrobbler.com/2.0/";
    let req = if post {
        ctx.client.post(url).form(&params)
    } else {
        ctx.client.get(url).query(&params)
    };
    match req
        .header("User-Agent", "Jeem")
        .timeout(Duration::from_secs(10))
        .send()
        .await
    {
        Ok(r) => r
            .json::<Value>()
            .await
            .unwrap_or_else(|_| json!({ "error": 1, "message": "Invalid Last.fm response" })),
        Err(e) => json!({ "error": 1, "message": e.to_string() }),
    }
}

fn p(pairs: &[(&str, String)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

fn text(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

fn parse_unix_secs(v: Option<&Value>) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let parsed = v.and_then(|val| {
        val.as_u64()
            .or_else(|| val.as_f64().filter(|f| f.is_finite() && *f > 0.0).map(|f| f as u64))
            .or_else(|| val.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
    });
    match parsed.filter(|&ts| ts > 0) {
        Some(ts) if ts > 10_000_000_000 => (ts / 1000).to_string(),
        Some(ts) => ts.to_string(),
        None => now.to_string(),
    }
}

pub async fn route(ctx: &Ctx, path: &str, body: &Value) -> Value {
    let key = text(body, "apiKey").trim().to_string();
    let secret = text(body, "apiSecret").trim().to_string();
    if key.is_empty() || secret.is_empty() {
        return json!({ "success": false, "error": MISSING_KEY });
    }
    let session_from = |r: &Value| {
        let sk = r
            .pointer("/session/key")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        json!({
            "success": !sk.is_empty(),
            "sessionKey": sk,
            "username": r.pointer("/session/name").and_then(Value::as_str).unwrap_or(""),
            "error": r.get("message").and_then(Value::as_str).unwrap_or("")
        })
    };
    match path {
        "/api/lastfm/token" => {
            let r = call(
                ctx,
                p(&[("method", "auth.getToken".into()), ("api_key", key.clone())]),
                &secret,
                false,
            )
            .await;
            let token = r
                .get("token")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            json!({
                "success": !token.is_empty(),
                "token": token,
                "authUrl": if token.is_empty() {
                    String::new()
                } else {
                    format!(
                        "https://www.last.fm/api/auth/?api_key={}&token={}",
                        urlencode(&key),
                        urlencode(&token)
                    )
                },
                "error": r.get("message").and_then(Value::as_str).unwrap_or("")
            })
        }
        "/api/lastfm/session" => {
            let token = text(body, "token").trim().to_string();
            if token.is_empty() {
                return json!({ "success": false, "error": "Missing Last.fm auth token" });
            }
            let r = call(
                ctx,
                p(&[
                    ("method", "auth.getSession".into()),
                    ("api_key", key),
                    ("token", token),
                ]),
                &secret,
                false,
            )
            .await;
            session_from(&r)
        }
        "/api/lastfm/mobile-session" => {
            let username = text(body, "username").trim().to_string();
            let password = text(body, "password");
            if username.is_empty() || password.is_empty() {
                return json!({ "success": false, "error": "Missing Last.fm username or password" });
            }
            let params = p(&[
                ("method", "auth.getMobileSession".into()),
                ("api_key", key),
                ("username", username),
                ("password", password),
            ]);
            session_from(&call(ctx, params, &secret, true).await)
        }
        "/api/lastfm/now-playing" | "/api/lastfm/scrobble" => {
            let sk = text(body, "sk").trim().to_string();
            let artist = text(body, "artist").trim().to_string();
            let track = text(body, "track").trim().to_string();
            if sk.is_empty() || artist.is_empty() || track.is_empty() {
                return json!({ "success": false, "error": "Missing sk/artist/track" });
            }
            let album = text(body, "album").trim().to_string();
            let dur = body
                .get("duration")
                .and_then(Value::as_f64)
                .filter(|d| d.is_finite() && *d > 0.0)
                .map(|d| (d.round() as u64).to_string());
            let is_now_playing = path.ends_with("now-playing");
            let params = if is_now_playing {
                let mut m = p(&[
                    ("method", "track.updateNowPlaying".into()),
                    ("api_key", key),
                    ("sk", sk),
                    ("artist", artist),
                    ("track", track),
                ]);
                if !album.is_empty() {
                    m.insert("album".into(), album);
                }
                if let Some(d) = dur {
                    m.insert("duration".into(), d);
                }
                m
            } else {
                let ts = parse_unix_secs(body.get("timestamp"));
                let mut m = p(&[
                    ("method", "track.scrobble".into()),
                    ("api_key", key),
                    ("sk", sk),
                    ("artist[0]", artist),
                    ("track[0]", track),
                    ("timestamp[0]", ts),
                ]);
                if !album.is_empty() {
                    m.insert("album[0]".into(), album);
                }
                if let Some(d) = dur {
                    m.insert("duration[0]".into(), d);
                }
                m
            };
            let r = call(ctx, params, &secret, true).await;
            let ignored = r
                .pointer("/scrobbles/@attr/ignored")
                .and_then(|v| {
                    v.as_u64()
                        .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
                })
                .unwrap_or(0);
            let has_err = r.get("error").is_some() || (!is_now_playing && ignored > 0);
            let err_msg = r
                .get("message")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(if !is_now_playing && ignored > 0 {
                    "Last.fm ignored scrobble"
                } else {
                    ""
                });
            json!({ "success": !has_err, "data": r, "error": err_msg })
        }
        _ => json!({ "success": false, "error": "unknown route" }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_and_sign_drops_empty_optional_params() {
        let mut with_empty = p(&[
            ("api_key", "k123".into()),
            ("artist", "Muse".into()),
            ("album", "   ".into()),
            ("duration", "".into()),
            ("method", "track.updateNowPlaying".into()),
            ("sk", "s456".into()),
            ("track", "Starlight".into()),
        ]);
        let sig_filtered = filter_and_sign(&mut with_empty, "sec789");
        assert!(!with_empty.contains_key("album"));
        assert!(!with_empty.contains_key("duration"));

        let clean = p(&[
            ("api_key", "k123".into()),
            ("artist", "Muse".into()),
            ("method", "track.updateNowPlaying".into()),
            ("sk", "s456".into()),
            ("track", "Starlight".into()),
        ]);
        assert_eq!(sig_filtered, sign(&clean, "sec789"));
    }
}
