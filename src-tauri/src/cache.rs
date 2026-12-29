// Disk cache of played tracks: instant replay, offline playback and the "offline library".
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};

use crate::Ctx;

const EXTS: [&str; 7] = ["m4a", "webm", "opus", "mp3", "flac", "wav", "aac"];
const MAX_BYTES: u64 = 512 * 1024 * 1024;
const RANGE_CHUNK: u64 = 4 * 1024 * 1024;

pub fn dir(ctx: &Ctx) -> PathBuf {
    let d = ctx.data_dir.join("cache");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn load_index(dir: &std::path::Path) -> std::io::Result<std::collections::HashMap<String, Value>> {
    match std::fs::read(dir.join("index.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(std::io::Error::other),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Default::default()),
        Err(e) => Err(e),
    }
}

fn save_index(ctx: &Ctx, idx: &HashMap<String, Value>) -> bool {
    if ctx.cache_index_read_only {
        return false;
    }
    // Callers hold the index lock through the write and any rollback.
    let Ok(bytes) = serde_json::to_vec(idx) else { return false };
    crate::atomic_write(&dir(ctx).join("index.json"), &bytes).is_ok()
}

pub fn is_windows_reserved_stem(s: &str) -> bool {
    matches!(
        s.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn safe(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if cleaned.is_empty() || is_windows_reserved_stem(&cleaned) {
        format!("h_{}", crate::sha256_hex16(s))
    } else {
        cleaned
    }
}

fn is_yt_video_id(s: &str) -> bool {
    crate::ytm::valid_video_id(s)
}

// Stable cache key: the YouTube video id when there is one, otherwise a deterministic SHA-256 prefix of the page URL.
pub fn key_for(url: &str) -> String {
    if let Ok(parsed) = reqwest::Url::parse(url) {
        if let Some((_, v)) = parsed.query_pairs().find(|(k, _)| k == "v")
            && is_yt_video_id(&v)
        {
            return v.into_owned();
        }
        let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
        if host == "youtu.be"
            && let Some(seg) = parsed.path_segments().and_then(|mut s| s.next())
            && is_yt_video_id(seg)
        {
            return seg.to_string();
        }
        if (host == "youtube.com" || host.ends_with(".youtube.com"))
            && let Some(rest) = parsed.path().strip_prefix("/shorts/")
        {
            let seg = rest.split('/').next().unwrap_or("");
            if is_yt_video_id(seg) {
                return seg.to_string();
            }
        }
    }
    format!("u{}", crate::sha256_hex16(url))
}

pub fn file_for(ctx: &Ctx, key: &str) -> Option<PathBuf> {
    let d = dir(ctx);
    let key = safe(key);
    EXTS.iter().map(|e| d.join(format!("{key}.{e}")))
        .find(|p| p.symlink_metadata().is_ok_and(|m| m.is_file() && m.len() > 0))
}

fn norm_meta(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

// Finds a cached file by cache key or by the track id the interface uses.
pub fn find(ctx: &Ctx, id: &str) -> Option<(String, PathBuf)> {
    let id = id.trim();
    if id.is_empty() {
        return None;
    }
    if safe(id) == id && let Some(p) = file_for(ctx, id) {
        return Some((id.to_string(), p));
    }
    let keys: Vec<_> = ctx
        .cache_index
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, m)| m.get("id").and_then(Value::as_str) == Some(id))
        .map(|(k, _)| k.clone()).collect();
    keys.into_iter().find_map(|key| file_for(ctx, &key).map(|p| (key, p)))
}

fn metadata_matches(meta: &Value, artist: &str, title: &str, duration: f64) -> bool {
    if artist.is_empty() || artist == "unknownartist" || title.is_empty()
        || meta.get("podcast").and_then(Value::as_bool) == Some(true)
        || meta.get("platform").and_then(Value::as_str) == Some("tiktok")
    {
        return false;
    }
    let stored_duration = meta.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
    (duration <= 0.0 || stored_duration <= 0.0 || (duration - stored_duration).abs() <= 4.0)
        && norm_meta(meta.get("title").and_then(Value::as_str).unwrap_or("")) == title
        && norm_meta(meta.get("artist").and_then(Value::as_str).unwrap_or("")) == artist
}

// Use metadata across catalogs only when one recording fits.
pub fn find_by_meta(ctx: &Ctx, artist: &str, title: &str, duration: f64) -> Option<(String, PathBuf)> {
    let want_title = norm_meta(title);
    let want_artist = norm_meta(artist);
    if want_title.is_empty() || want_artist.is_empty() {
        return None;
    }
    let candidates: Vec<String> = {
        let idx = ctx.cache_index.lock().unwrap();
        idx.iter()
            .filter(|(_, m)| metadata_matches(m, &want_artist, &want_title, duration))
            .map(|(k, _)| k.clone())
            .collect()
    };
    let mut existing = candidates.into_iter().filter_map(|key| file_for(ctx, &key).map(|p| (key, p)));
    let first = existing.next()?;
    existing.next().is_none().then_some(first)
}

pub fn remember(ctx: &Ctx, key: &str, mut meta: Value) -> bool {
    let mut idx = ctx.cache_index.lock().unwrap();
    meta["lastPlayed"] = json!(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64));
    let previous = idx.insert(key.to_string(), meta);
    if save_index(ctx, &idx) {
        return true;
    }
    if let Some(old) = previous {
        idx.insert(key.to_string(), old);
    } else {
        idx.remove(key);
    }
    false
}

pub fn is_caching(ctx: &Ctx, key: &str) -> bool {
    ctx.caching.lock().unwrap().contains(key)
}

// Downloads the resolved audio stream into the cache (background, best effort).
pub fn store(ctx: Arc<Ctx>, key: String, raw_url: String, meta: Value) -> bool {
    store_limited(ctx, key, raw_url, meta, MAX_BYTES)
}

pub fn store_limited(ctx: Arc<Ctx>, key: String, raw_url: String, meta: Value, max: u64) -> bool {
    // Make the job visible before the renderer can poll its status.
    {
        let mut active = ctx.caching.lock().unwrap();
        if active.contains(&key) || file_for(&ctx, &key).is_some() {
            return true;
        }
        if !remember(&ctx, &key, meta) {
            return false;
        }
        active.insert(key.clone());
    }
    struct CachingGuard {
        ctx: Arc<Ctx>,
        key: String,
    }
    impl Drop for CachingGuard {
        fn drop(&mut self) {
            self.ctx.caching.lock().unwrap().remove(&self.key);
        }
    }
    let guard = CachingGuard { ctx: ctx.clone(), key: key.clone() };
    tauri::async_runtime::spawn(async move {
        let _guard = guard;
        if store_inner(&ctx, &key, &raw_url, max).await.is_err() {
            let _ = std::fs::remove_file(dir(&ctx).join(format!("{}.part", safe(&key))));
            if file_for(&ctx, &key).is_none() {
                let mut idx = ctx.cache_index.lock().unwrap();
                idx.remove(&key);
                save_index(&ctx, &idx);
            }
        }
    });
    true
}

fn download_range(value: &str, start: u64, end: u64, known: Option<u64>) -> Option<(u64, Option<u64>)> {
    let (unit, part) = value.trim().split_once(' ')?;
    if !unit.eq_ignore_ascii_case("bytes") { return None; }
    let (span, size) = part.split_once('/')?;
    let (first, last) = span.split_once('-')?;
    let last: u64 = last.parse().ok()?;
    if first.parse::<u64>().ok()? != start || last < start || last > end { return None; }
    let total = if size == "*" { known } else { Some(size.parse::<u64>().ok()?) };
    if total.is_some_and(|n| last >= n) || (known.is_some() && known != total) { return None; }
    Some((last.checked_sub(start)?.checked_add(1)?, total))
}

fn audio_extension(content_type: &str) -> Option<&'static str> {
    let essence = content_type.split(';').next()?.trim().to_ascii_lowercase();
    match essence.as_str() {
        "audio/webm" | "video/webm" => Some("webm"),
        "audio/mpeg" | "audio/mp3" => Some("mp3"),
        "audio/ogg" | "video/ogg" | "audio/opus" | "application/ogg" => Some("opus"),
        "audio/flac" | "audio/x-flac" => Some("flac"),
        "audio/wav" | "audio/x-wav" | "audio/wave" => Some("wav"),
        "audio/aac" | "audio/aacp" => Some("aac"),
        "audio/mp4" | "video/mp4" | "audio/x-m4a" | "audio/m4a"
            | "application/octet-stream" | "binary/octet-stream" | "" => Some("m4a"),
        _ => None,
    }
}

async fn store_inner(ctx: &Arc<Ctx>, key: &str, raw_url: &str, max: u64) -> Result<(), String> {
    use std::io::Write;
    let part = dir(ctx).join(format!("{}.part", safe(key)));
    let mut file = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut pos: u64 = 0;
    let mut known_total = None;
    let mut ext = None;
    loop {
        let end = pos + RANGE_CHUNK - 1;
        let range_hdr = format!("bytes={pos}-{end}");
        let mut resp = crate::net::send_public_get(ctx, raw_url, Some(&range_hdr), std::time::Duration::from_secs(45)).await?;
        let status = resp.status().as_u16();
        let range = resp.headers().get("content-range").and_then(|h| h.to_str().ok()).unwrap_or("");
        let expected = match status {
            200 if pos == 0 => resp.content_length(),
            206 => {
                let (len, total) = download_range(range, pos, end, known_total).ok_or("invalid audio range")?;
                known_total = total;
                Some(len)
            }
            416 if pos > 0 && known_total.is_none() && range == format!("bytes */{pos}") => break,
            _ => return Err(format!("unexpected audio response: HTTP {status}")),
        };
        let ct = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("");
        let chunk_ext = audio_extension(ct).ok_or("expected audio")?;
        if ext.is_some_and(|previous| previous != chunk_ext) {
            return Err("audio format changed".into());
        }
        ext = Some(chunk_ext);
        if known_total.is_some_and(|n| n > max) || expected.is_some_and(|n| pos.saturating_add(n) > max) {
            return Err("too large".into());
        }
        let start = pos;
        while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
            pos += chunk.len() as u64;
            if pos > max || expected.is_some_and(|n| pos - start > n) {
                return Err("too large".into());
            }
            file.write_all(&chunk).map_err(|e| e.to_string())?;
        }
        if pos == start || expected.is_some_and(|n| pos - start != n) {
            return Err("incomplete stream".into());
        }
        if status == 200 || known_total == Some(pos) { break; }
    }
    let ext = ext.ok_or("empty stream")?;
    file.flush().map_err(|e| e.to_string())?;
    drop(file);
    std::fs::rename(&part, dir(ctx).join(format!("{}.{ext}", safe(key)))).map_err(|e| e.to_string())
}

