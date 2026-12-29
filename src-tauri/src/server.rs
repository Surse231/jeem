// Local HTTP server: serves the Jeem interface, its /api routes and the /__ipc bridge (replaces Electron IPC).
use std::collections::HashMap;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::Response;
use axum::routing::any;
use serde_json::{Value, json};
use tauri::Manager;

use crate::{Ctx, addons, cache, discord, google, gsync, library, social, spotify, shell, catalog, download, extras, import, lastfm, local, tools, ytm};

const CHUNK: u64 = 2 * 1_048_576;
const INDEX: &str = "/src/renderer/index.html";

pub async fn serve(ctx: Arc<Ctx>, listener: std::net::TcpListener) {
    let _ = listener.set_nonblocking(true);
    let Ok(listener) = tokio::net::TcpListener::from_std(listener) else { return };
    let app = Router::new().fallback(any(handle)).with_state(ctx);
    let _ = axum::serve(listener, app).await;
}

fn json_response(status: u16, v: Value) -> Response {
    Response::builder()
        .status(StatusCode::from_u16(status).unwrap_or(StatusCode::OK))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(v.to_string()))
        .unwrap()
}

fn ok(v: Value) -> Response {
    json_response(200, v)
}

fn reply((status, v): (u16, Value)) -> Response {
    json_response(status, v)
}

fn fail(status: u16, msg: &str) -> Response {
    json_response(status, json!({ "success": false, "error": msg }))
}

pub fn token_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn is_oauth_callback(path: &str) -> bool {
    matches!(path, "/api/google-callback" | "/api/gsync-callback" | "/api/spotify-callback")
}

fn is_media_get_route(path: &str) -> bool {
    matches!(
        path,
        "/api/audio-proxy" | "/api/image-proxy" | "/api/local-track" | "/api/library-file"
    )
}

fn requires_post(path: &str) -> bool {
    matches!(
        path,
        "/api/clear-offline-library"
            | "/api/offline-delete"
            | "/api/spotify-logout"
            | "/api/podcast-download"
            | "/api/tools/install"
            | "/api/tools-install"
            | "/api/library-add"
            | "/api/library-update"
            | "/api/library-remove"
            | "/api/save-custom-lyrics"
            | "/api/save-default-settings"
            | "/api/proxy-config"
            | "/api/proxy-test"
            | "/api/encode"
            | "/api/ai-test"
            | "/api/vibe"
            | "/api/translate"
            | "/api/i18n-batch"
    )
}

fn valid_host(ctx: &Ctx, parts: &Parts) -> bool {
    let Some(host) = parts.headers.get(header::HOST).and_then(|h| h.to_str().ok()) else {
        return false;
    };
    let h = host.trim().to_ascii_lowercase();
    h == format!("127.0.0.1:{}", ctx.port) || h == format!("localhost:{}", ctx.port)
}

fn valid_origin_headers(port: u16, headers: &axum::http::HeaderMap) -> bool {
    let exp_ip = format!("http://127.0.0.1:{port}");
    let exp_lh = format!("http://localhost:{port}");
    if let Some(raw_origin) = headers.get(header::ORIGIN) {
        let Ok(origin) = raw_origin.to_str() else {
            return false;
        };
        let o = origin.trim();
        if !o.eq_ignore_ascii_case(&exp_ip) && !o.eq_ignore_ascii_case(&exp_lh) {
            return false;
        }
    }
    if let Some(raw_sfs) = headers.get("sec-fetch-site") {
        let Ok(sfs) = raw_sfs.to_str() else {
            return false;
        };
        let s = sfs.trim();
        if !s.eq_ignore_ascii_case("same-origin") && !s.eq_ignore_ascii_case("none") {
            return false;
        }
    }
    true
}

fn valid_origin(ctx: &Ctx, parts: &Parts) -> bool {
    valid_origin_headers(ctx.port, &parts.headers)
}

pub fn has_session_cookie(ctx: &Ctx, headers: &axum::http::HeaderMap) -> bool {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .any(|(k, v)| k.trim() == "jeem_session" && token_eq(v.trim(), &ctx.media_token))
}

pub fn has_header_token_map(ctx: &Ctx, headers: &axum::http::HeaderMap) -> bool {
    headers
        .get("x-jeem-token")
        .and_then(|h| h.to_str().ok())
        .is_some_and(|t| token_eq(t.trim(), &ctx.token))
}

fn has_header_token(ctx: &Ctx, parts: &Parts) -> bool {
    has_header_token_map(ctx, &parts.headers)
}

fn with_security_headers(mut resp: Response) -> Response {
    let h = resp.headers_mut();
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    resp
}

fn oauth_html_response(status: u16, html: String) -> Response {
    Response::builder()
        .status(StatusCode::from_u16(status).unwrap_or(StatusCode::OK))
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; style-src 'unsafe-inline'; sandbox",
        )
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(html))
        .unwrap()
}

fn parse_query(q: &str) -> HashMap<String, String> {
    reqwest::Url::parse(&format!("http://x/?{q}"))
        .map(|u| u.query_pairs().map(|(k, v)| (k.to_string(), v.to_string())).collect())
        .unwrap_or_default()
}

async fn handle(State(ctx): State<Arc<Ctx>>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    if !valid_host(&ctx, &parts) {
        return with_security_headers(fail(403, "forbidden host"));
    }
    let path = parts.uri.path().to_string();
    let oauth_cb = is_oauth_callback(&path);
    if !oauth_cb && !valid_origin(&ctx, &parts) {
        return with_security_headers(fail(403, "forbidden origin"));
    }
    if parts.method == Method::OPTIONS {
        return with_security_headers(Response::builder().status(204).body(Body::empty()).unwrap());
    }
    let query = parse_query(parts.uri.query().unwrap_or(""));
    let is_head = parts.method == Method::HEAD;
    let is_get_or_head = parts.method == Method::GET || is_head;

    let resp = if path == "/__focus" {
        if parts.method != Method::POST {
            return with_security_headers(fail(405, "method not allowed"));
        }
        shell::show_main(&ctx.app);
        ok(json!({ "ok": true, "app": "jeem" }))
    } else if path == "/__file" || path.starts_with("/__file/") {
        if !is_get_or_head {
            return with_security_headers(fail(405, "method not allowed"));
        }
        if !has_header_token(&ctx, &parts) && !has_session_cookie(&ctx, &parts.headers) {
            return with_security_headers(fail(403, "forbidden"));
        }
        local::serve_file(&ctx, &path, &query, &parts.headers, is_head).await
    } else if let Some(cmd) = path.strip_prefix("/__ipc/") {
        if parts.method != Method::POST || !has_header_token(&ctx, &parts) {
            return with_security_headers(fail(403, "forbidden"));
        }
        let max_ipc_body = if matches!(
            cmd,
            "storageSaveBatch"
                | "storageSaveSync"
                | "writeCacheFile"
                | "accountExport"
                | "savePlaylistsJson"
                | "gsyncPush"
        ) {
            64 * 1024 * 1024
        } else {
            4 * 1024 * 1024
        };
        let bytes = match axum::body::to_bytes(body, max_ipc_body).await {
            Ok(b) => b,
            Err(e) => {
                log_line(&ctx, &format!("request to {cmd} refused: {e}"));
                return with_security_headers(fail(413, "request too large"));
            }
        };
        ipc(&ctx, &parts, bytes, cmd).await
    } else if path.starts_with("/api/") {
        if oauth_cb {
            if parts.method != Method::GET {
                return with_security_headers(fail(405, "method not allowed"));
            }
            api(&ctx, &parts, &query, Bytes::new(), &path).await
        } else if is_media_get_route(&path) {
            if !is_get_or_head {
                return with_security_headers(fail(405, "method not allowed"));
            }
            if !has_header_token(&ctx, &parts) && !has_session_cookie(&ctx, &parts.headers) {
                return with_security_headers(fail(403, "forbidden"));
            }
            api(&ctx, &parts, &query, Bytes::new(), &path).await
        } else {
            if !has_header_token(&ctx, &parts) {
                return with_security_headers(fail(403, "forbidden"));
            }
            if requires_post(&path) && parts.method != Method::POST {
                return with_security_headers(fail(405, "method not allowed"));
            }
            let bytes = if is_get_or_head {
                Bytes::new()
            } else {
                let max_body = if path == "/api/encode" {
                    256 * 1024 * 1024
                } else {
                    4 * 1024 * 1024
                };
                match axum::body::to_bytes(body, max_body).await {
                    Ok(b) => b,
                    Err(e) => {
                        log_line(&ctx, &format!("api request to {path} refused: {e}"));
                        return with_security_headers(fail(413, "request too large"));
                    }
                }
            };
            api(&ctx, &parts, &query, bytes, &path).await
        }
    } else {
        if !is_get_or_head {
            return with_security_headers(fail(405, "method not allowed"));
        }
        static_file(&ctx, &path, &query, &parts.headers)
    };
    with_security_headers(resp)
}

