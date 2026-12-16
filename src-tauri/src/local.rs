// Local music: file pickers, tag/cover extraction through ffmpeg, and serving files to the page.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};
use tauri_plugin_dialog::DialogExt;

use crate::{Ctx, tools, ytm};

const AUDIO_EXTS: [&str; 8] = ["mp3", "flac", "wav", "ogg", "m4a", "aac", "opus", "wma"];

pub fn load_allowed_files(data_dir: &Path) -> std::collections::HashMap<String, PathBuf> {
    std::fs::read_to_string(data_dir.join("allowed-files.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<std::collections::HashMap<String, String>>(&s).ok())
        .map(|m| m.into_iter().map(|(k, v)| (k, PathBuf::from(v))).filter(|(_, p)| p.is_file()).collect())
        .unwrap_or_default()
}

fn save_allowed_files(ctx: &Ctx, map: &std::collections::HashMap<String, PathBuf>) {
    let ser: std::collections::HashMap<&String, std::borrow::Cow<'_, str>> =
        map.iter().map(|(k, v)| (k, v.to_string_lossy())).collect();
    if let Ok(text) = serde_json::to_string(&ser) {
        let _ = std::fs::write(ctx.data_dir.join("allowed-files.json"), text);
    }
}

pub fn register_file(ctx: &Ctx, path: &Path) -> String {
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let id = hash_hex(&canon.to_string_lossy());
    let mut guard = ctx.allowed_files.lock().unwrap();
    let changed = guard.get(&id) != Some(&canon);
    if changed {
        if guard.len() >= 10_000 {
            guard.retain(|_, p| p.is_file());
        }
        guard.insert(id.clone(), canon);
        save_allowed_files(ctx, &guard);
    }
    id
}

pub fn file_url(ctx: &Ctx, path: &Path) -> String {
    let id = register_file(ctx, path);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()));
    match ext {
        Some(e) => format!("/__file/{}.{e}", ytm::urlencode(&id)),
        None => format!("/__file/{}", ytm::urlencode(&id)),
    }
}

fn hash_hex(s: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    format!("{:016x}", h.finish())
}

fn tag(stderr: &str, key: &str) -> String {
    for line in stderr.lines() {
        let t = line.trim_start();
        if let Some(rest) = t.strip_prefix(key) {
            if let Some(v) = rest.trim_start().strip_prefix(':') {
                return v.trim().to_string();
            }
        }
    }
    String::new()
}

fn parse_duration(stderr: &str) -> f64 {
    let Some(i) = stderr.find("Duration: ") else { return 0.0 };
    let t: String = stderr[i + 10..].chars().take_while(|c| c.is_ascii_digit() || *c == ':' || *c == '.').collect();
    t.split(':').fold(0.0, |acc, p| acc * 60.0 + p.parse::<f64>().unwrap_or(0.0))
}

fn is_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTS.contains(&e.to_lowercase().as_str()))
}

fn metadata(ctx: &Arc<Ctx>, path: &Path) -> Option<Value> {
    if !path.is_file() || !is_audio_file(path) {
        return None;
    }
    let covers = ctx.data_dir.join("local-covers");
    let _ = std::fs::create_dir_all(&covers);
    let hash = hash_hex(&path.to_string_lossy());
    let cover = covers.join(format!("{hash}.jpg"));

    let mut cmd = tools::command(tools::tool_path(ctx, "ffmpeg"));
    cmd.args(["-hide_banner", "-i"]).arg(path);
    let info = tools::run_cmd_stderr_any(cmd, std::time::Duration::from_secs(12))?;

    if !cover.exists() && info.contains("Video:") {
        let mut c = tools::command(tools::tool_path(ctx, "ffmpeg"));
        c.args(["-y", "-v", "error", "-i"]).arg(path).args(["-an", "-frames:v", "1", "-vcodec", "mjpeg"]).arg(&cover);
        let _ = tools::run_cmd_timeout(c, std::time::Duration::from_secs(12));
    }
    let mut title = tag(&info, "title");
    if title.is_empty() {
        title = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    }
    let artist = tag(&info, "artist");
    let cover_url = if cover.exists() { file_url(ctx, &cover) } else { String::new() };
    Some(json!({
        "id": format!("local_{hash}"),
        "title": title,
        "artist": if artist.is_empty() { "Unknown Artist".to_string() } else { artist },
        "album": tag(&info, "album"),
        "trackNumber": tag(&info, "track").split('/').next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(0),
        "duration": parse_duration(&info).round(),
        "path": path.to_string_lossy(),
        "url": file_url(ctx, path),
        "thumbnail": cover_url, "cover": cover_url,
        "platform": "local"
    }))
}