// Offline library: music by default, or only downloaded podcast episodes when `podcasts` is set.
pub fn library(ctx: &Ctx, podcasts: bool) -> Value {
    let d = dir(ctx);
    let idx = ctx.cache_index.lock().unwrap().clone();
    let analyses = analysis_all(ctx);
    let mut total = 0u64;
    let mut tracks = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&d) {
        for e in rd.flatten() {
            let p = e.path();
            let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_string();
            if !EXTS.contains(&ext.as_str()) {
                continue;
            }
            let key = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let Ok(info) = e.metadata() else { continue };
            if !info.is_file() || info.len() == 0 { continue; }
            let size = info.len();
            let m = idx.get(&key).cloned().unwrap_or_else(|| json!({}));
            let is_pod = m.get("podcast").and_then(Value::as_bool).unwrap_or(false);
            if is_pod != podcasts {
                continue;
            }
            total += size;
            let s = |k: &str| m.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            tracks.push(json!({
                "url": s("url"), "isPodcast": is_pod, "album": s("album"),
                "id": if s("id").is_empty() { key.clone() } else { s("id") },
                "cleanId": key,
                "isCached": true,
                "title": if s("title").is_empty() { key.clone() } else { s("title") },
                "artist": if s("artist").is_empty() { "Unknown artist".to_string() } else { s("artist") },
                "duration": m.get("duration").cloned().unwrap_or(json!(0)),
                "thumbnail": s("thumbnail"), "localThumbnail": s("thumbnail"),
                "platform": if s("platform").is_empty() { "youtube".to_string() } else { s("platform") },
                "fileSize": size,
                "lastPlayed": m.get("lastPlayed").cloned().unwrap_or(json!(0)),
                "analysis": analyses.get(&safe(&key)).cloned().unwrap_or(Value::Null)
            }));
        }
    }
    json!({ "success": true, "count": tracks.len(), "totalBytes": total, "tracks": tracks })
}