fn static_file(
    ctx: &Ctx,
    path: &str,
    query: &HashMap<String, String>,
    headers: &axum::http::HeaderMap,
) -> Response {
    if path == "/" {
        let loc = match query.get("__jeem_boot") {
            Some(n) => format!("{INDEX}?__jeem_boot={}", ytm::urlencode(n)),
            None => INDEX.to_string(),
        };
        return Response::builder()
            .status(StatusCode::FOUND)
            .header(header::LOCATION, loc)
            .body(Body::empty())
            .unwrap();
    }
    let lookup = if path == "/favicon.ico" { "/assets/jeem.svg" } else { path };
    let resolver = ctx.app.asset_resolver();
    let asset = resolver
        .get(lookup.to_string())
        .or_else(|| resolver.get(lookup.trim_start_matches('/').to_string()));
    let Some(asset) = asset else {
        return Response::builder()
            .status(404)
            .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
            .body(Body::from("not found"))
            .unwrap();
    };
    let mut bytes = asset.bytes;
    let is_html = asset.mime_type.starts_with("text/html");
    if is_html {
        let authorized = has_session_cookie(ctx, headers)
            || (query
                .get("__jeem_boot")
                .is_some_and(|n| token_eq(n, &ctx.boot_nonce))
                && !ctx.boot_claimed.swap(true, std::sync::atomic::Ordering::SeqCst));
        if !authorized {
            return Response::builder()
                .status(StatusCode::FORBIDDEN)
                .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
                .header(header::CACHE_CONTROL, "no-store")
                .body(Body::from("403 Forbidden"))
                .unwrap();
        }
        let html = String::from_utf8_lossy(&bytes).to_string();
        let inject = format!(
            "<head><script>window.__JEEM__={{\"token\":\"{}\"}}</script><script src=\"/src/renderer/jeem-shim.js\"></script>",
            ctx.token
        );
        bytes = html.replacen("<head>", &inject, 1).into_bytes();
    }
    let mut builder = Response::builder()
        .header(header::CONTENT_TYPE, asset.mime_type)
        .header(header::CACHE_CONTROL, "no-cache");
    if is_html {
        let origin = format!("http://127.0.0.1:{}", ctx.port);
        let csp = format!(
            "default-src 'self' {origin} blob: data:; \
             script-src 'self' {origin} 'unsafe-inline' 'unsafe-eval' blob:; \
             style-src 'self' {origin} 'unsafe-inline' https://fonts.googleapis.com https://fonts.cdnfonts.com; \
             img-src 'self' {origin} https: data: blob:; \
             media-src 'self' {origin} https: blob: data:; \
             connect-src 'self' {origin} https:; \
             font-src 'self' {origin} https: data:; \
             worker-src 'self' blob:; \
             object-src 'none'; base-uri 'self'; frame-ancestors 'none'; form-action 'self'"
        );
        builder = builder
            .header(
                header::SET_COOKIE,
                format!(
                    "jeem_session={}; HttpOnly; SameSite=Strict; Path=/",
                    ctx.media_token
                ),
            )
            .header(header::CONTENT_SECURITY_POLICY, csp);
    }
    builder.body(Body::from(bytes)).unwrap()
}

