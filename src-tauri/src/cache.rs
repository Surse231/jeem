// Disk cache of played tracks: instant replay, offline playback and the "offline library".
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::Ctx;

const EXTS: [&str; 4] = ["m4a", "webm", "opus", "mp3"];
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

fn save_index(ctx: &Ctx) -> bool {
    if ctx.cache_index_read_only {
        return false;
    }
    // Keep the lock until the write commits to prevent a stale snapshot winning a race.
    let idx = ctx.cache_index.lock().unwrap();
    let Ok(bytes) = serde_json::to_vec(&*idx) else { return false };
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
    EXTS.iter().map(|e| d.join(format!("{key}.{e}"))).find(|p| p.is_file())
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
    if let Some(p) = file_for(ctx, id) {
        return Some((safe(id), p));
    }
    let key = ctx
        .cache_index
        .lock()
        .unwrap()
        .iter()
        .find(|(_, m)| m.get("id").and_then(Value::as_str) == Some(id))
        .map(|(k, _)| k.clone())?;
    file_for(ctx, &key).map(|p| (key, p))
}

// Finds a cached file by normalized artist + title when track ids differ (e.g. Deezer vs YouTube).
pub fn find_by_meta(ctx: &Ctx, artist: &str, title: &str) -> Option<(String, PathBuf)> {
    let want_title = norm_meta(title);
    let want_artist = norm_meta(artist);
    if want_title.is_empty() || want_artist.is_empty() {
        return None;
    }
    let candidates: Vec<String> = {
        let idx = ctx.cache_index.lock().unwrap();
        idx.iter()
            .filter_map(|(k, m)| {
                let mt = norm_meta(m.get("title").and_then(Value::as_str).unwrap_or(""));
                let ma = norm_meta(m.get("artist").and_then(Value::as_str).unwrap_or(""));
                if mt == want_title && (ma == want_artist || ma.contains(&want_artist) || want_artist.contains(&ma)) {
                    Some(k.clone())
                } else {
                    None
                }
            })
            .collect()
    };
    for key in candidates {
        if let Some(p) = file_for(ctx, &key) {
            return Some((key, p));
        }
    }
    None
}

pub fn remember(ctx: &Ctx, key: &str, meta: Value) {
    {
        let mut idx = ctx.cache_index.lock().unwrap();
        let mut m = meta;
        m["lastPlayed"] = json!(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64));
        idx.insert(key.to_string(), m);
    }
    save_index(ctx);
}

pub fn is_caching(ctx: &Ctx, key: &str) -> bool {
    ctx.caching.lock().unwrap().contains(key)
}

// Downloads the resolved audio stream into the cache (background, best effort).
pub async fn store(ctx: Arc<Ctx>, key: String, raw_url: String) {
    store_limited(ctx, key, raw_url, MAX_BYTES).await;
}

pub async fn store_limited(ctx: Arc<Ctx>, key: String, raw_url: String, max: u64) {
    if file_for(&ctx, &key).is_some() || !ctx.caching.lock().unwrap().insert(key.clone()) {
        return;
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
    let _guard = CachingGuard { ctx: ctx.clone(), key: key.clone() };
    let result = store_inner(&ctx, &key, &raw_url, max).await;
    if result.is_err() {
        let _ = std::fs::remove_file(dir(&ctx).join(format!("{}.part", safe(&key))));
        if file_for(&ctx, &key).is_none() {
            ctx.cache_index.lock().unwrap().remove(&key);
            save_index(&ctx);
        }
    }
}

async fn store_inner(ctx: &Arc<Ctx>, key: &str, raw_url: &str, max: u64) -> Result<(), String> {
    use std::io::Write;
    let part = dir(ctx).join(format!("{}.part", safe(key)));
    let mut file = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut pos: u64 = 0;
    let mut known_total: u64 = 0;
    let mut ext = "m4a";
    loop {
        let end = pos + RANGE_CHUNK - 1;
        let range_hdr = format!("bytes={pos}-{end}");
        let mut resp = crate::net::send_public_get(ctx, raw_url, Some(&range_hdr), std::time::Duration::from_secs(45)).await?;
        let status = resp.status().as_u16();
        if status == 416 && pos > 0 {
            break;
        }
        if status != 206 && status != 200 {
            return Err(format!("HTTP {status}"));
        }
        let ct = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        ext = if ct.contains("webm") {
            "webm"
        } else if ct.contains("mpeg") {
            "mp3"
        } else if ct.contains("ogg") || ct.contains("opus") {
            "opus"
        } else {
            "m4a"
        };
        let total: u64 = resp
            .headers()
            .get("content-range")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit('/').next())
            .and_then(|t| t.parse().ok())
            .unwrap_or(0);
        if total > 0 {
            known_total = total;
        }
        if known_total > max || resp.content_length().is_some_and(|cl| pos.saturating_add(cl) > max) {
            return Err("too large".into());
        }
        let mut chunk_bytes: u64 = 0;
        while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
            if pos.saturating_add(chunk.len() as u64) > max {
                return Err("too large".into());
            }
            file.write_all(&chunk).map_err(|e| e.to_string())?;
            pos += chunk.len() as u64;
            chunk_bytes += chunk.len() as u64;
        }
        if status == 200 || chunk_bytes == 0 {
            break;
        }
        if known_total > 0 && pos >= known_total {
            break;
        }
        if known_total == 0 && chunk_bytes < RANGE_CHUNK {
            break;
        }
    }
    if pos == 0 || (known_total > 0 && pos < known_total) {
        return Err("incomplete stream".into());
    }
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
            let size = e.metadata().map(|m| m.len()).unwrap_or(0);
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

pub fn delete(ctx: &Ctx, id: &str) -> bool {
    if ctx.cache_index_read_only {
        return false;
    }
    let Some((key, path)) = find(ctx, id) else { return false };
    if is_caching(ctx, &key) || std::fs::remove_file(path).is_err() {
        return false;
    }
    ctx.cache_index.lock().unwrap().remove(&key);
    save_index(ctx)
}

pub fn clear(ctx: &Ctx) -> bool {
    if ctx.cache_index_read_only {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(dir(ctx)) else { return false };
    let mut ok = true;
    let active = ctx.caching.lock().unwrap();
    let mut idx = ctx.cache_index.lock().unwrap();
    let mut removed = std::collections::HashSet::new();
    let mut failed = std::collections::HashSet::new();
    for entry in entries {
        let Ok(entry) = entry else { ok = false; continue };
        let path = entry.path();
        let Some((stem, ext)) = path.file_name().and_then(|v| v.to_str()).and_then(|v| v.rsplit_once('.')) else { continue };
        if !EXTS.contains(&ext) || safe(stem) != stem || active.contains(stem)
            || idx.get(stem).and_then(|m| m.get("podcast")).and_then(Value::as_bool) == Some(true)
        {
            continue;
        }
        if std::fs::remove_file(&path).is_ok() {
            removed.insert(stem.to_string());
        } else {
            failed.insert(stem.to_string());
            ok = false;
        }
    }
    for stem in removed.difference(&failed) {
        idx.remove(stem);
    }
    drop(idx);
    drop(active);
    save_index(ctx) && ok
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
