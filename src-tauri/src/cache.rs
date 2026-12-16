// Disk cache of played tracks: instant replay, offline playback and the "offline library".
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::Ctx;

const EXTS: [&str; 4] = ["m4a", "webm", "opus", "mp3"];
const MAX_BYTES: u64 = 120 * 1024 * 1024;

pub fn dir(ctx: &Ctx) -> PathBuf {
    let d = ctx.data_dir.join("cache");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn load_index(dir: &std::path::Path) -> std::collections::HashMap<String, Value> {
    std::fs::read_to_string(dir.join("index.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_index(ctx: &Ctx) {
    let idx = ctx.cache_index.lock().unwrap();
    let _ = std::fs::write(dir(ctx).join("index.json"), serde_json::to_string(&*idx).unwrap_or_default());
}

fn safe(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect()
}

// Stable cache key: the YouTube video id when there is one, otherwise a hash of the page URL.
pub fn key_for(url: &str) -> String {
    if let Some(i) = url.find("v=") {
        let id: String = url[i + 2..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect();
        if id.len() == 11 {
            return id;
        }
    }
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut h);
    format!("u{:016x}", h.finish())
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
    }
}

async fn store_inner(ctx: &Arc<Ctx>, key: &str, raw_url: &str, max: u64) -> Result<(), String> {
    use std::io::Write;
    let part = dir(ctx).join(format!("{}.part", safe(key)));
    let mut file = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut pos: u64 = 0;
    let mut ext;
    loop {
        let end = pos + 4 * 1024 * 1024 - 1;
        let range_hdr = format!("bytes={pos}-{end}");
        let resp = crate::net::send_public_get(ctx, raw_url, Some(&range_hdr), std::time::Duration::from_secs(45)).await?;
        let status = resp.status().as_u16();
        if status != 206 && status != 200 {
            return Err(format!("HTTP {status}"));
        }
        let ct = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        ext = if ct.contains("webm") { "webm" } else if ct.contains("mpeg") { "mp3" } else if ct.contains("ogg") { "opus" } else { "m4a" };
        let total: u64 = resp
            .headers()
            .get("content-range")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit('/').next())
            .and_then(|t| t.parse().ok())
            .unwrap_or(0);
        let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
        file.write_all(&bytes).map_err(|e| e.to_string())?;
        pos += bytes.len() as u64;
        if status == 200 || total == 0 || pos >= total || bytes.is_empty() {
            break;
        }
        if total > max {
            return Err("too large".into());
        }
    }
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
    let Some((key, path)) = find(ctx, id) else { return false };
    let ok = std::fs::remove_file(path).is_ok();
    ctx.cache_index.lock().unwrap().remove(&key);
    save_index(ctx);
    ok
}

pub fn clear(ctx: &Ctx) {
    if let Ok(rd) = std::fs::read_dir(dir(ctx)) {
        for e in rd.flatten() {
            let _ = std::fs::remove_file(e.path());
        }
    }
    ctx.cache_index.lock().unwrap().clear();
}

#[allow(dead_code)]
pub fn size(ctx: &Ctx) -> u64 {
    std::fs::read_dir(dir(ctx))
        .map(|rd| rd.flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum())
        .unwrap_or(0)
}

pub fn temp_web_size(ctx: &Ctx) -> u64 {
    let dir_bytes = |p: PathBuf| -> u64 {
        std::fs::read_dir(p)
            .map(|rd| rd.flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum())
            .unwrap_or(0)
    };
    let part_bytes: u64 = std::fs::read_dir(dir(ctx))
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("part"))
                .filter_map(|e| e.metadata().ok())
                .map(|m| m.len())
                .sum()
        })
        .unwrap_or(0);
    let cache_json = std::fs::metadata(ctx.data_dir.join("cache.json")).map(|m| m.len()).unwrap_or(0);
    dir_bytes(ctx.data_dir.join("thumbnails")) + part_bytes + cache_json
}

pub fn clear_temp_web(ctx: &Ctx) {
    if let Ok(rd) = std::fs::read_dir(ctx.data_dir.join("thumbnails")) {
        for e in rd.flatten() {
            let _ = std::fs::remove_file(e.path());
        }
    }
    if let Ok(rd) = std::fs::read_dir(dir(ctx)) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) == Some("part") {
                let _ = std::fs::remove_file(p);
            }
        }
    }
    let _ = std::fs::remove_file(ctx.data_dir.join("cache.json"));
}

static THUMB_WRITE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn prune_thumbnails_if_needed(dir: &std::path::Path, max_bytes: u64) {
    let tick = THUMB_WRITE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if tick != 0 && tick % 32 != 0 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<(std::path::PathBuf, u64, std::time::SystemTime)> = Vec::new();
    let mut total: u64 = 0;
    for e in rd.flatten() {
        let Ok(meta) = e.metadata() else { continue };
        if !meta.is_file() {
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
    let _ = std::fs::write(analysis_path(ctx), Value::Object(all).to_string());
}