async fn api(ctx: &Arc<Ctx>, parts: &Parts, q: &HashMap<String, String>, body: Bytes, path: &str) -> Response {
    let get = |k: &str| q.get(k).cloned().unwrap_or_default();
    let num = |k: &str, d: usize| q.get(k).and_then(|v| v.parse::<usize>().ok()).unwrap_or(d);
    match path {
        "/api/net-check" => ok(json!({ "online": crate::net::check_online(ctx).await })),
        "/api/video-meta" => ok(ytm::video_meta(ctx, &get("id")).await),
        "/api/tools/status" | "/api/tools-status" => ok(tools::status(ctx)),
        "/api/tools/install" | "/api/tools-install" => {
            let force_q = matches!(get("force").as_str(), "1" | "true");
            let force_body = serde_json::from_slice::<Value>(&body)
                .ok()
                .and_then(|v| v.get("force").and_then(Value::as_bool))
                .unwrap_or(false);
            let force = force_q || force_body;
            let started = tools::start_install(ctx.clone(), force);
            ok(json!({ "started": started, "force": force, "status": tools::status(ctx) }))
        }
        "/api/search" => {
            let platform = if get("platform").is_empty() { "ytmusic".to_string() } else { get("platform") };
            ok(ytm::search(ctx, &get("q"), &platform, num("limit", 12).max(1), num("offset", 0)).await)
        }
        "/api/trending" => {
            let refresh = matches!(get("refresh").as_str(), "1" | "true");
            let (chart, source, mut tracks) = ytm::live_chart(ctx, &get("region"), refresh).await;
            tracks.truncate(35);
            ok(json!({ "success": true, "tracks": tracks, "chart": chart, "source": source }))
        }
        "/api/hot" => {
            let limit = num("limit", 12).clamp(1, 25);
            let mut tracks = ytm::deezer_chart(ctx, 40).await;
            tracks.truncate(limit);
            ok(json!({ "success": true, "title": "Hot right now", "tracks": tracks }))
        }
        "/api/stream-info" => match ytm::stream_info(ctx, q).await {
            Ok(v) => ok(v),
            Err(e) => fail(500, &e),
        },
        "/api/audio-proxy" => audio_proxy(ctx, parts, &get("url")).await,
        "/api/image-proxy" => image_proxy(ctx, &get("url")).await,
        "/api/lyrics" => ok(ytm::lyrics(ctx, &get("title"), &get("artist"), &get("duration")).await),
        "/api/artist" => ok(json!({ "success": true, "artist": ytm::artist_info(ctx, &get("name")).await })),
        "/api/artist-tracks" => {
            let id = get("id").parse::<u64>().unwrap_or(0);
            ok(json!({ "success": true, "tracks": ytm::artist_all_tracks(ctx, id, &get("name")).await }))
        }
        "/api/new-releases" => {
            let names: Vec<String> = get("artists").split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
            let refresh = matches!(get("refresh").as_str(), "1" | "true");
            ok(json!({ "success": true, "releases": ytm::new_releases(ctx, &names, refresh).await }))
        }
        "/api/ai-test" => {
            let b: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            ok(crate::ai::test(ctx, &b).await)
        }
        "/api/vibe" => {
            let b: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let limit = b.get("limit").and_then(Value::as_u64).map(|n| n as usize).unwrap_or_else(|| num("limit", 12)).clamp(4, 40);
            ok(json!({ "success": true, "tracks": crate::vibe::recommend(ctx, &b, limit).await }))
        }
        "/api/download" => ok(download::download(ctx, q).await),
        "/api/encode" => ok(download::encode(ctx, q, body.to_vec()).await),
        "/api/playlist-import" => reply(import::playlist_import(ctx, &get("url")).await),
        "/api/spotify-import" => reply(import::spotify_import(ctx, &get("url")).await),
        "/api/apple-import" => reply(import::apple_import(ctx, &get("url")).await),
        "/api/yandex-import" => reply(import::yandex_import(ctx, &get("url")).await),
        "/api/vk-import" => {
            let b: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let field = |k: &str| b.get(k).and_then(Value::as_str).map(String::from).unwrap_or_else(|| get(k));
            reply(social::vk_import(ctx, &field("url"), &field("text"), &field("name")).await)
        }
        "/api/tiktok-import" => {
            let b: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let url = b.get("url").and_then(Value::as_str).map(String::from).unwrap_or_else(|| get("url"));
            reply(social::tiktok_import(ctx, &url).await)
        }
        "/api/track-analysis" => {
            if parts.method == Method::POST {
                let b: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                if let (Some(id), Some(a)) = (b.get("id").and_then(Value::as_str), b.get("analysis")) {
                    cache::analysis_set(ctx, id, a.clone());
                }
                ok(json!({ "success": true }))
            } else {
                ok(json!({ "success": true, "analysis": cache::analysis_get(ctx, &get("id")) }))
            }
        }
        "/api/gsync-callback" => {
            let (status, html) = gsync::callback(ctx, q).await;
            oauth_html_response(status, html)
        }
        "/api/google-callback" => {
            let (status, html) = google::callback(ctx, q).await;
            oauth_html_response(status, html)
        }
        p if p.starts_with("/api/lastfm/") => {
            let b: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            ok(lastfm::route(ctx, p, &b).await)
        }
        "/api/albums/search" => reply(catalog::album_search(ctx, &get("q")).await),
        "/api/playlists/search" => reply(catalog::playlist_search(ctx, &get("q")).await),
        "/api/albums/tracks" | "/api/album" | "/api/album-tracks" => {
            reply(catalog::album_tracks(ctx, &get("id"), &get("title"), &get("artist")).await)
        }
        "/api/track-credits" => ok(extras::credits(ctx, &get("artist"), &get("title")).await),
        "/api/lyrics-words" => ok(extras::words(ctx, &get("title"), &get("artist"), get("duration").parse::<f64>().unwrap_or(0.0)).await),
        "/api/save-custom-lyrics" => {
            let lyrics = serde_json::from_slice::<Value>(&body)
                .ok()
                .and_then(|v| v.get("lyrics").and_then(Value::as_str).map(String::from));
            match lyrics {
                Some(l) if l.len() > 512 * 1024 => fail(413, "Lyrics too large"),
                Some(l) => match crate::atomic_write(&ytm::custom_lyrics_path(ctx, &get("title"), &get("artist")), l.as_bytes()) {
                    Ok(()) => ok(json!({ "success": true })),
                    Err(e) => fail(500, &e.to_string()),
                },
                None => fail(400, "No lyrics provided"),
            }
        }
        "/api/devsize-memes" => {
            let list = ctx
                .app
                .asset_resolver()
                .get("/assets/devsize/index.json".to_string())
                .and_then(|a| serde_json::from_slice::<Vec<String>>(&a.bytes).ok())
                .unwrap_or_default();
            let files: Vec<String> = list.iter().map(|f| format!("/assets/devsize/{}", ytm::urlencode(f))).collect();
            ok(json!({ "success": true, "files": files }))
        }
        "/api/library" => ok(library::list(ctx)),
        "/api/library-add" => ok(library::add(ctx, &serde_json::from_slice(&body).unwrap_or(Value::Null))),
        "/api/library-update" => ok(library::update(ctx, &serde_json::from_slice(&body).unwrap_or(Value::Null))),
        "/api/library-remove" => ok(library::remove(ctx, &serde_json::from_slice(&body).unwrap_or(Value::Null), &get("id"))),
        "/api/library-file" => match library::file_path(ctx, &get("id")) {
            Some(path) => local::serve_trusted_file(path, &parts.headers, parts.method == Method::HEAD).await,
            None => fail(404, "not found"),
        },
        "/api/track-cover" => ok(extras::track_cover(ctx, &get("artist"), &get("title")).await),
        "/api/prefetch" => {
            let b: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let mut tracks = b.get("tracks").and_then(Value::as_array).cloned().unwrap_or_default();
            if tracks.is_empty() && (!get("url").is_empty() || !get("id").is_empty()) {
                tracks.push(json!({
                    "id": get("id"),
                    "url": get("url"),
                    "title": get("title"),
                    "artist": get("artist"),
                }));
            }
            if !tracks.is_empty() {
                tauri::async_runtime::spawn(ytm::prefetch(ctx.clone(), tracks));
            }
            ok(json!({ "success": true }))
        }
        "/api/offline-save" => ok(offline_save(ctx, q).await),
        "/api/top-moment" => {
            let query = format!("{} {}", get("artist"), get("title"));
            ok(ytm::top_moment(ctx, &get("id"), &get("url"), &query).await)
        }
        "/api/check-cache" => {
            let id = get("id");
            let downloading = crate::cache::is_caching(ctx, &id);
            match crate::cache::find(ctx, &id) {
                Some((key, _)) => ok(json!({
                    "cached": true,
                    "cleanId": key,
                    "streamUrl": format!("http://127.0.0.1:{}/api/local-track?id={}", ctx.port, ytm::urlencode(&key))
                })),
                None => ok(json!({ "cached": false, "streamUrl": null, "downloading": downloading })),
            }
        },
        "/api/local-track" => match crate::cache::find(ctx, &get("id")) {
            Some((_, path)) => local::serve_trusted_file(path, &parts.headers, parts.method == Method::HEAD).await,
            None => fail(404, "not cached"),
        },
        "/api/offline-library" => ok(crate::cache::library(ctx, get("podcasts") == "1")),
        "/api/podcast-search" => {
            if get("type") == "episodes" {
                ok(json!({ "success": true, "episodes": ytm::podcast_episode_search(ctx, &get("q")).await }))
            } else {
                ok(json!({ "success": true, "shows": ytm::podcast_shows(ctx, &get("q"), num("limit", 18).clamp(1, 40)).await }))
            }
        }
        "/api/podcast-show" => ok(ytm::podcast_show(ctx, &get("id"), num("limit", 60).clamp(1, 200)).await),
        "/api/podcast-download" => ok(podcast_download(ctx, q).await),
        "/api/podcast-status" => {
            let id = get("id");
            let key = crate::cache::key_for(&format!("https://www.youtube.com/watch?v={id}"));
            ok(json!({
                "downloaded": crate::cache::find(ctx, &key).is_some(),
                "downloading": crate::cache::is_caching(ctx, &key)
            }))
        }
        "/api/offline-delete" => ok(json!({ "success": crate::cache::delete(ctx, &get("id")) })),
        "/api/clear-offline-library" => ok(json!({ "success": crate::cache::clear(ctx, get("includeTikTok") == "1") })),
        "/api/state" => ok(json!({ "success": true })),
        "/api/default-settings" => {
            let defaults = std::fs::read_to_string(ctx.data_dir.join("default-settings.json"))
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .unwrap_or_else(|| json!({}));
            ok(json!({ "success": true, "defaults": defaults, "isOwnerEnv": false }))
        }
        "/api/save-default-settings" => {
            if let Ok(v) = serde_json::from_slice::<Value>(&body) {
                let defaults = v.get("defaults").cloned().unwrap_or_else(|| json!({}));
                let _ = crate::atomic_write(
                    &ctx.data_dir.join("default-settings.json"),
                    defaults.to_string().as_bytes(),
                );
            }
            ok(json!({ "success": true }))
        }
        "/api/audio-output-info" => ok(json!({})),
        "/api/proxy-config" => {
            let b: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let enabled = b.get("enabled").and_then(Value::as_bool).unwrap_or(false);
            let proxy_url = b.get("proxyUrl").and_then(Value::as_str).unwrap_or("");
            ok(crate::net::configure_proxy(ctx, enabled, proxy_url))
        }
        "/api/proxy-test" => {
            let b: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let proxy_url = b.get("proxyUrl").and_then(Value::as_str).unwrap_or("");
            ok(crate::net::test_proxy(proxy_url).await)
        }
        "/api/spotify-auth-start" => reply(spotify::auth_start(ctx, &get("clientId"))),
        "/api/spotify-callback" => {
            let (status, html) = spotify::callback(ctx, q).await;
            oauth_html_response(status, html)
        }
        "/api/spotify-status" => ok(spotify::status(ctx).await),
        "/api/spotify-logout" => {
            ok(json!({ "success": spotify::logout(ctx).await }))
        }
        "/api/spotify-library" => {
            let on = |k: &str| matches!(get(k).as_str(), "1" | "true");
            reply(spotify::library(ctx, on("likes"), on("playlists")).await)
        }
        "/api/translate" | "/api/i18n-batch" => {
            let b: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let lines: Vec<String> = b
                .get("texts")
                .or_else(|| b.get("lines"))
                .and_then(Value::as_array)
                .map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect())
                .unwrap_or_default();
            let to = b
                .get("target")
                .or_else(|| b.get("targetLang"))
                .or_else(|| b.get("to"))
                .and_then(Value::as_str)
                .unwrap_or("en")
                .to_string();
            ok(json!({ "success": true, "translations": extras::translate(ctx, lines, &to).await }))
        }
        _ => fail(404, "This feature is not available in Jeem yet"),
    }
}