pub async fn describe(ctx: &Arc<Ctx>, paths: Vec<PathBuf>) -> Value {
    let ctx = ctx.clone();
    let tracks = tauri::async_runtime::spawn_blocking(move || {
        if paths.len() <= 2 {
            return paths.iter().filter_map(|p| metadata(&ctx, p)).collect::<Vec<Value>>();
        }
        let workers = std::thread::available_parallelism().map(|n| n.get().clamp(2, 6)).unwrap_or(4).min(paths.len());
        let idx = std::sync::atomic::AtomicUsize::new(0);
        let results: Mutex<Vec<(usize, Value)>> = Mutex::new(Vec::with_capacity(paths.len()));
        use std::sync::Mutex;
        std::thread::scope(|s| {
            for _ in 0..workers {
                let ctx_ref = &ctx;
                let paths_ref = &paths;
                let idx_ref = &idx;
                let res_ref = &results;
                s.spawn(move || {
                    loop {
                        let i = idx_ref.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if i >= paths_ref.len() {
                            break;
                        }
                        if let Some(v) = metadata(ctx_ref, &paths_ref[i]) {
                            res_ref.lock().unwrap().push((i, v));
                        }
                    }
                });
            }
        });
        let mut out = results.into_inner().unwrap();
        out.sort_by_key(|(i, _)| *i);
        out.into_iter().map(|(_, v)| v).collect::<Vec<Value>>()
    })
    .await
    .unwrap_or_default();
    Value::Array(tracks)
}

pub async fn pick_files(ctx: &Arc<Ctx>) -> Value {
    let app = ctx.app.clone();
    let picked = tauri::async_runtime::spawn_blocking(move || {
        app.dialog().file().add_filter("Audio", &AUDIO_EXTS).blocking_pick_files()
    })
    .await
    .ok()
    .flatten();
    let paths: Vec<PathBuf> = picked.unwrap_or_default().into_iter().filter_map(|p| p.into_path().ok()).collect();
    describe(ctx, paths).await
}

fn walk(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if depth < 8 {
                walk(&p, depth + 1, out);
            }
        } else if p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| AUDIO_EXTS.contains(&e.to_lowercase().as_str()))
        {
            out.push(p);
        }
    }
}

pub async fn pick_dir(ctx: &Arc<Ctx>) -> Option<PathBuf> {
    let app = ctx.app.clone();
    tauri::async_runtime::spawn_blocking(move || app.dialog().file().blocking_pick_folder())
        .await
        .ok()
        .flatten()
        .and_then(|p| p.into_path().ok())
}

pub async fn pick_folder(ctx: &Arc<Ctx>) -> Value {
    let Some(dir) = pick_dir(ctx).await else { return json!([]) };
    let files = tauri::async_runtime::spawn_blocking(move || {
        let mut files = Vec::new();
        walk(&dir, 0, &mut files);
        files.sort();
        files
    })
    .await
    .unwrap_or_default();
    describe(ctx, files).await
}

fn mime_for(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(str::to_lowercase).as_deref() {
        Some("mp3") => "audio/mpeg",
        Some("flac") => "audio/flac",
        Some("wav") => "audio/wav",
        Some("ogg") | Some("opus") => "audio/ogg",
        Some("m4a") | Some("aac") => "audio/mp4",
        Some("wma") => "audio/x-ms-wma",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        _ => "application/octet-stream",
    }
}

// Serves an explicitly registered local file (audio, cover, or picked media) with Range support.
pub async fn serve_file(
    ctx: &Ctx,
    url_path: &str,
    q: &std::collections::HashMap<String, String>,
    headers: &axum::http::HeaderMap,
    is_head: bool,
) -> axum::response::Response {
    use axum::body::Body;
    let fail = |code: u16| axum::response::Response::builder().status(code).body(Body::empty()).unwrap();
    let token_ok = q.get("t").map(String::as_str) == Some(ctx.token.as_str())
        || crate::server::has_session_cookie(ctx, headers);
    if !token_ok {
        return fail(403);
    }
    let path_id = url_path
        .strip_prefix("/__file/")
        .map(|seg| seg.split('.').next().unwrap_or(seg))
        .filter(|s| !s.is_empty());
    let Some(id) = path_id.or_else(|| q.get("id").map(String::as_str).filter(|s| !s.is_empty())) else {
        return fail(403);
    };
    let Some(path) = ctx.allowed_files.lock().unwrap().get(id).cloned() else {
        return fail(403);
    };
    serve_trusted_file(path, headers, is_head).await
}

