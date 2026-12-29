// Local music: file pickers, tag/cover extraction through ffmpeg, and serving files to the page.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use axum::body::Bytes;
use futures_core::Stream;
use serde_json::{Value, json};
use tauri_plugin_dialog::DialogExt;

use crate::{Ctx, tools, ytm};

const AUDIO_EXTS: [&str; 11] = ["mp3", "flac", "wav", "ogg", "oga", "m4a", "aac", "opus", "wma", "webm", "weba"];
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

pub fn load_allowed_files(data_dir: &Path) -> std::io::Result<HashMap<String, PathBuf>> {
    let bytes = match std::fs::read(data_dir.join("allowed-files.json")) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(e) => return Err(e),
    };
    let mut files: HashMap<String, PathBuf> = serde_json::from_slice(&bytes).map_err(std::io::Error::other)?;
    // A removable drive may be disconnected at startup. Check the file when serving it.
    files.retain(|id, path| path.is_absolute() && *id == hash_hex(&strip_verbatim_prefix(path)));
    Ok(files)
}

fn save_grants(
    current: &mut HashMap<String, PathBuf>,
    files: impl IntoIterator<Item = (String, PathBuf)>,
    write: impl FnOnce(&[u8]) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let mut pending = None;
    for (id, path) in files {
        if current.get(&id) != Some(&path) {
            pending.get_or_insert_with(|| current.clone()).insert(id, path);
        }
    }
    if let Some(pending) = pending {
        write(&serde_json::to_vec(&pending).map_err(std::io::Error::other)?)?;
        *current = pending;
    }
    Ok(())
}

fn register_files(ctx: &Ctx, files: impl IntoIterator<Item = (String, PathBuf)>) -> std::io::Result<()> {
    if ctx.allowed_files_read_only {
        return Err(std::io::Error::other("Local file permissions are unavailable"));
    }
    save_grants(&mut ctx.allowed_files.lock().unwrap(), files, |data| {
        crate::atomic_write(&ctx.data_dir.join("allowed-files.json"), data)
    })
}

fn grant_error() -> Value {
    json!({ "success": false, "error": "Could not save access to local files. Check the data folder and restart Jeem." })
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
    let allowed_set: HashSet<PathBuf> = ctx.allowed_files.lock().unwrap().values().cloned().collect();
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
        let in_allowed = allowed_set.contains(&canon);
        let in_lib = lib_root.as_ref().is_some_and(|root| canon.starts_with(root));
        let in_dl = dl_root.as_ref().is_some_and(|root| canon.starts_with(root));
        if in_allowed || in_lib || in_dl {
            out.push(canon);
        }
    }
    out
}

pub fn register_file(ctx: &Ctx, path: &Path) -> std::io::Result<String> {
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let id = hash_hex(&strip_verbatim_prefix(&canon));
    register_files(ctx, [(id.clone(), canon)])?;
    Ok(id)
}

pub fn file_url(ctx: &Ctx, path: &Path) -> std::io::Result<String> {
    Ok(registered_url(&register_file(ctx, path)?, path))
}

fn registered_url(id: &str, path: &Path) -> String {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()));
    match ext {
        Some(e) => format!("/__file/{}.{e}", ytm::urlencode(id)),
        None => format!("/__file/{}", ytm::urlencode(id)),
    }
}

fn hash_hex(s: &str) -> String {
    crate::sha256_hex16(s)
}