// Saves a liked track for offline listening; the file is written in the background.
async fn offline_save(ctx: &Arc<Ctx>, q: &HashMap<String, String>) -> Value {
    if !shell::get(ctx, "offlineSave").as_bool().unwrap_or(true) {
        return json!({ "success": true, "disabled": true });
    }
    let get = |k: &str| q.get(k).cloned().unwrap_or_default();
    let id = get("id");
    if (!id.is_empty() && crate::cache::find(ctx, &id).is_some())
        || crate::cache::find_by_meta(ctx, &get("artist"), &get("title"), get("duration").parse().unwrap_or(0.0)).is_some()
    {
        return json!({ "success": true, "downloaded": true });
    }
    let query = format!("{} {}", get("artist"), get("title"));
    let (h_artist, h_title) = (get("artist"), get("title"));
    let hint = ytm::TrackHint { artist: &h_artist, title: &h_title, duration: get("duration").parse::<f64>().unwrap_or(0.0) };
    let url = match ytm::page_url_for_hint(ctx, &id, &get("url"), &query, Some(&hint)).await {
        Ok(u) => u,
        Err(e) => return json!({ "success": false, "error": e }),
    };
    let key = crate::cache::key_for(&url);
    if crate::cache::find(ctx, &key).is_some() {
        return json!({ "success": true, "downloaded": true });
    }
    if crate::cache::is_caching(ctx, &key) {
        return json!({ "success": true, "downloading": true, "cleanId": key });
    }
    let raw = match ytm::resolve_direct(ctx, &url).await {
        Ok(r) if !r.contains(".m3u8") => r,
        Ok(_) => return json!({ "success": false, "error": "this track cannot be saved" }),
        Err(e) => return json!({ "success": false, "error": e }),
    };
    let scheduled = crate::cache::store(
        ctx.clone(),
        key.clone(),
        raw,
        json!({
            "id": id, "title": get("title"), "artist": get("artist"),
            "duration": get("duration").parse::<f64>().unwrap_or(0.0), "thumbnail": get("thumbnail"),
            "platform": if get("platform").is_empty() { "youtube".to_string() } else { get("platform") }, "url": url
        }),
    );
    if !scheduled {
        return json!({ "success": false, "error": "Could not save the offline library index" });
    }
    json!({ "success": true, "downloading": true, "cleanId": key })
}

// Starts saving a podcast episode for offline listening; the file is written in the background.
async fn podcast_download(ctx: &Arc<Ctx>, q: &HashMap<String, String>) -> Value {
    let get = |k: &str| q.get(k).cloned().unwrap_or_default();
    let url = get("url");
    if !url.starts_with("https://www.youtube.com/watch?v=") {
        return json!({ "success": false, "error": "bad episode url" });
    }
    let key = crate::cache::key_for(&url);
    if crate::cache::find(ctx, &key).is_some() {
        return json!({ "success": true, "downloaded": true });
    }
    if crate::cache::is_caching(ctx, &key) {
        return json!({ "success": true, "downloading": true, "cleanId": key });
    }
    let raw = match ytm::resolve_direct(ctx, &url).await {
        Ok(r) if !r.contains(".m3u8") => r,
        Ok(_) => return json!({ "success": false, "error": "this episode cannot be downloaded" }),
        Err(e) => return json!({ "success": false, "error": e }),
    };
    let scheduled = crate::cache::store_limited(
        ctx.clone(),
        key.clone(),
        raw,
        json!({
            "id": get("id"), "title": get("title"), "artist": get("artist"), "album": get("album"),
            "duration": get("duration").parse::<f64>().unwrap_or(0.0), "thumbnail": get("thumbnail"),
            "platform": "youtube", "url": url, "podcast": true
        }),
        3 * 1024 * 1024 * 1024,
    );
    if !scheduled {
        return json!({ "success": false, "error": "Could not save the offline library index" });
    }
    json!({ "success": true, "downloading": true, "cleanId": key })
}