// Commit the index first. A failed write must never cost a user the audio itself.
fn remove_indexed_files(
    idx: &mut HashMap<String, Value>,
    targets: Vec<(String, PathBuf)>,
    commit: impl Fn(&HashMap<String, Value>) -> bool,
    unlink: impl Fn(&Path) -> std::io::Result<()>,
) -> bool {
    if targets.is_empty() {
        return true;
    }
    let mut previous = HashMap::new();
    for (key, _) in &targets {
        if let Some(old) = idx.remove(key) {
            previous.insert(key.clone(), old);
        }
    }
    if !commit(idx) {
        idx.extend(previous);
        return false;
    }
    let mut ok = true;
    for (key, path) in targets {
        if unlink(&path).is_err() {
            if let Some(old) = previous.remove(&key) {
                idx.insert(key, old);
            }
            ok = false;
        }
    }
    if !ok {
        commit(idx);
    }
    ok
}

pub fn delete(ctx: &Ctx, id: &str) -> bool {
    if ctx.cache_index_read_only {
        return false;
    }
    let Some((key, path)) = find(ctx, id) else { return false };
    let active = ctx.caching.lock().unwrap();
    if active.contains(&key) {
        return false;
    }
    let mut idx = ctx.cache_index.lock().unwrap();
    remove_indexed_files(&mut idx, vec![(key, path)], |next| save_index(ctx, next), |p| std::fs::remove_file(p))
}

