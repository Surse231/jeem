// Imported audio library: files copied into the app folder and listed by the interface.
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Map, Value, json};
use tauri_plugin_dialog::DialogExt;

use crate::Ctx;

const EXTS: [&str; 10] = ["mp3", "wav", "flac", "opus", "ogg", "oga", "m4a", "aac", "webm", "weba"];

pub fn dir(ctx: &Ctx) -> PathBuf {
    let d = ctx.data_dir.join("library");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn load(ctx: &Ctx) -> std::io::Result<Map<String, Value>> {
    match std::fs::read(dir(ctx).join("index.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(std::io::Error::other),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Map::new()),
        Err(e) => Err(e),
    }
}

fn save(ctx: &Ctx, idx: &Map<String, Value>) -> std::io::Result<()> {
    let data = serde_json::to_vec(idx).map_err(std::io::Error::other)?;
    crate::atomic_write(&dir(ctx).join("index.json"), &data)
}

fn index_error() -> Value {
    json!({ "success": false, "error": "Could not read or save the library index" })
}

fn valid_file(f: &str) -> bool {
    // local_<12 hex>.<ext>
    let Some(rest) = f.strip_prefix("local_") else { return false };
    let Some((id, ext)) = rest.split_once('.') else { return false };
    id.len() == 12 && id.chars().all(|c| c.is_ascii_hexdigit()) && EXTS.contains(&ext.to_ascii_lowercase().as_str())
}

fn belongs_to(id: &str, file: &str) -> bool {
    valid_file(file) && file.split_once('.').is_some_and(|(stem, _)| stem == id)
}

fn short_hash(s: &str) -> String {
    crate::sha256_hex16(s)[..12].to_string()
}

pub async fn import_files(ctx: &Arc<Ctx>) -> Value {
    let app = ctx.app.clone();
    let picked = tauri::async_runtime::spawn_blocking(move || app.dialog().file().add_filter("Audio", &EXTS).blocking_pick_files())
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
    let ctx2 = ctx.clone();
    let out = tauri::async_runtime::spawn_blocking(move || {
        let _lock = ctx2.library_lock.lock().unwrap();
        let d = dir(&ctx2);
        let mut out = Vec::new();
        for p in picked.into_iter().filter_map(|p| p.into_path().ok()) {
            let Ok(meta) = std::fs::metadata(&p) else { continue };
            let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            if !EXTS.contains(&ext.as_str()) {
                continue;
            }
            let canon = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            let id = format!("local_{}", short_hash(&format!("{}:{}:{mtime}", canon.to_string_lossy(), meta.len())));
            let file = format!("{id}.{ext}");
            if !valid_file(&file) {
                continue;
            }
            if !d.join(&file).exists() && std::fs::copy(&p, d.join(&file)).is_err() {
                continue;
            }
            let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            out.push(json!({ "id": id, "file": file, "ext": ext, "name": stem }));
        }
        out
    })
    .await
    .unwrap_or_default();
    Value::Array(out)
}

pub fn add(ctx: &Ctx, body: &Value) -> Value {
    let _lock = ctx.library_lock.lock().unwrap();
    let Ok(mut idx) = load(ctx) else { return index_error() };
    let d = dir(ctx);
    let mut count = 0;
    for item in body.get("items").and_then(Value::as_array).into_iter().flatten() {
        let id = item.get("id").and_then(Value::as_str).unwrap_or("");
        let file = item.get("file").and_then(Value::as_str).unwrap_or("");
        if !belongs_to(id, file) || !d.join(file).symlink_metadata().is_ok_and(|m| m.is_file()) {
            continue;
        }
        let raw = item.get("name").and_then(Value::as_str).unwrap_or("").trim().to_string();
        let trimmed = raw.trim_start_matches(|c: char| c.is_ascii_digit()).trim_start_matches(['.', ' ', '-']).trim().to_string();
        let clean = if trimmed.is_empty() { if raw.is_empty() { "Untitled".to_string() } else { raw.clone() } } else { trimmed };
        let (artist, title) = match clean.split_once(" - ") {
            Some((a, t)) if !a.trim().is_empty() && !t.trim().is_empty() => (a.trim().to_string(), t.trim().to_string()),
            _ => ("Unknown artist".to_string(), clean.clone()),
        };
        let ext = item.get("ext").and_then(Value::as_str).map(String::from).unwrap_or_else(|| file.rsplit('.').next().unwrap_or("").to_string());
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_millis() as u64);
        idx.insert(id.to_string(), json!({ "id": id, "file": file, "ext": ext, "title": title, "artist": artist, "duration": 0, "addedAt": now }));
        count += 1;
    }
    if count > 0 && save(ctx, &idx).is_err() {
        return index_error();
    }
    json!({ "success": true, "count": count })
}

pub fn update(ctx: &Ctx, body: &Value) -> Value {
    let _lock = ctx.library_lock.lock().unwrap();
    let Ok(mut idx) = load(ctx) else { return index_error() };
    let id = body.get("id").and_then(Value::as_str).unwrap_or("");
    let Some(item) = idx.get_mut(id).and_then(Value::as_object_mut) else { return json!({ "success": false }) };
    let Some(dur) = body.get("duration").and_then(Value::as_f64).filter(|&d| d >= 0.0) else {
        return json!({ "success": false });
    };
    if item.get("duration").and_then(Value::as_f64) != Some(dur) {
        item.insert("duration".into(), json!(dur));
        if save(ctx, &idx).is_err() {
            return index_error();
        }
    }
    json!({ "success": true })
}

pub fn list(ctx: &Ctx) -> Value {
    let items: Vec<Value> = {
        let _lock = ctx.library_lock.lock().unwrap();
        let Ok(idx) = load(ctx) else { return index_error() };
        idx.into_values().collect()
    };
    let mut items = items;
    items.sort_by_key(|i| std::cmp::Reverse(i.get("addedAt").and_then(Value::as_u64).unwrap_or(0)));
    Value::Array(
        items
            .iter()
            .map(|i| {
                json!({
                    "id": i.get("id"), "platform": "local", "title": i.get("title"), "artist": i.get("artist"),
                    "duration": i.get("duration").and_then(Value::as_f64).unwrap_or(0.0), "thumbnail": ""
                })
            })
            .collect(),
    )
}

pub fn file_path(ctx: &Ctx, id: &str) -> Option<PathBuf> {
    let _lock = ctx.library_lock.lock().unwrap();
    let idx = load(ctx).ok()?;
    let file = idx.get(id)?.get("file")?.as_str()?;
    if !belongs_to(id, file) {
        return None;
    }
    let p = dir(ctx).join(file);
    p.symlink_metadata().is_ok_and(|m| m.is_file()).then_some(p)
}

pub fn remove(ctx: &Ctx, body: &Value, query_id: &str) -> Value {
    let _lock = ctx.library_lock.lock().unwrap();
    let Ok(mut idx) = load(ctx) else { return index_error() };
    let d = dir(ctx);
    let ids: Vec<String> = if body.get("clearAll").and_then(Value::as_bool) == Some(true) {
        idx.keys().cloned().collect()
    } else if let Some(ids) = body.get("ids").and_then(Value::as_array) {
        ids.iter().filter_map(Value::as_str).map(String::from).collect()
    } else {
        vec![body.get("id").and_then(Value::as_str).unwrap_or(query_id).to_string()]
    };
    let mut failed = Vec::new();
    let mut pending = Vec::new();
    for id in ids {
        let Some(item) = idx.get(&id) else { continue };
        let file = item.get("file").and_then(Value::as_str).unwrap_or("");
        if !belongs_to(&id, file) {
            failed.push(id);
            continue;
        }
        let path = d.join(file);
        if let Some(item) = idx.remove(&id) {
            pending.push((id, path, item));
        }
    }
    // Keep files intact if the index cannot be committed.
    if !pending.is_empty() && save(ctx, &idx).is_err() {
        return index_error();
    }
    let mut restored = false;
    for (id, path, item) in pending {
        if let Err(e) = std::fs::remove_file(path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            failed.push(id.clone());
            idx.insert(id, item);
            restored = true;
        }
    }
    if restored && save(ctx, &idx).is_err() {
        return index_error();
    }
    json!({ "success": failed.is_empty(), "failed": failed })
}

#[cfg(test)]
mod tests {
    use super::belongs_to;

    #[test]
    fn library_operations_require_the_matching_audio_file() {
        let id = "local_aa0011223344";
        assert!(belongs_to(id, "local_aa0011223344.wav"));
        assert!(!belongs_to(id, "local_bb0011223344.wav"));
        assert!(!belongs_to(id, "local_aa0011223344.json"));
        assert!(!belongs_to(id, "folder/local_aa0011223344.wav"));
        assert!(!belongs_to(id, "local_aa0011223344.wav.tmp"));
    }
}