fn sanitize_audio_content_type(raw: Option<&str>) -> Result<&'static str, ()> {
    let Some(ct_raw) = raw else {
        return Ok("application/octet-stream");
    };
    let essence = ct_raw.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    if essence.is_empty() {
        return Ok("application/octet-stream");
    }
    if essence.starts_with("text/html")
        || essence == "application/xhtml+xml"
        || essence == "image/svg+xml"
        || essence.contains("javascript")
        || essence.contains("ecmascript")
        || essence == "text/xml"
        || essence == "application/xml"
    {
        return Err(());
    }
    let allowed = match essence.as_str() {
        "audio/mpeg" | "audio/mp3" => "audio/mpeg",
        "audio/mp4" | "audio/x-m4a" | "audio/m4a" => "audio/mp4",
        "audio/aac" | "audio/aacp" => "audio/aac",
        "audio/ogg" => "audio/ogg",
        "audio/opus" => "audio/opus",
        "audio/webm" => "audio/webm",
        "audio/flac" | "audio/x-flac" => "audio/flac",
        "audio/wav" | "audio/x-wav" | "audio/wave" => "audio/wav",
        "video/mp4" => "video/mp4",
        "video/webm" => "video/webm",
        "video/ogg" => "video/ogg",
        "video/mp2t" => "video/mp2t",
        "application/ogg" => "application/ogg",
        "application/vnd.apple.mpegurl" => "application/vnd.apple.mpegurl",
        "application/x-mpegurl" => "application/x-mpegurl",
        "application/octet-stream" | "binary/octet-stream" => "application/octet-stream",
        _ if essence.starts_with("audio/") || essence.starts_with("video/") => "application/octet-stream",
        _ => "application/octet-stream",
    };
    Ok(allowed)
}

fn detect_image_mime(b: &[u8]) -> Option<&'static str> {
    if b.len() < 16 {
        return None;
    }
    if b.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("image/png")
    } else if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if b.len() >= 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("image/webp")
    } else if b.len() >= 12
        && &b[4..8] == b"ftyp"
        && matches!(&b[8..12], b"avif" | b"avis" | b"heic" | b"mif1")
    {
        Some("image/avif")
    } else if b.starts_with(b"BM") {
        Some("image/bmp")
    } else if b.starts_with(&[0x00, 0x00, 0x01, 0x00]) {
        Some("image/x-icon")
    } else {
        None
    }
}

async fn audio_proxy(ctx: &Arc<Ctx>, parts: &Parts, target: &str) -> Response {
    // Range requests are capped so playback starts quickly and seeking stays cheap;
    // un-ranged fetches (track export, waveform/top-moment analysis) stream the full file.
    let mut range_hdr: Option<String> = None;
    if let Some(raw_range) = parts.headers.get(header::RANGE).and_then(|h| h.to_str().ok())
        && let Some(spec) = raw_range.trim().strip_prefix("bytes=")
        && !spec.contains(',')
        && let Some((s_str, e_str)) = spec.split_once('-')
    {
        let s_str = s_str.trim();
        let e_str = e_str.trim();
        if s_str.is_empty() {
            if let Ok(suffix) = e_str.parse::<u64>()
                && suffix > 0
            {
                range_hdr = Some(format!("bytes=-{}", suffix.min(CHUNK)));
            }
        } else if let Ok(start) = s_str.parse::<u64>() {
            let max_end = start.saturating_add(CHUNK - 1);
            let last = if e_str.is_empty() {
                max_end
            } else {
                match e_str.parse::<u64>() {
                    Ok(e) if e < start => return fail(416, "invalid range"),
                    Ok(e) => e.min(max_end),
                    Err(_) => max_end,
                }
            };
            range_hdr = Some(format!("bytes={start}-{last}"));
        }
    }
    let resp = match crate::net::send_public_get(ctx, target, range_hdr.as_deref(), std::time::Duration::from_secs(45)).await {
        Ok(r) => r,
        Err(e) if e.contains("not allowed") || e.contains("invalid") || e.contains("scheme") || e.contains("missing") => return fail(400, "bad url"),
        Err(_) => return fail(502, "upstream error"),
    };
    let status = resp.status().as_u16();
    if matches!(status, 401 | 403) {
        ctx.stream_cache.lock().unwrap().retain(|_, (_, u)| u != target);
    }
    let upstream_ct = resp.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok());
    let Ok(safe_ct) = sanitize_audio_content_type(upstream_ct) else {
        return fail(502, "invalid upstream media content-type");
    };
    let mut builder = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, safe_ct)
        .header(header::CONTENT_SECURITY_POLICY, "default-src 'none'; sandbox")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::CONTENT_DISPOSITION, "inline; filename=\"stream.bin\"");
    for name in ["content-length", "content-range", "accept-ranges"] {
        if let Some(v) = resp.headers().get(name) {
            builder = builder.header(name, v.clone());
        }
    }
    builder.body(Body::from_stream(resp.bytes_stream())).unwrap()
}

async fn image_proxy(ctx: &Arc<Ctx>, target: &str) -> Response {
    if crate::net::parse_http_url(target).is_err() {
        return Response::builder().status(400).body(Body::empty()).unwrap();
    }
    let dir = ctx.data_dir.join("thumbnails");
    let _ = std::fs::create_dir_all(&dir);
    let key = crate::sha256_hex16(target);
    let cache = dir.join(format!("proxy-{key}.img"));
    let mut bytes = std::fs::read(&cache).ok().filter(|b| detect_image_mime(b).is_some());
    if bytes.is_none() {
        match crate::net::send_public_get(ctx, target, None, std::time::Duration::from_secs(6)).await {
            Ok(r) => {
                if r.status().is_success()
                    && let Ok(b) = crate::net::read_bytes_limited(r, 15 * 1024 * 1024).await
                    && detect_image_mime(&b).is_some()
                {
                    let _ = crate::atomic_write(&cache, &b);
                    crate::cache::prune_thumbnails_if_needed(&dir, 200 * 1024 * 1024);
                    bytes = Some(b);
                }
            }
            Err(e) if e.contains("not allowed") || e.contains("invalid") || e.contains("scheme") || e.contains("missing") => {
                return Response::builder().status(400).body(Body::empty()).unwrap();
            }
            Err(_) => {}
        }
    }
    match bytes {
        Some(b) => {
            let mime = detect_image_mime(&b).unwrap_or("application/octet-stream");
            Response::builder()
                .header(header::CONTENT_TYPE, mime)
                .header(header::CONTENT_SECURITY_POLICY, "default-src 'none'; sandbox")
                .header(header::CACHE_CONTROL, "public, max-age=31536000")
                .body(Body::from(b))
                .unwrap()
        }
        None => Response::builder().status(404).body(Body::empty()).unwrap(),
    }
}

/// One line in `jeem.log` in the data folder (what "Open logs folder" shows), for things that must not fail silently.
pub fn log_line(ctx: &Ctx, msg: &str) {
    use std::io::Write;
    let clean: String = msg
        .chars()
        .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
        .collect();
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let path = ctx.data_dir.join("jeem.log");
    // keep the log small
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 512 * 1024) {
        let _ = std::fs::rename(&path, ctx.data_dir.join("jeem.log.1"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "[{secs}] {clean}");
    }
}

/* ---------- /__ipc: replacement for Electron's ipcRenderer ---------- */

// A delayed background save must never replace a newer save or a reloaded profile.
#[derive(Default)]
pub struct StorageState {
    generation: u64,
    revision: u64,
    read_only: bool,
}

impl StorageState {
    fn begin(&mut self, read_only: bool) -> u64 {
        self.generation += 1;
        self.revision = 0;
        self.read_only = read_only;
        self.generation
    }