fn can_clear(key: &str, meta: Option<&Value>, include_tiktok: bool) -> bool {
    let podcast = meta.and_then(|m| m.get("podcast")).and_then(Value::as_bool) == Some(true);
    let tiktok = key.starts_with("tt_") || meta.and_then(|m| m.get("platform")).and_then(Value::as_str) == Some("tiktok");
    !podcast && (!tiktok || include_tiktok)
}

pub fn clear(ctx: &Ctx, include_tiktok: bool) -> bool {
    if ctx.cache_index_read_only {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(dir(ctx)) else { return false };
    let mut ok = true;
    let active = ctx.caching.lock().unwrap();
    let mut idx = ctx.cache_index.lock().unwrap();
    let mut targets = Vec::new();
    for entry in entries {
        let Ok(entry) = entry else { ok = false; continue };
        let path = entry.path();
        let Some((stem, ext)) = path.file_name().and_then(|v| v.to_str()).and_then(|v| v.rsplit_once('.')) else { continue };
        if !EXTS.contains(&ext) || safe(stem) != stem || active.contains(stem)
            || (!idx.contains_key(stem) && !stem.starts_with("tt_"))
            || !can_clear(stem, idx.get(stem), include_tiktok)
        {
            continue;
        }
        targets.push((stem.to_string(), path));
    }
    remove_indexed_files(&mut idx, targets, |next| save_index(ctx, next), |p| std::fs::remove_file(p)) && ok
}

fn inactive_part_bytes(ctx: &Ctx) -> u64 {
    let active: std::collections::HashSet<String> =
        ctx.caching.lock().unwrap().iter().map(|k| safe(k)).collect();
    std::fs::read_dir(dir(ctx))
        .map(|rd| {
            rd.flatten()
                .filter(|e| {
                    let p = e.path();
                    let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                    p.extension().and_then(|x| x.to_str()) == Some("part") && !active.contains(&stem)
                })
                .filter_map(|e| e.metadata().ok())
                .map(|m| m.len())
                .sum()
        })
        .unwrap_or(0)
}

/// Size of temporary art / media cache (`thumbnails/` + stale `.part` stream downloads).
pub fn audio_art_temp_size(ctx: &Ctx) -> u64 {
    let thumb_bytes: u64 = std::fs::read_dir(ctx.data_dir.join("thumbnails"))
        .map(|rd| rd.flatten().filter(|e| is_thumbnail(&e.path())).filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum())
        .unwrap_or(0);
    thumb_bytes + inactive_part_bytes(ctx)
}

/// Size of temporary web/feed metadata cache (`cache.json`).
pub fn temp_web_size(ctx: &Ctx) -> u64 {
    std::fs::metadata(ctx.data_dir.join("cache.json"))
        .map(|m| m.len())
        .unwrap_or(0)
}

fn is_thumbnail(path: &std::path::Path) -> bool {
    path.file_name().and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix("proxy-")?.strip_suffix(".img"))
        .is_some_and(|id| id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub fn clear_temp_web(ctx: &Ctx) -> bool {
    let mut ok = true;
    match std::fs::read_dir(ctx.data_dir.join("thumbnails")) {
        Ok(entries) => for entry in entries {
            let Ok(e) = entry else { ok = false; continue };
            if is_thumbnail(&e.path()) {
                ok &= std::fs::remove_file(e.path()).is_ok();
            }
        },
        Err(e) => ok = e.kind() == std::io::ErrorKind::NotFound,
    }
    let active = ctx.caching.lock().unwrap();
    if let Ok(rd) = std::fs::read_dir(dir(ctx)) {
        for entry in rd {
            let Ok(e) = entry else { ok = false; continue };
            let p = e.path();
            let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            if p.extension().and_then(|x| x.to_str()) == Some("part") && safe(&stem) == stem && !active.contains(&stem) {
                ok &= std::fs::remove_file(p).is_ok();
            }
        }
    } else {
        ok = false;
    }
    drop(active);
    let _lock = ctx.cache_file_lock.lock().unwrap();
    if let Err(e) = std::fs::remove_file(ctx.data_dir.join("cache.json")) {
        ok &= e.kind() == std::io::ErrorKind::NotFound;
    }
    ok
}

static THUMB_WRITE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn prune_thumbnails_if_needed(dir: &std::path::Path, max_bytes: u64) {
    let tick = THUMB_WRITE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if tick != 0 && !tick.is_multiple_of(32) {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<(std::path::PathBuf, u64, std::time::SystemTime)> = Vec::new();
    let mut total: u64 = 0;
    for e in rd.flatten() {
        let Ok(meta) = e.metadata() else { continue };
        if !meta.is_file() || !is_thumbnail(&e.path()) {
            continue;
        }
        let len = meta.len();
        let mtime = meta.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        total = total.saturating_add(len);
        entries.push((e.path(), len, mtime));
    }
    if total <= max_bytes {
        return;
    }
    let target = (max_bytes * 4) / 5;
    entries.sort_by_key(|(_, _, t)| *t);
    for (path, len, _) in entries {
        if total <= target {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
        }
    }
}

// Audio analysis (tempo, key...) is computed by the interface; it is only stored here.
fn analysis_path(ctx: &Ctx) -> PathBuf {
    ctx.data_dir.join("analysis.json")
}

fn analysis_all(ctx: &Ctx) -> serde_json::Map<String, Value> {
    std::fs::read_to_string(analysis_path(ctx))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

pub fn analysis_get(ctx: &Ctx, id: &str) -> Value {
    let _lock = ctx.analysis_lock.lock().unwrap();
    analysis_all(ctx).get(&safe(id)).cloned().unwrap_or(Value::Null)
}

pub fn analysis_set(ctx: &Ctx, id: &str, analysis: Value) {
    let _lock = ctx.analysis_lock.lock().unwrap();
    let mut all = analysis_all(ctx);
    all.insert(safe(id), analysis);
    let _ = crate::atomic_write(&analysis_path(ctx), Value::Object(all).to_string().as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_accepts_only_contiguous_ranges_of_one_stream() {
        assert_eq!(download_range("bytes 0-9/23", 0, 9, None), Some((10, Some(23))));
        assert_eq!(download_range("bytes 10-19/*", 10, 19, Some(23)), Some((10, Some(23))));
        assert_eq!(download_range("bytes 20-22/23", 20, 29, Some(23)), Some((3, Some(23))));
        for value in ["bytes 0-9/23", "bytes 11-19/23", "bytes 10-22/23", "bytes 10-19/22",
                      "bytes 10-9/23", "items 10-19/23", "bytes */23", ""] {
            assert_eq!(download_range(value, 10, 19, Some(23)), None);
        }
        assert_eq!(download_range("bytes 0-10/10", 0, 10, None), None);
        assert_eq!(audio_extension("audio/webm; codecs=opus"), Some("webm"));
        assert_eq!(audio_extension("audio/mpeg"), Some("mp3"));
        assert_eq!(audio_extension("audio/flac"), Some("flac"));
        for invalid in ["text/html", "application/json", "application/vnd.apple.mpegurl", "text/plain"] {
            assert_eq!(audio_extension(invalid), None);
        }
    }

    #[test]
    fn failed_index_write_keeps_audio_and_failed_file_removal_restores_metadata() {
        let mut idx = HashMap::from([("one".to_string(), json!(1)), ("two".to_string(), json!(2))]);
        let targets = vec![("one".to_string(), PathBuf::from("one")), ("two".to_string(), PathBuf::from("two"))];
        assert!(!remove_indexed_files(&mut idx, targets.clone(), |_| false, |_| panic!("unexpected removal")));
        assert_eq!(idx.len(), 2);
        assert!(!remove_indexed_files(&mut idx, targets, |_| true, |path| {
            if path == Path::new("two") { Err(std::io::ErrorKind::PermissionDenied.into()) } else { Ok(()) }
        }));
        assert_eq!(idx.len(), 1);
        assert_eq!(idx["two"], 2);
    }

    #[test]
    fn clearing_music_protects_podcasts_and_requires_explicit_tiktok_consent() {
        assert!(can_clear("song", None, false));
        assert!(!can_clear("tt_1234", None, false));
        assert!(can_clear("tt_1234", None, true));
        assert!(!can_clear("legacy", Some(&json!({"platform":"tiktok"})), false));
        for consent in [false, true] {
            assert!(!can_clear("episode", Some(&json!({"podcast":true})), consent));
        }
    }

    #[test]
    fn metadata_requires_an_actual_artist_and_the_correct_recording() {
        let mut meta = json!({"title":"One!", "artist":"Anna", "duration":146});
        assert!(metadata_matches(&meta, "anna", "one", 149.0));
        assert!(!metadata_matches(&meta, "anna", "one", 210.0));
        assert!(!metadata_matches(&meta, "ann", "one", 146.0));
        meta["artist"] = json!("");
        assert!(!metadata_matches(&meta, "anna", "one", 146.0));
        meta["artist"] = json!("Unknown artist");
        assert!(!metadata_matches(&meta, "unknownartist", "one", 146.0));
        meta["artist"] = json!("Anna");
        meta["podcast"] = json!(true);
        assert!(!metadata_matches(&meta, "anna", "one", 146.0));
    }

    #[test]
    fn thumbnail_cleanup_only_matches_completed_jeem_images() {
        assert!(is_thumbnail(std::path::Path::new("proxy-1234abcd1234abcd.img")));
        assert!(!is_thumbnail(std::path::Path::new("cover.jpg")));
        assert!(!is_thumbnail(std::path::Path::new("proxy-1234abcd1234abcd.img.tmp-1-2")));
        assert!(!is_thumbnail(std::path::Path::new("proxy-123.img")));
    }

    #[test]
    fn key_for_extracts_exact_youtube_ids_and_hashes_other_urls_deterministically() {
        assert_eq!(key_for("https://www.youtube.com/watch?v=dQw4w9WgXcQ"), "dQw4w9WgXcQ");
        assert_eq!(
            key_for("https://www.youtube.com/watch?prev=12345678901&v=dQw4w9WgXcQ"),
            "dQw4w9WgXcQ"
        );
        assert_eq!(key_for("https://youtu.be/dQw4w9WgXcQ?si=abc"), "dQw4w9WgXcQ");
        assert_eq!(key_for("https://www.youtube.com/shorts/dQw4w9WgXcQ"), "dQw4w9WgXcQ");
        let sc = key_for("https://soundcloud.com/artist/track");
        assert!(sc.starts_with('u') && sc.len() == 17);
        assert_eq!(sc, key_for("https://soundcloud.com/artist/track"));
    }

    #[test]
    fn safe_avoids_empty_non_ascii_and_windows_device_names() {
        assert!(safe("трек").starts_with("h_"));
        assert!(safe("CON").starts_with("h_"));
        assert!(safe("nul").starts_with("h_"));
        assert_eq!(safe("abc_123-xyz"), "abc_123-xyz");
    }
}
