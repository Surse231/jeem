// Local music: file pickers, tag/cover extraction through ffmpeg, and serving files to the page.
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use axum::body::Bytes;
use futures_core::Stream;
use serde_json::{Value, json};
use tauri_plugin_dialog::DialogExt;

use crate::{Ctx, tools, ytm};

const AUDIO_EXTS: [&str; 8] = ["mp3", "flac", "wav", "ogg", "m4a", "aac", "opus", "wma"];
const MAX_RANGE_CHUNK: u64 = 2 * 1024 * 1024;
const STREAM_CHUNK: usize = 64 * 1024;
const MAX_FOLDER_SCAN_FILES: usize = 5_000;
const MAX_OPEN_TEXT_BYTES: u64 = 32 * 1024 * 1024;

struct MpscBodyStream(tokio::sync::mpsc::Receiver<Result<Bytes, std::io::Error>>);

impl Stream for MpscBodyStream {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}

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
        let _ = crate::atomic_write(&ctx.data_dir.join("allowed-files.json"), text.as_bytes());
    }
}

fn is_unc_path(path: &Path) -> bool {
    let s = path.to_string_lossy();
    s.starts_with(r"\\?\UNC\") || (s.starts_with(r"\\") && !s.starts_with(r"\\?\"))
}

fn strip_verbatim_prefix(path: &Path) -> String {
    let s = path.to_string_lossy();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
}

/// Filters `paths` for `rescanLocalMetadata` so only user-authorized files in `ctx.allowed_files`
/// or files inside `data_dir/library` or `download_dir` can be scanned (blocking arbitrary FS reads & SMB UNC coercion).
pub fn filter_authorized_paths(ctx: &Ctx, paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let allowed_raw: Vec<PathBuf> = ctx.allowed_files.lock().unwrap().values().cloned().collect();
    let allowed_set: HashSet<PathBuf> = allowed_raw.iter().cloned().collect();
    let lib_root = std::fs::canonicalize(ctx.data_dir.join("library")).ok();
    let dl_root = std::fs::canonicalize(crate::download_dir(ctx)).ok();

    let mut out = Vec::new();
    for p in paths {
        if is_unc_path(&p) {
            if allowed_set.contains(&p) {
                out.push(p);
            }
            continue;
        }
        let Ok(canon) = std::fs::canonicalize(&p) else {
            continue;
        };
        if is_unc_path(&canon) && !allowed_set.contains(&canon) {
            continue;
        }
        let in_allowed = allowed_set.contains(&canon) || allowed_set.contains(&p);
        let in_lib = lib_root.as_ref().is_some_and(|root| canon.starts_with(root));
        let in_dl = dl_root.as_ref().is_some_and(|root| canon.starts_with(root));
        if in_allowed || in_lib || in_dl {
            out.push(canon);
        }
    }
    out
}

pub fn register_file(ctx: &Ctx, path: &Path) -> String {
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let id = hash_hex(&strip_verbatim_prefix(&canon));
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
    crate::sha256_hex16(s)
}

fn tag(stderr: &str, key: &str) -> String {
    for line in stderr.lines() {
        let t = line.trim_start();
        if let Some(rest) = t.strip_prefix(key)
            && let Some(v) = rest.trim_start().strip_prefix(':')
        {
            return v.trim().to_string();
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
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let display_path = strip_verbatim_prefix(&canon);
    let covers = ctx.data_dir.join("local-covers");
    let _ = std::fs::create_dir_all(&covers);
    let hash = hash_hex(&display_path);
    let cover = covers.join(format!("{hash}.jpg"));

    let mut cmd = tools::command(tools::tool_path(ctx, "ffmpeg"));
    cmd.args(["-hide_banner", "-i"]).arg(&canon);
    let info = tools::run_cmd_stderr_any(cmd, std::time::Duration::from_secs(12))?;

    if !cover.exists() && info.contains("Video:") {
        let mut c = tools::command(tools::tool_path(ctx, "ffmpeg"));
        c.args(["-y", "-v", "error", "-i"]).arg(&canon).args(["-an", "-frames:v", "1", "-vcodec", "mjpeg"]).arg(&cover);
        let _ = tools::run_cmd_timeout(c, std::time::Duration::from_secs(12));
    }
    let mut title = tag(&info, "title");
    if title.is_empty() {
        title = canon.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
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
        "path": display_path,
        "url": file_url(ctx, &canon),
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
    if out.len() >= MAX_FOLDER_SCAN_FILES {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        if out.len() >= MAX_FOLDER_SCAN_FILES {
            break;
        }
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let p = entry.path();
        if ft.is_dir() {
            if depth < 8 {
                walk(&p, depth + 1, out);
            }
        } else if ft.is_file() && is_audio_file(&p) {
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
    let token_ok = crate::server::has_header_token_map(ctx, headers)
        || crate::server::has_session_cookie(ctx, headers)
        || q.get("t").is_some_and(|t| {
            crate::server::token_eq(t, &ctx.token) || crate::server::token_eq(t, &ctx.media_token)
        });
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

enum RangeOutcome {
    Full(u64),
    Partial { start: u64, end: u64 },
    Invalid(u64),
}

fn parse_byte_range(raw: Option<&str>, total: u64) -> RangeOutcome {
    let Some(raw) = raw else {
        return RangeOutcome::Full(total);
    };
    let Some(spec) = raw.trim().strip_prefix("bytes=") else {
        return RangeOutcome::Full(total);
    };
    if spec.contains(',') {
        // Multi-range requests fall back to 200 OK full stream per RFC 9110.
        return RangeOutcome::Full(total);
    }
    if total == 0 {
        return RangeOutcome::Invalid(0);
    }
    let Some((s_str, e_str)) = spec.split_once('-') else {
        return RangeOutcome::Invalid(total);
    };
    let (s_str, e_str) = (s_str.trim(), e_str.trim());
    if s_str.is_empty() {
        let Ok(suffix) = e_str.parse::<u64>() else {
            return RangeOutcome::Invalid(total);
        };
        if suffix == 0 {
            return RangeOutcome::Invalid(total);
        }
        let start = total.saturating_sub(suffix);
        let end = (total - 1).min(start.saturating_add(MAX_RANGE_CHUNK - 1));
        RangeOutcome::Partial { start, end }
    } else {
        let Ok(start) = s_str.parse::<u64>() else {
            return RangeOutcome::Invalid(total);
        };
        if start >= total {
            return RangeOutcome::Invalid(total);
        }
        let max_end = start.saturating_add(MAX_RANGE_CHUNK - 1).min(total - 1);
        let end = if e_str.is_empty() {
            max_end
        } else {
            match e_str.parse::<u64>() {
                Ok(e) if e < start => return RangeOutcome::Invalid(total),
                Ok(e) => e.min(max_end),
                // Overly large integer above u64::MAX clamps to file end per RFC 9110
                Err(_) if e_str.chars().all(|c| c.is_ascii_digit()) => max_end,
                Err(_) => return RangeOutcome::Invalid(total),
            }
        };
        RangeOutcome::Partial { start, end }
    }
}

// Serves a backend-resolved file path (cache, imported library, or registered local file) with Range support
// and chunked streaming for large un-ranged requests (avoiding multi-GB RAM allocations).
pub async fn serve_trusted_file(
    path: PathBuf,
    headers: &axum::http::HeaderMap,
    is_head: bool,
) -> axum::response::Response {
    use axum::body::Body;
    use axum::http::header;
    let fail = |code: u16| axum::response::Response::builder().status(code).body(Body::empty()).unwrap();
    let range = headers.get(header::RANGE).and_then(|h| h.to_str().ok()).map(String::from);
    let path_meta = path.clone();
    let total_opt = tauri::async_runtime::spawn_blocking(move || std::fs::metadata(&path_meta).ok().map(|m| m.len()))
        .await
        .ok()
        .flatten();
    let Some(total) = total_opt else {
        return fail(404);
    };

    let (start, end, is_partial) = match parse_byte_range(range.as_deref(), total) {
        RangeOutcome::Invalid(tot) => {
            return axum::response::Response::builder()
                .status(416)
                .header(header::CONTENT_RANGE, format!("bytes */{tot}"))
                .body(Body::empty())
                .unwrap();
        }
        RangeOutcome::Full(tot) => (0, tot.saturating_sub(1), false),
        RangeOutcome::Partial { start, end } => (start, end, true),
    };

    let content_len = if total == 0 { 0 } else { end - start + 1 };
    let mut b = axum::response::Response::builder()
        .status(if is_partial && !is_head { 206 } else { 200 })
        .header(header::CONTENT_TYPE, mime_for(&path))
        .header("Accept-Ranges", "bytes")
        .header(header::CONTENT_LENGTH, content_len.to_string());
    if is_partial && !is_head {
        b = b.header("Content-Range", format!("bytes {start}-{end}/{total}"));
    }

    if is_head || content_len == 0 {
        return b.body(Body::empty()).unwrap();
    }

    if content_len <= MAX_RANGE_CHUNK {
        let path2 = path.clone();
        let small = tauri::async_runtime::spawn_blocking(move || -> Option<Vec<u8>> {
            use std::io::{Read, Seek, SeekFrom};
            let mut f = std::fs::File::open(&path2).ok()?;
            f.seek(SeekFrom::Start(start)).ok()?;
            let mut buf = vec![0u8; content_len as usize];
            f.read_exact(&mut buf).ok()?;
            Some(buf)
        })
        .await
        .ok()
        .flatten();
        return match small {
            Some(buf) => b.body(Body::from(buf)).unwrap(),
            None => fail(404),
        };
    }

    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, std::io::Error>>(4);
    let path_stream = path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        use std::io::{Read, Seek, SeekFrom};
        let mut f = match std::fs::File::open(&path_stream) {
            Ok(file) => file,
            Err(e) => {
                let _ = tx.blocking_send(Err(e));
                return;
            }
        };
        if let Err(e) = f.seek(SeekFrom::Start(start)) {
            let _ = tx.blocking_send(Err(e));
            return;
        }
        let mut rem = content_len;
        let mut chunk = vec![0u8; STREAM_CHUNK];
        while rem > 0 {
            let to_read = (rem as usize).min(STREAM_CHUNK);
            match f.read(&mut chunk[..to_read]) {
                Ok(0) => break,
                Ok(n) => {
                    rem -= n as u64;
                    if tx.blocking_send(Ok(Bytes::copy_from_slice(&chunk[..n]))).is_err() {
                        break;
                    }
                }
                Err(e) => {
                    let _ = tx.blocking_send(Err(e));
                    break;
                }
            }
        }
    });
    b.body(Body::from_stream(MpscBodyStream(rx))).unwrap()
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
    let text = tauri::async_runtime::spawn_blocking({
        let path = path.clone();
        move || -> Option<String> {
            let meta = std::fs::metadata(&path).ok()?;
            if meta.len() > MAX_OPEN_TEXT_BYTES {
                return None;
            }
            std::fs::read_to_string(&path).ok()
        }
    })
    .await
    .ok()
    .flatten()?;
    Some((path, text))
}