    fn save(&mut self, generation: u64, revision: u64, write: impl FnOnce() -> std::io::Result<()>) -> std::io::Result<()> {
        if self.read_only || generation == 0 || generation != self.generation || revision <= self.revision {
            return Err(std::io::Error::other("stale or read-only storage session"));
        }
        // Even a failed synchronous write supersedes older in-flight snapshots.
        self.revision = revision;
        write()
    }
}

async fn ipc(ctx: &Arc<Ctx>, parts: &Parts, body: Bytes, cmd: &str) -> Response {
    if !has_header_token(ctx, parts) {
        return fail(403, "forbidden");
    }
    let mut payload: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let arg = |i: usize| payload.pointer(&format!("/args/{i}")).cloned().unwrap_or(Value::Null);
    let win = ctx.app.get_webview_window("main");
    let result: Value = match cmd {
        "getAppVersion" => json!(ctx.app.package_info().version.to_string()),
        "checkForUpdates" => crate::updater::check(ctx, true).await,
        "updateAction" => crate::updater::action(ctx, arg(0).as_str().unwrap_or("")),
        "installUpdateNow" => {
            let ctx2 = ctx.clone();
            tauri::async_runtime::spawn_blocking(move || crate::updater::install_now(&ctx2))
                .await
                .unwrap_or_else(|e| json!({ "ok": false, "error": e.to_string() }))
        }
        "getDataDir" => json!({ "dir": ctx.data_dir.to_string_lossy(), "defaultDir": ctx.data_dir.to_string_lossy(), "isCustom": ctx.is_custom_data_dir, "canChange": false }),
        "getDownloadDir" => {
            let def = crate::default_download_dir(ctx);
            let custom = shell::get(ctx, "downloadDir").as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from);
            json!({ "dir": custom.clone().unwrap_or_else(|| def.to_string_lossy().to_string()), "defaultDir": def.to_string_lossy(), "isCustom": custom.is_some() })
        }
        "setDownloadDir" => {
            let dir = arg(0).as_str().unwrap_or("").trim().to_string();
            let p = std::path::Path::new(&dir);
            let is_unc = dir.starts_with(r"\\") && !dir.starts_with(r"\\?\");
            if dir.is_empty() || !p.is_absolute() || is_unc || dir.starts_with(r"\\?\UNC\") || std::fs::create_dir_all(p).is_err() {
                json!({ "ok": false, "error": "That folder is not writable" })
            } else {
                let probe = p.join(format!(".jeem_write_test_{}", crate::random_token()));
                let writable = std::fs::File::create_new(&probe).is_ok_and(|mut file| {
                    let ok = std::io::Write::write_all(&mut file, b"ok").is_ok();
                    drop(file);
                    std::fs::remove_file(&probe).is_ok() && ok
                });
                if !writable {
                    json!({ "ok": false, "error": "That folder is not writable" })
                } else if !shell::set(ctx, "downloadDir", json!(dir)) {
                    json!({ "ok": false, "error": "Could not save download folder" })
                } else {
                    json!({ "ok": true, "dir": dir })
                }
            }
        }
        "resetDownloadDir" => {
            let saved = shell::set(ctx, "downloadDir", Value::Null);
            json!({ "ok": saved, "dir": crate::default_download_dir(ctx).to_string_lossy(), "reset": saved })
        }
        "setDataDir" => json!({ "ok": false, "error": "Changing the data folder is not supported in Jeem" }),
        "restartApp" => {
            ctx.app.restart();
        }
        "setTrayOnClose" => {
            let saved = shell::set(ctx, "trayOnClose", json!(arg(0).as_bool().unwrap_or(false)));
            json!({ "ok": saved, "saved": saved })
        }
        "setOfflineSave" => {
            let saved = shell::set(ctx, "offlineSave", json!(arg(0).as_bool().unwrap_or(true)));
            json!({ "ok": saved, "saved": saved })
        }
        "getMultiInstance" => json!(shell::get(ctx, "multiInstance").as_bool().unwrap_or(false)),
        "setMultiInstance" => {
            let saved = shell::set(ctx, "multiInstance", json!(arg(0).as_bool().unwrap_or(false)));
            json!({ "ok": saved, "saved": saved })
        }
        "getGlobalShortcuts" => json!(shell::get(ctx, "globalShortcuts").as_bool().unwrap_or(false)),
        "setGlobalShortcuts" => {
            let saved = shell::set(ctx, "globalShortcuts", json!(arg(0).as_bool().unwrap_or(false)));
            let failed = if saved { shell::sync_global_shortcuts(ctx) } else { Vec::new() };
            json!({ "ok": saved && failed.is_empty(), "saved": saved, "failed": failed })
        }
        "getGlobalShortcutBindings" => shell::get_global_shortcut_bindings(ctx),
        "setGlobalShortcutBindings" => shell::set_global_shortcut_bindings(ctx, arg(0)),
        "resetGlobalShortcutBindings" => shell::reset_global_shortcut_bindings(ctx),
        "setGlobalShortcutsSuspended" => {
            shell::set_global_shortcuts_suspended(ctx, arg(0).as_bool().unwrap_or(false));
            Value::Null
        }
        "setMediaKeys" => {
            let saved = shell::set(ctx, "mediaKeys", json!(arg(0).as_bool().unwrap_or(true)));
            if saved {
                shell::sync_media_keys(ctx);
            }
            json!({ "ok": saved, "saved": saved })
        }
        "mediaKeysActive" => {
            ctx.media_keys_active.store(true, std::sync::atomic::Ordering::Relaxed);
            shell::sync_media_keys(ctx);
            Value::Null
        }
        "toggleMiniWindow" => {
            let ctx2 = ctx.clone();
            json!(tauri::async_runtime::spawn_blocking(move || shell::toggle_mini(&ctx2)).await.unwrap_or(false))
        }
        "getMiniState" => shell::mini_state(ctx),
        "setMiniPinned" => json!(shell::set_mini_pinned(ctx, arg(0).as_bool().unwrap_or(false))),
        "setMiniOverlay" => {
            let ctx2 = ctx.clone();
            let on = arg(0).as_bool().unwrap_or(false);
            json!(tauri::async_runtime::spawn_blocking(move || shell::set_mini_overlay(&ctx2, on)).await.unwrap_or(false))
        }
        "setMiniOverlayConfig" => shell::set_mini_overlay_config(ctx, arg(0)),
        "setMiniLyrics" => json!(shell::set_mini_lyrics(ctx, arg(0).as_bool().unwrap_or(false))),
        "openLogsFolder" => {
            use tauri_plugin_opener::OpenerExt;
            let _ = ctx.app.opener().open_path(ctx.data_dir.to_string_lossy(), None::<&str>);
            Value::Null
        }
        "openToolsFolder" => {
            use tauri_plugin_opener::OpenerExt;
            let _ = std::fs::create_dir_all(&ctx.tools_dir);
            let _ = ctx.app.opener().open_path(ctx.tools_dir.to_string_lossy(), None::<&str>);
            Value::Null
        }
        "getDiagnostics" => json!(format!(
            "Jeem v{}\nPlatform: win32 ({})\nData folder: {}",
            ctx.app.package_info().version,
            std::env::consts::ARCH,
            if ctx.is_custom_data_dir { "custom" } else { "default" }
        )),
        "logError" => {
            let parts: Vec<String> = payload
                .get("args")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter(|v| !v.is_null())
                        .map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string()))
                        .filter(|s| !s.trim().is_empty() && s != "null")
                        .collect()
                })
                .unwrap_or_default();
            let msg = parts.join(" | ");
            if !msg.is_empty() {
                log_line(ctx, &format!("renderer: {}", msg.chars().take(1600).collect::<String>()));
            }
            Value::Null
        }
        "getGpuCompositing" => json!("enabled"),
        // The renderer's origin changes with the local port. Keep identity outside synced preferences.
        "socialIdentity" => crate::identity::read(ctx),
        "saveSocialIdentity" => json!(crate::identity::save(ctx, arg(0))),
        "storageInitSync" => {
            ctx.close_hook_ready.store(true, std::sync::atomic::Ordering::Release);
            let mut storage = ctx.storage_lock.lock().unwrap();
            let storage_path = ctx.data_dir.join("storage.json");
            let data = if storage_path.try_exists().is_ok_and(|exists| !exists) {
                json!({})
            } else {
                let mut raw_res = std::fs::read_to_string(&storage_path);
                for _ in 0..2 {
                    if raw_res.as_ref().is_ok_and(|s| !s.trim().is_empty()) {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(35));
                    raw_res = std::fs::read_to_string(&storage_path);
                }
                let backup_corrupt = |reason: &str| -> Value {
                    let secs = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_secs());
                    let bak = ctx.data_dir.join(format!("storage.json.corrupt-{secs}.bak"));
                    let copied = std::fs::copy(&storage_path, &bak).is_ok();
                    log_line(ctx, &format!("storage.json error ({reason}); backup created: {copied}"));
                    json!({ "__jeem_storage_error": true })
                };
                match raw_res {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
                    Ok(s) => match serde_json::from_str::<Value>(&s) {
                        Ok(mut v) if v.is_object() => {
                            if crate::identity::transform_profile(&mut v, false).is_ok() {
                                v
                            } else {
                                log_line(ctx, "Could not unlock the profile. Writes disabled.");
                                json!({ "__jeem_storage_error": true })
                            }
                        }
                        Ok(_) => backup_corrupt("root value is not an object"),
                        Err(e) => backup_corrupt(&e.to_string()),
                    },
                    Err(e) => backup_corrupt(&e.to_string()),
                }
            };
            let generation = storage.begin(data.get("__jeem_storage_error") == Some(&Value::Bool(true)));
            let mut result = json!({ "generation": generation });
            result["data"] = data;
            result
        }
        "storageSaveBatch" | "storageSaveSync" => {
            let generation = arg(1).as_u64().unwrap_or(0);
            let revision = arg(2).as_u64().unwrap_or(0);
            if let Some(data) = payload.pointer_mut("/args/0").filter(|v| v.is_object()) {
                let mut storage = ctx.storage_lock.lock().unwrap();
                let file = ctx.data_dir.join("storage.json");
                let mut bytes = 0;
                match storage.save(generation, revision, || {
                    crate::identity::transform_profile(data, true)?;
                    let text = data.to_string();
                    bytes = text.len();
                    crate::atomic_write(&file, text.as_bytes())
                }) {
                    Ok(()) => json!({ "ok": true, "bytes": bytes }),
                    Err(e) => {
                        log_line(ctx, &format!("storage save failed: {e}"));
                        json!({ "ok": false, "error": e.to_string() })
                    }
                }
            } else {
                log_line(ctx, "storage save skipped: the state was not an object");
                json!({ "ok": false, "error": "not an object" })
            }
        }
        "readCacheFile" => {
            let _lock = ctx.cache_file_lock.lock().unwrap();
            std::fs::read_to_string(ctx.data_dir.join("cache.json"))
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .unwrap_or(Value::Null)
        }
        "writeCacheFile" => {
            let data = arg(0);
            if data.is_object() {
                let _lock = ctx.cache_file_lock.lock().unwrap();
                let _ = crate::atomic_write(&ctx.data_dir.join("cache.json"), data.to_string().as_bytes());
            }
            Value::Null
        }
        "minimizeWindow" => {
            if let Some(w) = &win {
                let _ = w.minimize();
                shell::on_window_visibility_changed(ctx, false);
            }
            Value::Null
        }
        "trimWebviewMemory" => {
            shell::trim_webview_memory(ctx);
            Value::Null
        }
        "setPlaybackActive" => {
            shell::set_playback_active(ctx, arg(0).as_bool().unwrap_or(false));
            Value::Null
        }
        "maximizeWindow" => {
            if shell::is_mini(ctx) {
                shell::toggle_mini(ctx);
            } else if let Some(w) = &win {
                if w.is_maximized().unwrap_or(false) { let _ = w.unmaximize(); } else { let _ = w.maximize(); }
            }
            Value::Null
        }
        "showWindow" => {
            shell::show_main(&ctx.app);
            Value::Null
        }
        "closeWindow" => {
            if let Some(w) = &win {
                let quit = arg(0).as_bool().unwrap_or(false);
                if quit || !shell::tray_on_close(ctx) {
                    ctx.close_hook_ready.store(false, std::sync::atomic::Ordering::Release);
                }
                if quit {
                    shell::save_window(ctx, &w.as_ref().window());
                    ctx.app.exit(0);
                } else {
                    let _ = w.close();
                }
            }
            Value::Null
        }
        "windowDrag" => {
            if let Some(w) = &win {
                let _ = w.start_dragging();
            }
            Value::Null
        }
        "openExternal" => {
            let u = arg(0).as_str().unwrap_or("").to_string();
            if u.starts_with("https://") {
                use tauri_plugin_opener::OpenerExt;
                let _ = ctx.app.opener().open_url(u, None::<&str>);
            }
            Value::Null
        }
        "welcomeFinish" => {
            let detail = arg(0);
            let _ = crate::atomic_write(&ctx.data_dir.join("first-run-done"), b"1");
            if detail.is_object() && detail.get("skipped").and_then(Value::as_bool) != Some(true) {
                *ctx.welcome_result.lock().unwrap() = Some(detail);
            }
            if let Some(w) = &win {
                let _ = w.eval(format!("location.href='{INDEX}'"));
            }
            Value::Null
        }
        "takeWelcomeResult" => ctx.welcome_result.lock().unwrap().take().unwrap_or(Value::Null),
        "pickLocalFiles" => local::pick_files(ctx).await,
        "pickLocalFolder" => local::pick_folder(ctx).await,
        "rescanLocalMetadata" => {
            let raw_paths: Vec<std::path::PathBuf> = arg(0)
                .as_array()
                .map(|a| a.iter().filter_map(|v| v.as_str().map(std::path::PathBuf::from)).collect())
                .unwrap_or_default();
            let authorized = local::filter_authorized_paths(ctx, raw_paths);
            local::describe(ctx, authorized).await
        }
        "pickDownloadDir" | "pickDataDir" => {
            local::pick_dir(ctx).await.map_or(Value::Null, |d| json!(d.to_string_lossy()))
        }
        "getCacheSize" => json!({
            "audio": crate::cache::audio_art_temp_size(ctx),
            "web": crate::cache::temp_web_size(ctx)
        }),
        "clearCache" => json!(crate::cache::clear_temp_web(ctx)),
        "savePlaylistsJson" => {
            let p = arg(0);
            let name = p.get("defaultName").and_then(Value::as_str).unwrap_or("playlists.json").to_string();
            let content = p.get("content").and_then(Value::as_str).unwrap_or("").to_string();
            local::save_text(ctx, name, "JSON", "json", content).await
        }
        "accountExport" => local::save_text(ctx, "jeem-account.rfacc".into(), "Account (.rfacc)", "rfacc", arg(0).to_string()).await,
        "accountImport" => match local::open_text(ctx, "Account (.rfacc)", "rfacc").await {
            Some((path, text)) => match serde_json::from_str::<Value>(&text) {
                Ok(data) => json!({ "success": true, "data": data, "filePath": path.to_string_lossy() }),
                Err(_) => json!({ "success": false, "error": "This is not a valid account file" }),
            },
            None => json!({ "canceled": true }),
        },
        "gsyncStatus" => gsync::status(ctx),
        "gsyncLogin" => gsync::login(ctx).await,
        "gsyncLogout" => gsync::logout(ctx).await,
        "gsyncInfo" => gsync::info(ctx).await,
        "gsyncPull" => gsync::pull(ctx).await,
        "gsyncPush" => gsync::push(ctx, arg(0).as_str().unwrap_or(""), arg(1).as_str()).await,
        "googleLogin" => google::login(ctx).await,
        "googleLogout" => google::logout(ctx).await,
        "googleAuthStatus" => google::status(ctx),
        "googleImportLibrary" => google::import_library(ctx, &arg(0)).await,
        "youtubePlaybackStatus" => json!({ "loggedIn": false }),
        "youtubePlaybackLogin" => json!({ "success": false, "loggedIn": false, "error": "Not supported in Jeem" }),
        "youtubePlaybackLogout" => json!({ "success": true }),
        "importAudioFiles" => library::import_files(ctx).await,
        "pickMedia" => local::pick_media(ctx).await,
        "listThemes" => addons::themes_list(ctx),
        "importThemes" => addons::themes_import(ctx).await,
        "setThemeEnabled" => {
            addons::theme_set_enabled(ctx, arg(0).as_str().unwrap_or(""), arg(1).as_bool().unwrap_or(false));
            Value::Null
        }
        "disableAllThemes" => {
            addons::themes_disable_all(ctx);
            Value::Null
        }
        "removeTheme" => {
            addons::theme_remove(ctx, arg(0).as_str().unwrap_or(""));
            Value::Null
        }
        "getAppCss" => addons::app_css(ctx),
        "listPlugins" => addons::plugins_list(ctx),
        "importPlugins" => addons::plugins_import(ctx).await,
        "setPluginEnabled" => {
            addons::plugin_set_enabled(ctx, arg(0).as_str().unwrap_or(""), arg(1).as_bool().unwrap_or(false));
            Value::Null
        }
        "disableAllPlugins" => {
            addons::plugins_disable_all(ctx);
            Value::Null
        }
        "removePlugin" => {
            addons::plugin_remove(ctx, arg(0).as_str().unwrap_or(""));
            Value::Null
        }
        "openPluginsFolder" => {
            addons::open_plugins_folder(ctx);
            Value::Null
        }
        "discordRpcGetEnabled" => json!(discord::enabled()),
        "discordRpcGetConnected" => json!(discord::connected()),
        "discordRpcUpdate" => {
            discord::update(ctx, arg(0));
            Value::Null
        }
        "discordRpcClear" => {
            discord::clear(ctx);
            Value::Null
        }
        "discordRpcSetEnabled" => {
            discord::set_enabled(ctx, arg(0).as_bool().unwrap_or(true));
            Value::Null
        }
        "discordRpcReconnect" => json!(discord::reconnect(ctx).await),
        "setAppProxy" => {
            let a0 = arg(0);
            let proxy_url = a0.as_str().unwrap_or("").trim();
            crate::net::configure_proxy(ctx, !proxy_url.is_empty(), proxy_url)
        }
        "installLauncher" => {
            let ctx2 = ctx.clone();
            tauri::async_runtime::spawn_blocking(move || shell::install_launcher(&ctx2))
                .await
                .unwrap_or_else(|e| json!({ "ok": false, "error": e.to_string() }))
        }
        _ => Value::Null,
    };
    ok(json!({ "result": result }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_current_profile_accepts_newer_snapshots() {
        let mut storage = StorageState::default();
        let session = storage.begin(false);
        storage.save(session, 2, || Ok(())).unwrap();
        assert!(storage.save(session, 1, || panic!("stale write")).is_err());
        assert!(storage.save(session, 3, || Err(std::io::Error::other("full"))).is_err());
        assert!(storage.save(session, 2, || panic!("older snapshot")).is_err());
        storage.save(session, 4, || Ok(())).unwrap();
        let locked = storage.begin(true);
        assert!(storage.save(locked, 1, || panic!("corrupt profile")).is_err());
        let next = storage.begin(false);
        assert!(storage.save(session, 5, || panic!("previous document")).is_err());
        storage.save(next, 1, || Ok(())).unwrap();
    }
    use axum::http::HeaderMap;

    #[test]
    fn valid_origin_rejects_same_site_cross_site_and_null_origin() {
        let mut h = HeaderMap::new();
        assert!(valid_origin_headers(38472, &h));

        h.insert(header::ORIGIN, HeaderValue::from_static("http://127.0.0.1:38472"));
        h.insert("sec-fetch-site", HeaderValue::from_static("same-origin"));
        assert!(valid_origin_headers(38472, &h));

        h.insert(header::ORIGIN, HeaderValue::from_static("http://localhost:38472"));
        assert!(valid_origin_headers(38472, &h));

        // Different port on localhost sends Sec-Fetch-Site: same-site -> must be rejected
        h.remove(header::ORIGIN);
        h.insert("sec-fetch-site", HeaderValue::from_static("same-site"));
        assert!(!valid_origin_headers(38472, &h));

        h.insert("sec-fetch-site", HeaderValue::from_static("cross-site"));
        assert!(!valid_origin_headers(38472, &h));

        h.insert("sec-fetch-site", HeaderValue::from_static("none"));
        h.insert(header::ORIGIN, HeaderValue::from_static("null"));
        assert!(!valid_origin_headers(38472, &h));
    }

    #[test]
    fn audio_proxy_blocks_executable_and_html_content_types() {
        assert_eq!(sanitize_audio_content_type(Some("audio/mpeg")), Ok("audio/mpeg"));
        assert_eq!(sanitize_audio_content_type(Some("video/webm; codecs=opus")), Ok("video/webm"));
        assert_eq!(
            sanitize_audio_content_type(Some("application/vnd.apple.mpegurl")),
            Ok("application/vnd.apple.mpegurl")
        );
        assert_eq!(sanitize_audio_content_type(Some("image/jpeg")), Ok("application/octet-stream"));
        assert!(sanitize_audio_content_type(Some("text/html; charset=utf-8")).is_err());
        assert!(sanitize_audio_content_type(Some("image/svg+xml")).is_err());
        assert!(sanitize_audio_content_type(Some("application/javascript")).is_err());
    }

    #[test]
    fn image_mime_distinguishes_webp_from_wav_and_rejects_html() {
        assert_eq!(detect_image_mime(b"RIFF\x24\x00\x00\x00WEBPVP8 123456"), Some("image/webp"));
        assert_eq!(detect_image_mime(b"RIFF\x24\x00\x00\x00WAVEfmt 123456"), None);
        assert_eq!(detect_image_mime(b"<!doctype html><title>404</title>"), None);
    }
}