fn tag(stderr: &str, key: &str) -> String {
    for line in stderr.lines() {
        if let Some((name, v)) = line.split_once(':')
            && name.trim().eq_ignore_ascii_case(key)
            && !v.trim().is_empty()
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

struct LocalScan {
    ffmpeg: PathBuf,
    covers: PathBuf,
    files: Mutex<HashMap<String, PathBuf>>,
}

impl LocalScan {
    fn add_file(&self, id: String, path: PathBuf) -> String {
        let url = registered_url(&id, &path);
        self.files.lock().unwrap().insert(id, path);
        url
    }
}

fn metadata(scan: &LocalScan, path: &Path) -> Option<Value> {
    if !path.is_file() || !is_audio_file(path) {
        return None;
    }
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let display_path = strip_verbatim_prefix(&canon);
    let hash = hash_hex(&display_path);
    let cover = scan.covers.join(format!("{hash}.jpg"));

    let mut cmd = tools::command(&scan.ffmpeg);
    cmd.args(["-hide_banner", "-i"]).arg(&canon);
    let info = tools::run_cmd_stderr_any(cmd, std::time::Duration::from_secs(12)).unwrap_or_default();

    if !cover.exists() && info.contains("Video:") {
        let mut c = tools::command(&scan.ffmpeg);
        c.args(["-y", "-v", "error", "-i"]).arg(&canon).args(["-an", "-frames:v", "1", "-vcodec", "mjpeg"]).arg(&cover);
        let _ = tools::run_cmd_timeout(c, std::time::Duration::from_secs(12));
    }
    let mut title = tag(&info, "title");
    if title.is_empty() {
        title = canon.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    }
    let artist = tag(&info, "artist");
    let cover_url = if let Ok(cover) = cover.canonicalize() {
        scan.add_file(hash_hex(&strip_verbatim_prefix(&cover)), cover)
    } else {
        String::new()
    };
    Some(json!({
        "id": format!("local_{hash}"),
        "title": title,
        "artist": if artist.is_empty() { "Unknown Artist".to_string() } else { artist },
        "album": tag(&info, "album"),
        "albumArtist": tag(&info, "album_artist"),
        "disc": tag(&info, "disc").split('/').next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(1),
        "trackNumber": tag(&info, "track").split('/').next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(0),
        "duration": parse_duration(&info).round(),
        "path": display_path,
        "url": scan.add_file(hash.clone(), canon),
        "metadataScanned": info.contains("Audio:"),
        "thumbnail": cover_url, "cover": cover_url,
        "platform": "local"
    }))
}

pub async fn describe(ctx: &Arc<Ctx>, paths: Vec<PathBuf>) -> Value {
    if paths.is_empty() {
        return json!([]);
    }
    if ctx.allowed_files_read_only {
        return grant_error();
    }
    let ctx = ctx.clone();
    let tracks = tauri::async_runtime::spawn_blocking(move || {
        let scan = LocalScan {
            ffmpeg: tools::tool_path(&ctx, "ffmpeg"),
            covers: ctx.data_dir.join("local-covers"),
            files: Mutex::new(HashMap::new()),
        };
        let _ = std::fs::create_dir_all(&scan.covers);
        if paths.len() <= 2 {
            let tracks = paths.iter().filter_map(|p| metadata(&scan, p)).collect::<Vec<Value>>();
            return register_files(&ctx, scan.files.into_inner().unwrap()).map(|_| tracks);
        }
        let workers = std::thread::available_parallelism().map(|n| n.get().clamp(2, 6)).unwrap_or(4).min(paths.len());
        let idx = std::sync::atomic::AtomicUsize::new(0);
        let results: Mutex<Vec<(usize, Value)>> = Mutex::new(Vec::with_capacity(paths.len()));
        std::thread::scope(|s| {
            for _ in 0..workers {
                let scan = &scan;
                let paths_ref = &paths;
                let idx_ref = &idx;
                let res_ref = &results;
                s.spawn(move || {
                    loop {
                        let i = idx_ref.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if i >= paths_ref.len() {
                            break;
                        }
                        if let Some(v) = metadata(scan, &paths_ref[i]) {
                            res_ref.lock().unwrap().push((i, v));
                        }
                    }
                });
            }
        });
        register_files(&ctx, scan.files.into_inner().unwrap())?;
        let mut out = results.into_inner().unwrap();
        out.sort_by_key(|(i, _)| *i);
        Ok(out.into_iter().map(|(_, v)| v).collect::<Vec<Value>>())
    })
    .await;
    match tracks {
        Ok(Ok(tracks)) => Value::Array(tracks),
        Ok(Err(_)) => grant_error(),
        Err(_) => json!({ "success": false, "error": "Could not read local files" }),
    }
}

pub async fn pick_files(ctx: &Arc<Ctx>) -> Value {
    let app = ctx.app.clone();
    let picked = tauri::async_runtime::spawn_blocking(move || {
        app.dialog().file().add_filter("Audio", &AUDIO_EXTS).blocking_pick_files()
    })
    .await
    .ok()
    .flatten();
    let Some(picked) = picked else { return json!([]) };
    let paths = picked.into_iter().filter_map(|p| p.into_path().ok()).collect();
    describe_picked(ctx, paths, false).await
}

async fn describe_picked(ctx: &Arc<Ctx>, paths: Vec<PathBuf>, partial: bool) -> Value {
    let expected = paths.len();
    let result = describe(ctx, paths).await;
    match result {
        Value::Array(tracks) if tracks.is_empty() => {
            json!({ "success": false, "error": "No readable audio files found" })
        }
        Value::Array(tracks) if partial || tracks.len() < expected => {
            json!({ "tracks": tracks, "warning": "Some files were skipped. Check folder access or select smaller folders." })
        }
        other => other,
    }
}

fn walk(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) -> bool {
    if out.len() >= MAX_FOLDER_SCAN_FILES {
        return false;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return false };
    let mut complete = true;
    for entry in rd {
        if out.len() >= MAX_FOLDER_SCAN_FILES {
            return false;
        }
        let Ok((entry, ft)) = entry.and_then(|e| e.file_type().map(|ft| (e, ft))) else {
            complete = false;
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let p = entry.path();
        if ft.is_dir() {
            complete &= depth < 8 && walk(&p, depth + 1, out);
        } else if ft.is_file() && is_audio_file(&p) {
            out.push(p);
        }
    }
    complete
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
    let Ok((files, complete)) = tauri::async_runtime::spawn_blocking(move || {
        let mut files = Vec::new();
        let complete = walk(&dir, 0, &mut files);
        files.sort();
        (files, complete)
    })
    .await
    else {
        return json!({ "success": false, "error": "Could not read local files" });
    };
    describe_picked(ctx, files, !complete).await
}

fn mime_for(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(str::to_lowercase).as_deref() {
        Some("mp3") => "audio/mpeg",
        Some("flac") => "audio/flac",
        Some("wav") => "audio/wav",
        Some("ogg" | "oga" | "opus") => "audio/ogg",
        Some("m4a") => "audio/mp4",
        Some("aac") => "audio/aac",
        Some("weba") => "audio/webm",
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

#[derive(Debug, PartialEq, Eq)]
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
        RangeOutcome::Partial { start, end: total - 1 }
    } else {
        let Ok(start) = s_str.parse::<u64>() else {
            return RangeOutcome::Invalid(total);
        };
        if start >= total {
            return RangeOutcome::Invalid(total);
        }
        let max_end = total - 1;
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
    let range = if is_head { None } else { headers.get(header::RANGE).and_then(|h| h.to_str().ok()) };
    let path_meta = path.clone();
    let total_opt = tauri::async_runtime::spawn_blocking(move || std::fs::metadata(&path_meta).ok().map(|m| m.len()))
        .await
        .ok()
        .flatten();
    let Some(total) = total_opt else {
        return fail(404);
    };

    let (start, end, is_partial) = match parse_byte_range(range, total) {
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
    picked.map_or(Value::Null, |p| file_url(ctx, &p).map(Value::String).unwrap_or_else(|_| grant_error()))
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
    match crate::atomic_write(&path, content.as_bytes()) {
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

#[cfg(test)]
mod tests {
    use super::{MAX_RANGE_CHUNK, RangeOutcome::*, is_audio_file, mime_for, parse_byte_range, save_grants, tag};
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};

    #[test]
    fn reads_mixed_case_audio_tags_without_matching_prefixes() {
        let info = "  TITLES: extras\n   TITLE : Blue: Синий\n ARTIST_SORT: sort\n artist : \n Artist: A\n ALBUM_ARTIST : B";
        assert_eq!(tag(info, "title"), "Blue: Синий");
        assert_eq!(tag(info, "artist"), "A");
        assert_eq!(tag(info, "album"), "");
        assert_eq!(tag(info, "album_artist"), "B");
    }

    #[test]
    fn failed_grants_can_be_retried_and_duplicates_need_no_write() {
        let mut current = HashMap::from([("old".to_string(), PathBuf::from("old.wav"))]);
        let grant = ("new".to_string(), PathBuf::from("new.wav"));
        let denied = save_grants(&mut current, [grant.clone()], |_| Err(std::io::Error::other("full")));
        assert!(denied.is_err());
        assert_eq!(current.len(), 1);
        assert!(!current.contains_key("new"));
        save_grants(&mut current, [grant.clone()], |data| {
            let saved: HashMap<String, PathBuf> = serde_json::from_slice(data).unwrap();
            assert_eq!(saved["new"], Path::new("new.wav"));
            assert_eq!(saved["old"], Path::new("old.wav"));
            Ok(())
        }).unwrap();
        assert_eq!(current.len(), 2);
        save_grants(&mut current, [grant], |_| panic!("unexpected write")).unwrap();
    }

    #[test]
    fn recognizes_shared_library_audio_extensions() {
        for file in ["song.OGA", "song.webm", "song.weba", "song.aac"] {
            assert!(is_audio_file(Path::new(file)));
        }
        assert_eq!(mime_for(Path::new("song.OGA")), "audio/ogg");
        assert_eq!(mime_for(Path::new("song.WEBA")), "audio/webm");
        assert_eq!(mime_for(Path::new("song.aac")), "audio/aac");
        assert!(!is_audio_file(Path::new("other.bin")));
    }

    #[test]
    fn streams_complete_ranges_beyond_the_in_memory_limit() {
        let size = 3 * MAX_RANGE_CHUNK;
        assert_eq!(parse_byte_range(Some("bytes=-4194304"), size), Partial { start: MAX_RANGE_CHUNK, end: size - 1 });
        assert_eq!(parse_byte_range(Some("bytes=6-4194304"), size), Partial { start: 6, end: 4_194_304 });
        assert_eq!(parse_byte_range(Some("bytes=0-"), size), Partial { start: 0, end: size - 1 });
        assert_eq!(parse_byte_range(Some("bytes=9-999999999999999999999999"), 10), Partial { start: 9, end: 9 });
    }

    #[test]
    fn avoids_underflow_and_rejects_impossible_ranges() {
        assert_eq!(parse_byte_range(None, 0), Full(0));
        assert_eq!(parse_byte_range(Some("bytes=0-0"), 0), Invalid(0));
        assert_eq!(parse_byte_range(Some("bytes=-0"), 8), Invalid(8));
        assert_eq!(parse_byte_range(Some("bytes=2-1"), 8), Invalid(8));
        assert_eq!(parse_byte_range(Some("bytes=8-"), 8), Invalid(8));
        assert_eq!(parse_byte_range(Some("bytes=0-1,4-7"), 8), Full(8));
        assert_eq!(parse_byte_range(Some("bytes=-20"), 8), Partial { start: 0, end: 7 });
    }
}
