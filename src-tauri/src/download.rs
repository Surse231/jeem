// Downloads (yt-dlp) and encoding of audio rendered by the interface (ffmpeg).
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};

use crate::{Ctx, tools, ytm};

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn sanitize(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if r#"<>:"/\|?*"#.contains(c) || c.is_control() { '_' } else { c })
        .collect();
    let mut cleaned: String = cleaned
        .trim_matches(|c: char| c.is_whitespace() || c == '.')
        .chars()
        .take(96)
        .collect::<String>()
        .trim_matches(|c: char| c.is_whitespace() || c == '.')
        .to_string();
    if cleaned.is_empty() {
        return "track".into();
    }
    if crate::cache::is_windows_reserved_stem(&cleaned) {
        cleaned.insert(0, '_');
    }
    cleaned
}

fn out_dir(ctx: &Ctx) -> PathBuf {
    crate::download_dir(ctx)
}

fn staging_dir(ctx: &Ctx) -> PathBuf {
    let d = ctx.data_dir.join("tmp");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn unique_dest_path(dir: &std::path::Path, base: &str, ext: &str) -> PathBuf {
    let first = dir.join(format!("{base}.{ext}"));
    if !first.exists() {
        return first;
    }
    for n in 2..1000 {
        let cand = dir.join(format!("{base} ({n}).{ext}"));
        if !cand.exists() {
            return cand;
        }
    }
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    dir.join(format!("{base}_{seq}.{ext}"))
}

fn valid_quality(q: &HashMap<String, String>) -> Option<&'static str> {
    match q.get("quality").map(|s| s.trim()) {
        Some("0") => Some("0"),
        Some("1") => Some("1"),
        Some("2") => Some("2"),
        Some("3") => Some("3"),
        Some("4") => Some("4"),
        Some("5") => Some("5"),
        Some("6") => Some("6"),
        Some("7") => Some("7"),
        Some("8") => Some("8"),
        Some("9") => Some("9"),
        Some(s) if s.eq_ignore_ascii_case("128K") => Some("128K"),
        Some(s) if s.eq_ignore_ascii_case("192K") => Some("192K"),
        Some(s) if s.eq_ignore_ascii_case("256K") => Some("256K"),
        Some(s) if s.eq_ignore_ascii_case("320K") => Some("320K"),
        _ => None,
    }
}

fn valid_ext(q: &HashMap<String, String>) -> String {
    let f = q.get("format").map(|s| s.to_lowercase()).unwrap_or_default();
    if ["mp3", "m4a", "flac", "opus", "wav", "ogg"].contains(&f.as_str()) { f } else { "mp3".into() }
}

fn bitrate(q: &HashMap<String, String>) -> &'static str {
    match q.get("quality").map(|s| s.trim()) {
        Some("2") => "256k",
        Some("3") => "224k",
        Some("4") => "192k",
        Some("5") => "160k",
        Some("6" | "7" | "8" | "9") => "128k",
        Some(s) if s.eq_ignore_ascii_case("256K") => "256k",
        Some(s) if s.eq_ignore_ascii_case("192K") => "192k",
        Some(s) if s.eq_ignore_ascii_case("128K") => "128k",
        _ => "320k",
    }
}