// Serves a backend-resolved file path (cache, imported library, or registered local file) with Range support.
pub async fn serve_trusted_file(
    path: PathBuf,
    headers: &axum::http::HeaderMap,
    is_head: bool,
) -> axum::response::Response {
    use axum::body::Body;
    use axum::http::header;
    let fail = |code: u16| axum::response::Response::builder().status(code).body(Body::empty()).unwrap();
    let range = headers.get(header::RANGE).and_then(|h| h.to_str().ok()).map(String::from);
    let ranged = range.is_some();
    let path2 = path.clone();
    let result = tauri::async_runtime::spawn_blocking(move || -> Option<Result<(Vec<u8>, u64, u64, u64), u64>> {
        use std::io::{Read, Seek, SeekFrom};
        let mut f = std::fs::File::open(&path2).ok()?;
        let total = f.metadata().ok()?.len();
        if is_head {
            return Some(Ok((Vec::new(), 0, total.saturating_sub(1), total)));
        }
        if total == 0 {
            return if ranged { Some(Err(0)) } else { Some(Ok((Vec::new(), 0, 0, 0))) };
        }
        let (start, end) = match range {
            Some(r) => {
                let spec = r.trim().trim_start_matches("bytes=");
                let mut it = spec.splitn(2, '-');
                let s_str = it.next().unwrap_or("").trim();
                let e_str = it.next().unwrap_or("").trim();
                let (s, e) = if s_str.is_empty() {
                    let suffix = e_str.parse::<u64>().ok().filter(|&n| n > 0)?;
                    (total.saturating_sub(suffix), total - 1)
                } else {
                    let s = s_str.parse::<u64>().ok()?;
                    let e = if e_str.is_empty() {
                        s.saturating_add(2 * 1024 * 1024 - 1).min(total - 1)
                    } else {
                        e_str.parse::<u64>().ok()?.min(total - 1).min(s.saturating_add(2 * 1024 * 1024 - 1))
                    };
                    (s, e)
                };
                if s >= total || e < s {
                    return Some(Err(total));
                }
                (s, e)
            }
            None => (0, total - 1),
        };
        f.seek(SeekFrom::Start(start)).ok()?;
        let len = usize::try_from(end - start + 1).ok()?;
        let mut buf = vec![0u8; len];
        f.read_exact(&mut buf).ok()?;
        Some(Ok((buf, start, end, total)))
    })
    .await
    .ok()
    .flatten();
    let Some(res) = result else { return fail(404) };
    let (buf, start, end, total) = match res {
        Ok(t) => t,
        Err(total) => {
            return axum::response::Response::builder()
                .status(416)
                .header(header::CONTENT_RANGE, format!("bytes */{total}"))
                .body(Body::empty())
                .unwrap();
        }
    };
    let mut b = axum::response::Response::builder()
        .status(if ranged && !is_head { 206 } else { 200 })
        .header(header::CONTENT_TYPE, mime_for(&path))
        .header("Accept-Ranges", "bytes");
    if is_head {
        b = b.header(header::CONTENT_LENGTH, total.to_string());
    } else if ranged {
        b = b
            .header(header::CONTENT_LENGTH, buf.len().to_string())
            .header("Content-Range", format!("bytes {start}-{end}/{total}"));
    } else {
        b = b.header(header::CONTENT_LENGTH, buf.len().to_string());
    }
    b.body(Body::from(buf)).unwrap()
}

// Picks an image or video (for custom backgrounds) and returns a URL the page can load.
pub async fn pick_media(ctx: &Arc<Ctx>) -> Value {
    let app = ctx.app.clone();
    let picked = tauri::async_runtime::spawn_blocking(move || {
        app.dialog().file().add_filter("Media", &["png", "jpg", "jpeg", "webp", "gif", "mp4", "webm"]).blocking_pick_file()
    })
    .await
    .ok()
    .flatten()
    .and_then(|p| p.into_path().ok());
    picked.map_or(Value::Null, |p| json!(file_url(ctx, &p)))
}

// Saves text content through a "Save as" dialog.
pub async fn save_text(ctx: &Arc<Ctx>, name: String, label: &'static str, ext: &'static str, content: String) -> Value {
    let app = ctx.app.clone();
    let path = tauri::async_runtime::spawn_blocking(move || {
        app.dialog().file().add_filter(label, &[ext]).set_file_name(name).blocking_save_file()
    })
    .await
    .ok()
    .flatten()
    .and_then(|p| p.into_path().ok());
    let Some(path) = path else { return json!({ "canceled": true }) };
    match std::fs::write(&path, content) {
        Ok(()) => json!({ "success": true, "filePath": path.to_string_lossy() }),
        Err(e) => json!({ "success": false, "error": e.to_string() }),
    }
}

pub async fn open_text(ctx: &Arc<Ctx>, label: &'static str, ext: &'static str) -> Option<(PathBuf, String)> {
    let app = ctx.app.clone();
    let path = tauri::async_runtime::spawn_blocking(move || app.dialog().file().add_filter(label, &[ext]).blocking_pick_file())
        .await
        .ok()
        .flatten()
        .and_then(|p| p.into_path().ok())?;
    let text = std::fs::read_to_string(&path).ok()?;
    Some((path, text))
}