fn is_valid_image_bytes(b: &[u8]) -> bool {
    b.len() >= 32
        && (b.starts_with(&[0xFF, 0xD8, 0xFF])
            || b.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
            || b.starts_with(b"GIF87a")
            || b.starts_with(b"GIF89a")
            || (b.len() >= 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP"))
}

async fn fetch_cover(ctx: &Ctx, url: &str, dir: &std::path::Path) -> Option<PathBuf> {
    if url.trim().is_empty() {
        return None;
    }
    let resp = crate::net::send_public_get(ctx, url, None, std::time::Duration::from_secs(15)).await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = crate::net::read_bytes_limited(resp, 15 * 1024 * 1024).await.ok()?;
    if !is_valid_image_bytes(&bytes) {
        return None;
    }
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let path = dir.join(format!("cover_{}_{seq}.img", std::process::id()));
    std::fs::write(&path, &bytes).ok()?;
    Some(path)
}

pub async fn download(ctx: &Arc<Ctx>, q: &HashMap<String, String>) -> Value {
    let get = |k: &str| q.get(k).cloned().unwrap_or_default();
    let mut url = get("url");
    let id = get("id");
    let (title, artist) = (get("title"), get("artist"));
    let dur_hint = get("duration").parse::<f64>().unwrap_or(0.0);
    if !ytm::is_direct_stream_url(&url) || ytm::is_catalog_id(&id) {
        let query = format!("{artist} {title}").trim().to_string();
        if query.is_empty() {
            return json!({ "success": false, "error": "could not find the track" });
        }
        let hint = ytm::TrackHint {
            artist: &artist,
            title: &title,
            duration: dur_hint,
        };
        let mut found = ytm::ytm_search(ctx, &query).await.unwrap_or_default();
        let mut picked = ytm::exact_match(&found, &hint)
            .or_else(|| ytm::best_match(&found, Some(&hint)))
            .cloned();
        if picked.is_none() {
            found = ytm::ytdlp_search(ctx, "ytsearch", &query, 10, "youtube").await;
            picked = ytm::exact_match(&found, &hint)
                .or_else(|| ytm::best_match(&found, Some(&hint)))
                .cloned();
        }
        match picked {
            Some(t) => url = t.get("url").and_then(Value::as_str).unwrap_or("").to_string(),
            None => return json!({ "success": false, "error": "could not find the track" }),
        }
    }
    let validated = match crate::net::validate_public_http_url_with_proxy(&url, ctx.client.active_proxy().is_some()).await {
        Ok(u) => u.to_string(),
        Err(e) => return json!({ "success": false, "error": e }),
    };
    let dir = out_dir(ctx);
    let tmp_dir = staging_dir(ctx);
    let ext = valid_ext(q);
    let base = if artist.is_empty() { sanitize(&title) } else { format!("{} - {}", sanitize(&artist), sanitize(&title)) };
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let stage_stem = format!("dl_{pid}_{seq}");
    let template = tmp_dir.join(format!("{stage_stem}.%(ext)s"));
    let with_cover = ["mp3", "m4a", "flac"].contains(&ext.as_str());
    let ctx2 = ctx.clone();
    let quality = valid_quality(q);
    let ext_for_run = ext.clone();
    let tmp_for_cleanup = tmp_dir.clone();
    let stage_for_cleanup = stage_stem.clone();
    let result = tauri::async_runtime::spawn_blocking(move || -> Result<PathBuf, String> {
        let ffmpeg_loc = tools::resolve_tool_path(&ctx2, "ffmpeg");
        let run = |cover: bool| {
            let mut cmd = tools::ytdlp_command(&ctx2);
            cmd.args([
                "-q",
                "--no-warnings",
                "--no-playlist",
                "--socket-timeout",
                "15",
                "-x",
                "--audio-format",
                &ext_for_run,
                "--embed-metadata",
            ]);
            if ["mp3", "m4a", "opus", "ogg"].contains(&ext_for_run.as_str())
                && let Some(qv) = quality
            {
                cmd.args(["--audio-quality", qv]);
            }
            if cover {
                cmd.args(["--embed-thumbnail", "--convert-thumbnails", "jpg"]);
            }
            if let Some(ff) = &ffmpeg_loc {
                cmd.arg("--ffmpeg-location").arg(ff);
            }
            cmd.arg("-o")
                .arg(&template)
                .args(["--print", "after_move:filepath", "--"])
                .arg(&validated);
            tools::run_cmd(cmd)
        };
        let out = if with_cover {
            run(true).or_else(|_| run(false))
        } else {
            run(false)
        };
        let cleanup_stage = || {
            if let Ok(rd) = std::fs::read_dir(&tmp_for_cleanup) {
                for e in rd.flatten() {
                    if e.file_name().to_string_lossy().starts_with(&stage_for_cleanup) {
                        let _ = std::fs::remove_file(e.path());
                    }
                }
            }
        };
        let out = match out {
            Ok(s) => s,
            Err(e) => {
                cleanup_stage();
                return Err(e);
            }
        };
        let staged = PathBuf::from(out.lines().last().unwrap_or("").trim());
        if !staged.is_file() {
            cleanup_stage();
            return Err("Downloaded file was not produced".into());
        }
        let actual_ext = staged
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or(&ext_for_run);
        let final_path = unique_dest_path(&dir, &base, actual_ext);
        let moved = std::fs::rename(&staged, &final_path).or_else(|_| {
            std::fs::copy(&staged, &final_path).map(|_| {
                let _ = std::fs::remove_file(&staged);
            })
        });
        cleanup_stage();
        moved.map(|_| final_path).map_err(|e| e.to_string())
    })
    .await;
    match result {
        Ok(Ok(p)) => json!({
            "success": true,
            "directory": p.parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default(),
            "filename": p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
        }),
        Ok(Err(e)) => json!({ "success": false, "error": ytm::humanize_ytdlp_error(&e) }),
        Err(e) => json!({ "success": false, "error": e.to_string() }),
    }
}

// The interface renders a WAV (trim / effects); this converts it to the chosen format with tags.
pub async fn encode(ctx: &Arc<Ctx>, q: &HashMap<String, String>, wav: Vec<u8>) -> Value {
    let get = |k: &str, d: &str| q.get(k).filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| d.to_string());
    let (title, artist) = (get("title", "untitled"), get("artist", "unknown artist"));
    let ext = valid_ext(q);
    let dir = out_dir(ctx);
    let tmp = staging_dir(ctx);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let wav_path = tmp.join(format!("render_{pid}_{seq}.wav"));
    if std::fs::write(&wav_path, &wav).is_err() {
        return json!({ "success": false, "error": "cannot write temporary file" });
    }
    let cover = fetch_cover(ctx, &get("thumbnail", ""), &tmp).await;
    let base = format!("{} - {}", sanitize(&artist), sanitize(&title));
    let staged_out = tmp.join(format!("encoded_{pid}_{seq}.{ext}"));
    let br = bitrate(q);

    let ctx2 = ctx.clone();
    let (wav2, cover2, staged2, ext2) = (wav_path.clone(), cover.clone(), staged_out.clone(), ext.clone());
    let result = tauri::async_runtime::spawn_blocking(move || -> Result<PathBuf, String> {
        let run_ffmpeg = |with_pic: bool| -> Result<(), String> {
            let mut cmd = tools::command(tools::tool_path(&ctx2, "ffmpeg"));
            cmd.args(["-y", "-v", "error", "-i"]).arg(&wav2);
            if with_pic {
                match (&cover2, ext2.as_str()) {
                    (Some(c), "mp3") => {
                        cmd.args(["-f", "image2", "-i"]).arg(c).args([
                            "-map", "0:a:0", "-map", "1:v:0", "-c:v", "mjpeg", "-pix_fmt", "yuvj420p", "-id3v2_version", "3",
                        ]);
                    }
                    (Some(c), "m4a" | "flac") => {
                        cmd.args(["-f", "image2", "-i"]).arg(c).args([
                            "-map", "0:a:0", "-map", "1:v:0", "-c:v", "mjpeg", "-pix_fmt", "yuvj420p", "-disposition:v:0", "attached_pic",
                        ]);
                    }
                    _ => {}
                }
            }
            if ["mp3", "m4a", "opus", "ogg"].contains(&ext2.as_str()) {
                cmd.args(["-b:a", br]);
            }
            cmd.arg("-metadata").arg(format!("title={title}"));
            cmd.arg("-metadata").arg(format!("artist={artist}"));
            cmd.arg(&staged2);
            tools::run_cmd(cmd).map(|_| ())
        };
        let encoded = if cover2.is_some() && ["mp3", "m4a", "flac"].contains(&ext2.as_str()) {
            run_ffmpeg(true).or_else(|_| run_ffmpeg(false))
        } else {
            run_ffmpeg(false)
        };
        encoded?;
        let final_path = unique_dest_path(&dir, &base, &ext2);
        std::fs::rename(&staged2, &final_path)
            .or_else(|_| {
                std::fs::copy(&staged2, &final_path).map(|_| {
                    let _ = std::fs::remove_file(&staged2);
                })
            })
            .map(|_| final_path)
            .map_err(|e| e.to_string())
    })
    .await;
    let _ = std::fs::remove_file(&wav_path);
    let _ = std::fs::remove_file(&staged_out);
    if let Some(c) = cover {
        let _ = std::fs::remove_file(c);
    }
    match result {
        Ok(Ok(p)) => json!({
            "success": true,
            "filename": p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
            "directory": p.parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default()
        }),
        Ok(Err(e)) => json!({ "success": false, "error": ytm::humanize_ytdlp_error(&e) }),
        Err(e) => json!({ "success": false, "error": e.to_string() }),
    }
}
