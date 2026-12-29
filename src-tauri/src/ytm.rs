// Music metadata: YouTube Music search, yt-dlp search and stream resolving, Deezer charts, LRCLIB lyrics.
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::{Ctx, tools};

pub const UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const YTM_SONGS_PARAMS: &str = "EgWKAQIIAWoMEA4QChADEAQQCRAF";
const YTM_PLAYLISTS_PARAMS: &str = "EgWKAQIoAWoMEA4QChADEAQQCRAF";
const STREAM_TTL: Duration = Duration::from_secs(3 * 3600);
const SHORT_STREAM_TTL: Duration = Duration::from_secs(20 * 60);
const SEARCH_TTL: Duration = Duration::from_secs(300);

fn text(v: Option<&Value>) -> &str {
    v.and_then(Value::as_str).unwrap_or("")
}

fn parse_duration(t: &str) -> u64 {
    let parts: Vec<&str> = t.split(':').collect();
    if parts.is_empty() || parts.len() > 3 {
        return 0;
    }
    let mut total = 0u64;
    for p in parts {
        match p.trim().parse::<u64>() {
            Ok(n) => total = total * 60 + n,
            Err(_) => return 0,
        }
    }
    total
}

fn runs_text(runs: Option<&Value>) -> Vec<String> {
    runs.and_then(Value::as_array)
        .map(|a| a.iter().map(|r| text(r.get("text")).to_string()).collect())
        .unwrap_or_default()
}

pub fn valid_video_id(id: &str) -> bool {
    id.len() == 11
        && !is_catalog_id(id)
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn track(id: &str, title: &str, artist: &str, album: &str, duration: u64, thumbnail: &str, explicit: bool) -> Value {
    json!({
        "id": id, "title": title, "artist": artist, "album": album,
        "duration": duration,
        "thumbnail": thumbnail,
        "url": format!("https://www.youtube.com/watch?v={id}"),
        "platform": "youtube", "source": "ytmusic", "isExplicit": explicit
    })
}

pub fn parse_ytm_songs(root: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    let sections = root
        .pointer("/contents/tabbedSearchResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for section in &sections {
        let mut items: Vec<&Value> = Vec::new();
        for key in ["musicShelfRenderer", "itemSectionRenderer", "musicCardShelfRenderer"] {
            if let Some(arr) = section.get(key).and_then(|s| s.get("contents")).and_then(Value::as_array) {
                items.extend(arr.iter());
            }
        }
        for wrap in items {
            let Some(r) = wrap.get("musicResponsiveListItemRenderer") else { continue };
            let cols = r.get("flexColumns").and_then(Value::as_array);
            let col_runs = |i: usize| {
                runs_text(cols.and_then(|c| c.get(i)).and_then(|c| {
                    c.pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs")
                }))
            };
            let video_id = r
                .pointer("/playlistItemData/videoId")
                .or_else(|| {
                    r.pointer("/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint/videoId")
                })
                .and_then(Value::as_str)
                .unwrap_or("");
            if !valid_video_id(video_id) {
                continue;
            }
            let title = col_runs(0).concat().trim().to_string();
            let mut segments: Vec<String> = Vec::new();
            let mut cur = String::new();
            for run in col_runs(1) {
                if matches!(run.trim(), "•" | "·") {
                    segments.push(cur.trim().to_string());
                    cur.clear();
                } else {
                    cur.push_str(&run);
                }
            }
            segments.push(cur.trim().to_string());
            let mut clean: Vec<String> = segments
                .into_iter()
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("song") && !s.eq_ignore_ascii_case("video"))
                .collect();
            let mut duration = 0;
            if let Some(last) = clean.last() {
                let d = parse_duration(last);
                if d > 0 {
                    duration = d;
                    clean.pop();
                }
            }
            let artist = clean.first().cloned().unwrap_or_default();
            let artist = artist.strip_suffix(" - Topic").unwrap_or(&artist).trim().to_string();
            let album = clean.get(1).cloned().unwrap_or_default();

            let thumbs = r
                .pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails")
                .and_then(Value::as_array);
            let mut thumb = thumbs
                .and_then(|t| t.last())
                .map(|t| text(t.get("url")).to_string())
                .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{video_id}/hqdefault.jpg"));
            if let Some(i) = thumb.rfind("=w")
                && thumb[i + 2..].starts_with(|c: char| c.is_ascii_digit())
            {
                thumb.truncate(i);
                thumb.push_str("=w544-h544");
            }
            let explicit = r
                .get("badges")
                .and_then(Value::as_array)
                .is_some_and(|b| {
                    b.iter().any(|x| {
                        x.pointer("/musicInlineBadgeRenderer/icon/iconType").and_then(Value::as_str)
                            == Some("MUSIC_EXPLICIT_BADGE")
                    })
                });
            if title.is_empty() || (duration > 0 && duration < 30) {
                continue;
            }
            let artist = if artist.is_empty() { "Unknown Artist".to_string() } else { artist };
            let mut item = track(video_id, &title, &artist, &album, duration, &thumb, explicit);
            let plays = col_runs(2).concat();
            if let Some(n) = plays.trim().strip_suffix(" plays").or_else(|| plays.trim().strip_suffix(" views")) {
                item["playsText"] = json!(n.trim());
            }
            out.push(item);
        }
    }
    out
}

pub async fn ytm_search(ctx: &Ctx, query: &str) -> Result<Vec<Value>, String> {
    let body = json!({
        "context": { "client": { "clientName": "WEB_REMIX", "clientVersion": "1.20250101.01.00", "hl": "en", "gl": "US" } },
        "query": query,
        "params": YTM_SONGS_PARAMS
    });
    let resp = ctx
        .client
        .post("https://music.youtube.com/youtubei/v1/search?prettyPrint=false")
        .header("Origin", "https://music.youtube.com")
        .header("Referer", "https://music.youtube.com/")
        .header("User-Agent", UA)
        .timeout(Duration::from_secs(10))
        .json(&body)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("status {}", resp.status()));
    }
    let root: Value = resp.json().await.map_err(|e| e.to_string())?;
    Ok(parse_ytm_songs(&root))
}

pub async fn ytm_playlist_search(ctx: &Ctx, query: &str, limit: usize) -> Vec<Value> {
    let body = json!({
        "context": { "client": { "clientName": "WEB_REMIX", "clientVersion": "1.20250101.01.00", "hl": "en", "gl": "US" } },
        "query": query,
        "params": YTM_PLAYLISTS_PARAMS
    });
    let Ok(resp) = ctx
        .client
        .post("https://music.youtube.com/youtubei/v1/search?prettyPrint=false")
        .header("Origin", "https://music.youtube.com")
        .header("Referer", "https://music.youtube.com/")
        .header("User-Agent", UA)
        .timeout(Duration::from_secs(10))
        .json(&body)
        .send()
        .await
    else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(root) = resp.json::<Value>().await else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    find_all(&root, "musicResponsiveListItemRenderer", &mut rows);
    let mut out = Vec::new();
    for r in rows {
        let browse_id = text(r.pointer("/navigationEndpoint/browseEndpoint/browseId"));
        let pl_id = browse_id.strip_prefix("VL").unwrap_or(browse_id).trim();
        if pl_id.is_empty()
            || !pl_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            continue;
        }
        let cols = r.get("flexColumns").and_then(Value::as_array);
        let col_runs = |i: usize| {
            runs_text(cols.and_then(|c| c.get(i)).and_then(|c| {
                c.pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs")
            }))
        };
        let title = col_runs(0).concat().trim().to_string();
        if title.is_empty() {
            continue;
        }
        let meta_col = col_runs(1).concat();
        let author = meta_col
            .split(" • ")
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        let mut cover = r
            .pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails")
            .and_then(Value::as_array)
            .and_then(|t| t.last())
            .map(|t| text(t.get("url")).to_string())
            .unwrap_or_default();
        if let Some(i) = cover.rfind("=w")
            && cover[i + 2..].starts_with(|c: char| c.is_ascii_digit())
        {
            cover.truncate(i);
            cover.push_str("=w544-h544");
        }
        out.push(json!({
            "id": format!("ytpl_{pl_id}"),
            "title": title,
            "author": if author.is_empty() { "YouTube Music".to_string() } else { author },
            "trackCount": 0,
            "cover": cover,
            "url": format!("https://www.youtube.com/playlist?list={pl_id}"),
            "source": "ytmusic"
        }));
        if out.len() >= limit {
            break;
        }
    }
    out
}

// yt-dlp based search for YouTube ("ytsearch") and SoundCloud ("scsearch").
pub async fn ytdlp_search(ctx: &Arc<Ctx>, prefix: &str, query: &str, n: usize, platform: &str) -> Vec<Value> {
    let ctx = ctx.clone();
    let target = format!("{prefix}{n}:{query}");
    let platform = platform.to_string();
    tauri::async_runtime::spawn_blocking(move || -> Vec<Value> {
        let mut cmd = tools::ytdlp_command(&ctx);
        cmd.args(["--flat-playlist", "-J", "--no-warnings", "--"]).arg(&target);
        let Ok(out) = tools::run_cmd(cmd) else { return Vec::new() };
        let Ok(json) = serde_json::from_str::<Value>(&out) else { return Vec::new() };
        let entries = json.get("entries").and_then(Value::as_array).cloned().unwrap_or_default();
        entries
            .iter()
            .filter_map(|e| {
                let id = text(e.get("id"));
                let mut url = text(e.get("webpage_url")).to_string();
                if url.is_empty() {
                    url = text(e.get("url")).to_string();
                }
                if id.is_empty() || !url.starts_with("http") {
                    return None;
                }
                let artist = ["artist", "uploader", "channel"]
                    .iter()
                    .map(|k| text(e.get(*k)))
                    .find(|s| !s.is_empty())
                    .unwrap_or("")
                    .trim_end_matches(" - Topic")
                    .to_string();
                let mut thumb = text(e.get("thumbnail")).to_string();
                if thumb.is_empty() {
                    thumb = e
                        .get("thumbnails")
                        .and_then(Value::as_array)
                        .and_then(|a| a.last())
                        .map(|t| text(t.get("url")).to_string())
                        .unwrap_or_default();
                }
                if thumb.is_empty() && platform == "youtube" {
                    thumb = format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg");
                }
                let views = e.get("view_count").and_then(Value::as_u64).unwrap_or(0);
                Some(json!({
                    "id": id, "title": text(e.get("title")), "artist": artist, "album": "",
                    "duration": e.get("duration").and_then(Value::as_f64).unwrap_or(0.0),
                    "thumbnail": thumb, "url": url, "platform": platform, "isExplicit": false,
                    "playsText": if views > 0 { format_listeners(views) } else { String::new() }
                }))
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

pub async fn search(ctx: &Arc<Ctx>, query: &str, platform: &str, limit: usize, offset: usize) -> Value {
    let q = query.trim();
    if q.is_empty() {
        return json!({ "success": true, "tracks": [], "hasMore": false });
    }
    let pool = if platform == "all" || platform == "all-noyt" {
        let with_youtube = platform == "all";
        let key = format!("{platform}:{}", q.to_lowercase());
        let cached = {
            let cache = ctx.search_cache.lock().unwrap();
            cache.get(&key).filter(|(t, _)| t.elapsed() < SEARCH_TTL).map(|(_, v)| v.clone())
        };
        match cached {
            Some(p) => p,
            None => {
                let (a, b, c) = tokio::join!(
                    search_pool(ctx, "ytmusic", q),
                    async { if with_youtube { search_pool(ctx, "youtube", q).await } else { Vec::new() } },
                    search_pool(ctx, "soundcloud", q)
                );
                let merged = merge_pools(&[a, b, c]);
                if !merged.is_empty() {
                    insert_search_cache(ctx, key, merged.clone());
                }
                merged
            }
        }
    } else if platform == "youtube" {
        search_pool(ctx, "youtube-raw", q).await
    } else {
        search_pool(ctx, platform, q).await
    };
    let tracks: Vec<Value> = pool.iter().skip(offset).take(limit).cloned().collect();
    json!({ "success": true, "tracks": tracks, "hasMore": offset + limit < pool.len() })
}

/// YouTube search returns every kind of video. Podcasts, interviews, shows, streams and very long or very short videos are not music
/// (podcasts have their own section), so they are dropped from the music search.
fn is_not_music(t: &Value, max_secs: f64) -> bool {
    let dur = t.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
    if dur > 0.0 && (dur > max_secs || dur < 30.0) {
        return true;
    }
    let words = |s: &str| -> String {
        let low = s.to_lowercase();
        format!(" {} ", low.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" "))
    };
    let title = words(text(t.get("title")));
    let who = words(text(t.get("artist")));
    const TITLE: [&str; 52] = [
        "podcast", "podcasts", "подкаст", "подкасты", "интервью", "interview", "interviews", "выпуск", "выпуска", "эпизод", "episode", "full episode", "full show",
        "reaction", "реакция", "обзор", "review", "влог", "vlog", "стрим", "livestream", "live stream", "news", "новости", "лекция", "lecture", "documentary",
        "документальный", "ток шоу", "talk show", "shorts", "tutorial", "урок", "разбор", "сериал", "серия", "behind the scenes", "making of", "за кадром",
        "trailer", "трейлер", "gameplay", "прохождение", "как стать", "топ 10", "top 10", "speech", "речь", "q a", "ask me anything", "stand up", "стендап",
    ];
    const CHANNEL: [&str; 8] = ["podcast", "подкаст", "news", "новости", "tv show", "talk show", "stand up", "стендап"];
    TITLE.iter().any(|w| title.contains(&format!(" {w} "))) || CHANNEL.iter().any(|w| who.contains(&format!(" {w} ")))
}

async fn search_pool(ctx: &Arc<Ctx>, platform: &str, q: &str) -> Vec<Value> {
    let key = format!("{platform}:{}", q.to_lowercase());
    let cached = {
        let cache = ctx.search_cache.lock().unwrap();
        cache.get(&key).filter(|(t, _)| t.elapsed() < SEARCH_TTL).map(|(_, v)| v.clone())
    };
    if let Some(p) = cached {
        return p;
    }
    let mut pool = match platform {
        "soundcloud" => ytdlp_search(ctx, "scsearch", q, 30, "soundcloud").await,
        // the free search of the whole of YouTube: nothing is filtered out
        "youtube-raw" => ytdlp_search(ctx, "ytsearch", q, 40, "youtube").await,
        "youtube" => ytdlp_search(ctx, "ytsearch", q, 40, "youtube").await,
        _ => {
            let songs = ytm_search(ctx, q).await.unwrap_or_default();
            if songs.is_empty() { ytdlp_search(ctx, "ytsearch", q, 40, "youtube").await } else { songs }
        }
    };
    // SoundCloud keeps DJ sets and long tracks up to 20 minutes; YouTube music videos rarely run longer than 11.
    let max_secs = if platform == "soundcloud" { 1200.0 } else { 660.0 };
    if platform != "youtube-raw" {
        pool.retain(|t| !is_not_music(t, max_secs));
    }
    if !pool.is_empty() {
        insert_search_cache(ctx, key, pool.clone());
    }
    pool
}

fn insert_search_cache(ctx: &Ctx, key: String, val: Vec<Value>) {
    let mut cache = ctx.search_cache.lock().unwrap();
    if cache.len() >= 512 {
        cache.retain(|_, (t, _)| t.elapsed() < Duration::from_secs(3600));
        if cache.len() >= 512
            && let Some(oldest) = cache.iter().min_by_key(|(_, (t, _))| *t).map(|(k, _)| k.clone())
        {
            cache.remove(&oldest);
        }
    }
    cache.insert(key, (Instant::now(), val));
}

fn parse_url_expire_unix(direct_url: &str) -> Option<u64> {
    let parsed = reqwest::Url::parse(direct_url).ok()?;
    for (k, v) in parsed.query_pairs() {
        if (k.eq_ignore_ascii_case("expire") || k.eq_ignore_ascii_case("expires") || k.eq_ignore_ascii_case("exp"))
            && let Ok(ts) = v.trim().parse::<u64>()
            && ts > 1_000_000_000
        {
            return Some(ts);
        }
    }
    if let Some(segs) = parsed.path_segments() {
        let vec: Vec<&str> = segs.collect();
        for pair in vec.windows(2) {
            if (pair[0].eq_ignore_ascii_case("expire") || pair[0].eq_ignore_ascii_case("expires"))
                && let Ok(ts) = pair[1].parse::<u64>()
                && ts > 1_000_000_000
            {
                return Some(ts);
            }
        }
    }
    None
}

fn stream_ttl_for_url(page_url: &str, direct_url: &str, now_unix: u64) -> Duration {
    let is_short_media = direct_url.contains(".m3u8")
        || direct_url.contains("sndcdn.com")
        || page_url.contains("soundcloud.com");
    let cap = if is_short_media { SHORT_STREAM_TTL } else { STREAM_TTL };
    if let Some(exp) = parse_url_expire_unix(direct_url) {
        let safe_rem = exp.saturating_sub(now_unix).saturating_sub(60);
        return Duration::from_secs(safe_rem).min(cap);
    }
    cap
}

fn insert_stream_cache_with_ttl(ctx: &Ctx, key: String, val: String, ttl: Duration) {
    if ttl.is_zero() {
        return;
    }
    let now = Instant::now();
    let mut cache = ctx.stream_cache.lock().unwrap();
    if cache.len() >= 1024 {
        cache.retain(|_, (exp, _)| now < *exp);
        if cache.len() >= 1024
            && let Some(oldest) = cache.iter().min_by_key(|(_, (exp, _))| *exp).map(|(k, _)| k.clone())
        {
            cache.remove(&oldest);
        }
    }
    cache.insert(key, (now + ttl, val));
}

fn insert_resolved_stream_cache(ctx: &Ctx, page_url: String, direct_url: String) {
    let now_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let ttl = stream_ttl_for_url(&page_url, &direct_url, now_unix);
    insert_stream_cache_with_ttl(ctx, page_url, direct_url, ttl);
}

fn strip_case_insensitive_prefix<'a>(s: &'a str, prefix_lower: &str) -> Option<&'a str> {
    if prefix_lower.is_empty() {
        return Some(s);
    }
    let mut p_chars = prefix_lower.chars();
    for (idx, ch) in s.char_indices() {
        for lc in ch.to_lowercase() {
            match p_chars.next() {
                Some(pc) if pc == lc => {}
                _ => return None,
            }
        }
        if p_chars.clone().next().is_none() {
            return Some(&s[idx + ch.len_utf8()..]);
        }
    }
    None
}

// ---- Podcasts (YouTube playlists are shows, their videos are episodes) ----

fn best_thumb(e: &Value) -> String {
    let t = text(e.get("thumbnail"));
    if !t.is_empty() {
        return t.to_string();
    }
    e.get("thumbnails")
        .and_then(Value::as_array)
        .and_then(|a| a.last())
        .map(|t| text(t.get("url")).to_string())
        .unwrap_or_default()
}

fn author_of(e: &Value) -> String {
    ["uploader", "channel"].iter().map(|k| text(e.get(*k))).find(|s| !s.is_empty()).unwrap_or("").to_string()
}

async fn yt_flat_json(ctx: &Arc<Ctx>, args: Vec<String>, target: String) -> Option<Value> {
    let ctx = ctx.clone();
    tauri::async_runtime::spawn_blocking(move || -> Option<Value> {
        let mut cmd = tools::ytdlp_command(&ctx);
        cmd.args(["--flat-playlist", "-J", "--no-warnings"]).args(args).arg("--").arg(&target);
        let out = tools::run_cmd(cmd).ok()?;
        serde_json::from_str::<Value>(&out).ok()
    })
    .await
    .ok()
    .flatten()
}

fn episode(e: &Value, show_title: &str) -> Option<Value> {
    let id = text(e.get("id"));
    if !valid_video_id(id) {
        return None;
    }
    let author = ["uploader", "channel"]
        .iter()
        .map(|k| text(e.get(*k)))
        .find(|s| !s.is_empty())
        .unwrap_or(show_title);
    let mut thumb = best_thumb(e);
    if thumb.is_empty() {
        thumb = format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg");
    }
    Some(json!({
        "id": id,
        "title": crate::extras::html_unescape(text(e.get("title"))),
        "artist": crate::extras::html_unescape(author),
        "album": crate::extras::html_unescape(show_title),
        "duration": e.get("duration").and_then(Value::as_f64).unwrap_or(0.0),
        "thumbnail": thumb,
        "url": format!("https://www.youtube.com/watch?v={id}"),
        "platform": "youtube",
        "isExplicit": false,
        "isPodcast": true
    }))
}

pub async fn podcast_shows(ctx: &Arc<Ctx>, query: &str, n: usize) -> Vec<Value> {
    let q = query.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let key = format!("pod-shows:{n}:{}", q.to_lowercase());
    if let Some(v) = ctx.search_cache.lock().unwrap().get(&key).filter(|(t, _)| t.elapsed() < SEARCH_TTL).map(|(_, v)| v.clone()) {
        return v;
    }
    let url = format!("https://www.youtube.com/results?search_query={}&sp=EgIQAw%253D%253D", urlencode(&format!("{q} podcast")));
    let Some(json) = yt_flat_json(ctx, vec!["--playlist-end".into(), n.to_string()], url).await else { return Vec::new() };
    let shows: Vec<Value> = json
        .get("entries")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|e| {
                    let id = text(e.get("id"));
                    if id.is_empty() {
                        return None;
                    }
                    Some(json!({
                        "id": id,
                        "title": crate::extras::html_unescape(text(e.get("title"))),
                        "author": crate::extras::html_unescape(&author_of(e)),
                        "thumbnail": best_thumb(e),
                        "url": format!("https://www.youtube.com/playlist?list={id}")
                    }))
                })
                .collect()
        })
        .unwrap_or_default();
    if !shows.is_empty() {
        insert_search_cache(ctx, key, shows.clone());
    }
    shows
}

pub async fn podcast_show(ctx: &Arc<Ctx>, id: &str, n: usize) -> Value {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return json!({ "success": false, "error": "bad show id" });
    }
    let url = format!("https://www.youtube.com/playlist?list={id}");
    let Some(json) = yt_flat_json(ctx, vec!["--playlist-end".into(), n.to_string()], url).await else {
        return json!({ "success": false, "error": "could not load the show" });
    };
    let title = crate::extras::html_unescape(text(json.get("title")));
    let episodes: Vec<Value> = json
        .get("entries")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|e| episode(e, &title)).collect())
        .unwrap_or_default();
    let thumb = {
        let t = best_thumb(&json);
        if t.is_empty() { episodes.first().map(|e| text(e.get("thumbnail")).to_string()).unwrap_or_default() } else { t }
    };
    json!({
        "success": true,
        "show": {
            "id": id,
            "title": title,
            "author": crate::extras::html_unescape(&author_of(&json)),
            "thumbnail": thumb,
            "count": json.get("playlist_count").and_then(Value::as_u64).unwrap_or(episodes.len() as u64),
            "url": format!("https://www.youtube.com/playlist?list={id}")
        },
        "episodes": episodes
    })
}

pub async fn podcast_episode_search(ctx: &Arc<Ctx>, query: &str) -> Vec<Value> {
    let q = query.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let key = format!("pod-eps:{}", q.to_lowercase());
    if let Some(v) = ctx.search_cache.lock().unwrap().get(&key).filter(|(t, _)| t.elapsed() < SEARCH_TTL).map(|(_, v)| v.clone()) {
        return v;
    }
    let found = ytdlp_search(ctx, "ytsearch", &format!("{q} podcast"), 30, "youtube").await;
    let eps: Vec<Value> = found
        .into_iter()
        .filter(|t| t.get("duration").and_then(Value::as_f64).unwrap_or(0.0) >= 600.0)
        .map(|mut t| {
            t["isPodcast"] = json!(true);
            t
        })
        .collect();
    if !eps.is_empty() {
        insert_search_cache(ctx, key, eps.clone());
    }
    eps
}

/// Round-robin merge of several result lists, dropping repeats of the same title + artist.
fn merge_pools(pools: &[Vec<Value>]) -> Vec<Value> {
    let norm = |s: &str| -> String { s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect() };
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    let longest = pools.iter().map(Vec::len).max().unwrap_or(0);
    for i in 0..longest {
        for pool in pools {
            let Some(t) = pool.get(i) else { continue };
            let key = format!("{}:{}", norm(text(t.get("title"))), norm(text(t.get("artist"))));
            if seen.insert(key) {
                out.push(t.clone());
            }
        }
    }
    out
}

fn format_listeners(n: u64) -> String {
    if n >= 1_000_000 { format!("{:.1}M", n as f64 / 1e6) } else if n >= 1000 { format!("{}K", n / 1000) } else { n.to_string() }
}

fn find_all<'a>(v: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                if k == key {
                    out.push(x);
                } else {
                    find_all(x, key, out);
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|x| find_all(x, key, out)),
        _ => {}
    }
}

/// "Song (Official Music Video)" -> "Song", and "Artist - Song" -> "Song" when the artist is already known.
fn clean_chart_title(title: &str, artist: &str) -> String {
    let mut out = String::new();
    let mut depth = 0usize;
    let mut chunk = String::new();
    let junk = ["official", "video", "клип", "lyric", "audio", "mv", "m/v", "hd", "4k"];
    for c in title.chars() {
        match c {
            '(' | '[' => {
                if depth == 0 {
                    chunk.clear();
                }
                depth += 1;
                chunk.push(c);
            }
            ')' | ']' if depth > 0 => {
                chunk.push(c);
                depth -= 1;
                if depth == 0 {
                    let low = chunk.to_lowercase();
                    if !junk.iter().any(|j| low.contains(j)) {
                        out.push_str(&chunk);
                    }
                    chunk.clear();
                }
            }
            _ if depth > 0 => chunk.push(c),
            _ => out.push(c),
        }
    }
    out.push_str(&chunk);
    let mut out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let prefix = format!("{} - ", artist.to_lowercase());
    if let Some(rest) = strip_case_insensitive_prefix(&out, &prefix) {
        out = rest.trim().to_string();
    }
    if out.is_empty() { title.to_string() } else { out }
}

/// The video charts also hold TV shows, live sessions and clips from broadcaster channels; those are not tracks.
fn is_broadcast_upload(title: &str, artist: &str) -> bool {
    let a = artist.to_lowercase();
    let t = title.to_lowercase();
    const CHANNELS: &[&str] = &[
        "kbs", "sbs", "mbc", "tonight show", "triple j", "mosh pit", "entertainment", "news", "tv", "show", "official channel", "late night", "live session",
        "podcast", "episode", "trailer", "스브스", "예능", "mnet", "zoom", "all the k pop", "music bank", "inkigayo", "show champion", "fancam", "facecam",
    ];
    let title_junk = ["facecam", "fancam", "show champion", "inkigayo", "music bank", "full episode", "reaction"];
    if title_junk.iter().any(|j| t.contains(j)) {
        return true;
    }
    let a_words: Vec<&str> = a.split(|ch: char| !ch.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    CHANNELS.iter().any(|c| {
        if c.contains(' ') {
            a.contains(c)
        } else {
            a_words.contains(c)
        }
    }) || t.contains(" | ") || t.contains("full episode") || t.contains("reaction")
}

const CHART_TTL: Duration = Duration::from_secs(3600);

pub fn is_catalog_id(id: &str) -> bool {
    let low = id.trim().to_ascii_lowercase();
    [
        "dz-", "dz_", "dz:",
        "am-", "am_",
        "ym-", "ym_",
        "it-", "it_", "it:",
        "sp-", "sp_",
        "vk-", "vk_",
        "alb_", "cand_", "local_", "track_", "tt_",
    ]
    .iter()
    .any(|p| low.starts_with(p))
}

/// True only for direct single-track pages that `yt-dlp` can resolve without DRM (YouTube & SoundCloud).
/// Catalog URLs (Deezer, Spotify, Apple Music, Yandex Music, Tidal, etc.) return `false` so they resolve via metadata search.
pub fn is_direct_stream_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let Ok(parsed) = reqwest::Url::parse(trimmed) else {
        return false;
    };
    if !matches!(parsed.scheme(), "https" | "http") {
        return false;
    }
    let host = parsed
        .host_str()
        .unwrap_or("")
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let path = parsed.path();
    if host == "youtu.be" {
        return path
            .trim_matches('/')
            .split('/')
            .next()
            .is_some_and(|seg| !seg.is_empty());
    }
    if host == "youtube.com" || host.ends_with(".youtube.com") {
        if parsed
            .query_pairs()
            .any(|(k, v)| k == "v" && !v.trim().is_empty())
        {
            return true;
        }
        let low_path = path.to_ascii_lowercase();
        for prefix in ["/shorts/", "/live/", "/v/", "/embed/"] {
            if let Some(rest) = low_path.strip_prefix(prefix)
                && !rest.trim_matches('/').is_empty()
            {
                return true;
            }
        }
        return false;
    }
    if host == "soundcloud.com"
        || host.ends_with(".soundcloud.com")
        || host == "soundcloud.app.goo.gl"
    {
        let clean = path.trim_matches('/');
        if clean.is_empty() {
            return false;
        }
        let first = clean.split('/').next().unwrap_or("").to_ascii_lowercase();
        if matches!(
            first.as_str(),
            "discover" | "search" | "stream" | "you" | "settings"
        ) {
            return false;
        }
        if matches!(
            host.as_str(),
            "soundcloud.com" | "www.soundcloud.com" | "m.soundcloud.com"
        ) && clean
            .split('/')
            .nth(1)
            .is_some_and(|s| s.eq_ignore_ascii_case("sets"))
        {
            return false;
        }
        return true;
    }
    false
}

pub fn humanize_ytdlp_error(raw: &str) -> String {
    let low = raw.to_ascii_lowercase();
    if low.contains("[drm]") || low.contains("drm protection") || low.contains("drm protected") {
        return "This source uses DRM protection and cannot be streamed directly".into();
    }
    raw.to_string()
}

/// The official YouTube Music chart of a country (ISO code, e.g. "RU"); unsupported countries get the global chart.
pub async fn yt_chart(ctx: &Ctx, country: &str) -> (String, Vec<Value>) {
    yt_chart_fresh(ctx, country, false).await
}

pub async fn yt_chart_fresh(ctx: &Ctx, country: &str, force: bool) -> (String, Vec<Value>) {
    let code: String = country.trim().to_uppercase().chars().filter(|c| c.is_ascii_alphabetic()).take(2).collect();
    let code = if code.len() == 2 { code } else { "ZZ".to_string() };
    let key = format!("chart:{code}");
    if !force
        && let Some((t, v)) = ctx.search_cache.lock().unwrap().get(&key)
        && t.elapsed() < CHART_TTL
    {
        let name = v.first().map(|f| text(f.get("chartName")).to_string()).unwrap_or_default();
        return (name, v.clone());
    }
    let browse = |body: Value| async move {
        ctx.client
            .post("https://music.youtube.com/youtubei/v1/browse?prettyPrint=false")
            .header("Origin", "https://music.youtube.com")
            .header("Referer", "https://music.youtube.com/")
            .header("User-Agent", UA)
            .timeout(Duration::from_secs(12))
            .json(&body)
            .send()
            .await
            .ok()?
            .json::<Value>()
            .await
            .ok()
    };
    let ctx_json = json!({ "client": { "clientName": "WEB_REMIX", "clientVersion": "1.20250101.01.00", "hl": "en", "gl": "US" } });
    let Some(root) = browse(json!({ "context": ctx_json, "browseId": "FEmusic_charts", "formData": { "selectedValues": [code] } })).await else {
        return (String::new(), Vec::new());
    };
    let mut buttons = Vec::new();
    find_all(&root, "musicSortFilterButtonRenderer", &mut buttons);
    let chart_name = buttons.first().map(|b| text(b.pointer("/title/runs/0/text")).to_string()).unwrap_or_default();
    let mut cards = Vec::new();
    find_all(&root, "musicTwoRowItemRenderer", &mut cards);
    let mut best: Option<(u8, String)> = None;
    for c in &cards {
        let title = text(c.pointer("/title/runs/0/text"));
        let low = title.to_lowercase();
        let id = text(c.pointer("/title/runs/0/navigationEndpoint/browseEndpoint/browseId"));
        if id.is_empty() || low.contains("live performance") {
            continue;
        }
        let rank = if low.contains("top 100 songs") || low.contains("top songs") {
            4
        } else if low.contains("daily top music videos") {
            3
        } else if low.contains("top 100 music videos") {
            2
        } else if !low.contains("trending") {
            1
        } else {
            0
        };
        if best.as_ref().is_none_or(|(r, _)| rank > *r) {
            best = Some((rank, id.to_string()));
        }
    }
    let Some((_, pl)) = best else { return (chart_name, Vec::new()) };
    let Some(list) = browse(json!({ "context": ctx_json, "browseId": pl })).await else { return (chart_name, Vec::new()) };
    let mut rows = Vec::new();
    find_all(&list, "musicResponsiveListItemRenderer", &mut rows);
    let mut out: Vec<Value> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for r in rows {
        let id = text(r.pointer("/playlistItemData/videoId"));
        if id.is_empty() || !seen.insert(id.to_string()) {
            continue;
        }
        let col = |i: usize| -> String {
            r.pointer(&format!("/flexColumns/{i}/musicResponsiveListItemFlexColumnRenderer/text/runs"))
                .and_then(Value::as_array)
                .map(|runs| runs.iter().map(|x| text(x.get("text"))).collect::<String>())
                .unwrap_or_default()
        };
        let raw_title = col(0);
        let artist_col = col(1);
        let artist_first = artist_col.split(" • ").next().unwrap_or(&artist_col);
        let artist = artist_first.strip_suffix(" - Topic").unwrap_or(artist_first).trim().to_string();
        if raw_title.is_empty() || is_broadcast_upload(&raw_title, &artist) {
            continue;
        }
        let title = clean_chart_title(&raw_title, &artist);
        let dur = text(r.pointer("/fixedColumns/0/musicResponsiveListItemFixedColumnRenderer/text/runs/0/text"));
        let thumb = format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg");
        let mut item = track(id, &title, if artist.is_empty() { "Unknown Artist" } else { &artist }, "", parse_duration(dur), &thumb, false);
        item["platform"] = json!("ytmusic");
        item["chartPosition"] = json!(out.len() + 1);
        item["chartName"] = json!(chart_name);
        out.push(item);
        if out.len() >= 50 {
            break;
        }
    }
    if !out.is_empty() {
        insert_search_cache(ctx, key, out.clone());
    }
    (chart_name, out)
}

/// Daily Yandex Music streaming chart (automatically localized for CIS regions; includes exact durations and covers).
pub async fn yandex_chart(ctx: &Ctx, force: bool) -> (String, Vec<Value>) {
    let key = "chart:yandex".to_string();
    if !force
        && let Some((t, v)) = ctx.search_cache.lock().unwrap().get(&key)
        && t.elapsed() < CHART_TTL
    {
        let name = v.first().map(|f| text(f.get("chartName")).to_string()).unwrap_or_default();
        return (name, v.clone());
    }
    let Ok(resp) = ctx
        .client
        .get("https://api.music.yandex.net/landing3/chart")
        .header("User-Agent", UA)
        .timeout(Duration::from_secs(8))
        .send()
        .await
    else {
        return (String::new(), Vec::new());
    };
    let Ok(root) = resp.json::<Value>().await else {
        return (String::new(), Vec::new());
    };
    let chart = root.pointer("/result/chart");
    let chart_name = {
        let raw = text(chart.and_then(|c| c.get("title"))).trim();
        if raw.is_empty() { "Yandex Music Chart".to_string() } else { raw.to_string() }
    };
    let items = chart
        .and_then(|c| c.get("tracks"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::new();
    for entry in items {
        let Some(t) = entry.get("track") else { continue };
        let id = t.get("id").and_then(|v| v.as_str().map(String::from).or_else(|| v.as_u64().map(|n| n.to_string()))).unwrap_or_default();
        let base_title = text(t.get("title")).trim();
        if id.is_empty() || base_title.is_empty() {
            continue;
        }
        let version = text(t.get("version")).trim();
        let title = if !version.is_empty() && !base_title.to_lowercase().contains(&version.to_lowercase()) {
            format!("{base_title} ({version})")
        } else {
            base_title.to_string()
        };
        let artist = t
            .get("artists")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().map(|a| text(a.get("name")).trim()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", "))
            .unwrap_or_default();
        if artist.is_empty() {
            continue;
        }
        let raw_cover = text(t.get("coverUri")).trim();
        let cover = if raw_cover.is_empty() {
            String::new()
        } else if raw_cover.starts_with("http") {
            raw_cover.replace("%%", "600x600")
        } else {
            format!("https://{}", raw_cover.replace("%%", "600x600"))
        };
        let dur_ms = t.get("durationMs").and_then(Value::as_u64).unwrap_or(0);
        let duration = (dur_ms as f64 / 1000.0).round() as u64;
        let album = text(t.pointer("/albums/0/title")).trim();
        let explicit = text(t.get("contentWarning")).eq_ignore_ascii_case("explicit");
        out.push(json!({
            "id": format!("ym-{id}"),
            "title": title,
            "artist": artist,
            "album": album,
            "duration": duration,
            "thumbnail": cover,
            "cover": cover,
            "url": "",
            "platform": "ytmusic",
            "isExplicit": explicit,
            "chartPosition": out.len() + 1,
            "chartName": chart_name,
            "chartSource": "yandex"
        }));
        if out.len() >= 50 {
            break;
        }
    }
    if !out.is_empty() {
        insert_search_cache(ctx, key, out.clone());
    }
    (chart_name, out)
}

/// Official Apple Music Top Songs RSS chart for a country (updated daily).
pub async fn apple_chart(ctx: &Ctx, country: &str, force: bool) -> (String, Vec<Value>) {
    let cc: String = country.trim().to_lowercase().chars().filter(|c| c.is_ascii_alphabetic()).take(2).collect();
    if cc.len() != 2 || cc == "zz" {
        return (String::new(), Vec::new());
    }
    let key = format!("chart:apple:{cc}");
    if !force
        && let Some((t, v)) = ctx.search_cache.lock().unwrap().get(&key)
        && t.elapsed() < CHART_TTL
    {
        let name = v.first().map(|f| text(f.get("chartName")).to_string()).unwrap_or_default();
        return (name, v.clone());
    }
    let url = format!("https://rss.marketingtools.apple.com/api/v2/{cc}/music/most-played/50/songs.json");
    let Ok(resp) = ctx.client.get(&url).header("User-Agent", UA).timeout(Duration::from_secs(8)).send().await else {
        return (String::new(), Vec::new());
    };
    if !resp.status().is_success() {
        return (String::new(), Vec::new());
    }
    let Ok(root) = resp.json::<Value>().await else {
        return (String::new(), Vec::new());
    };
    let feed = root.get("feed");
    let feed_title = text(feed.and_then(|f| f.get("title"))).trim();
    let chart_name = if feed_title.is_empty() {
        format!("Apple Music Top Songs ({})", cc.to_uppercase())
    } else {
        format!("Apple Music · {feed_title} ({})", cc.to_uppercase())
    };
    let results = feed
        .and_then(|f| f.get("results"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::new();
    for item in results {
        let id = text(item.get("id")).trim();
        let title = crate::extras::html_unescape(text(item.get("name")).trim());
        let artist = crate::extras::html_unescape(text(item.get("artistName")).trim());
        if id.is_empty() || title.is_empty() || artist.is_empty() {
            continue;
        }
        let cover = text(item.get("artworkUrl100")).replace("100x100", "600x600");
        let explicit = text(item.get("contentAdvisoryRating")).to_lowercase().starts_with("explic");
        out.push(json!({
            "id": format!("am-{id}"),
            "title": title,
            "artist": artist,
            "album": "",
            "duration": 0,
            "thumbnail": cover,
            "cover": cover,
            "url": "",
            "platform": "ytmusic",
            "isExplicit": explicit,
            "chartPosition": out.len() + 1,
            "chartName": chart_name,
            "chartSource": "apple"
        }));
        if out.len() >= 50 {
            break;
        }
    }
    if !out.is_empty() {
        insert_search_cache(ctx, key, out.clone());
    }
    (chart_name, out)
}

/// Up-to-date streaming chart for the home page:
/// - CIS regions (RU, BY, KZ, ...): Yandex Music Chart -> Apple Music Top Songs -> YouTube Music -> Deezer
/// - Other countries (US, GB, DE, ...): Apple Music Top Songs -> YouTube Music -> Deezer
/// - Global (ZZ / empty): Deezer Global Chart -> Apple Music US -> YouTube Music Global
pub async fn live_chart(ctx: &Ctx, region: &str, force: bool) -> (String, String, Vec<Value>) {
    let code: String = region.trim().to_uppercase().chars().filter(|c| c.is_ascii_alphabetic()).take(2).collect();
    let is_cis = matches!(code.as_str(), "RU" | "BY" | "KZ" | "UZ" | "KG" | "TJ" | "AM" | "AZ" | "MD" | "GE");

    if is_cis {
        let (name, tracks) = yandex_chart(ctx, force).await;
        if !tracks.is_empty() {
            return (name, "yandex".to_string(), tracks);
        }
        let (name, tracks) = apple_chart(ctx, &code, force).await;
        if !tracks.is_empty() {
            return (name, "apple".to_string(), tracks);
        }
        if code != "RU" {
            let (name, tracks) = apple_chart(ctx, "RU", force).await;
            if !tracks.is_empty() {
                return (name, "apple".to_string(), tracks);
            }
        }
    } else if code.len() == 2 && code != "ZZ" {
        let (name, tracks) = apple_chart(ctx, &code, force).await;
        if !tracks.is_empty() {
            return (name, "apple".to_string(), tracks);
        }
    } else {
        let tracks = deezer_chart(ctx, 40).await;
        if !tracks.is_empty() {
            return ("Deezer Global Chart".to_string(), "deezer".to_string(), tracks);
        }
    }

    let (name, tracks) = yt_chart_fresh(ctx, &code, force).await;
    if !tracks.is_empty() {
        return (name, "ytmusic".to_string(), tracks);
    }
    let tracks = deezer_chart(ctx, 40).await;
    ("Deezer Global Chart".to_string(), "deezer".to_string(), tracks)
}

/// The id of the YouTube video that plays "artist - title" (cached for a day).
pub async fn find_video_id_len(ctx: &Ctx, artist: &str, title: &str, duration: f64) -> Option<String> {
    let q = format!("{artist} {title}").trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    let key = format!("vid:{q}");
    if let Some((t, v)) = ctx.search_cache.lock().unwrap().get(&key)
        && t.elapsed() < Duration::from_secs(24 * 3600)
    {
        return v.first().map(|x| text(x.get("id")).to_string()).filter(|x| !x.is_empty());
    }
    let found = ytm_search(ctx, &q).await.unwrap_or_default();
    let hint = TrackHint { artist, title, duration };
    let id = best_match(&found, Some(&hint)).map(|x| text(x.get("id")).to_string()).unwrap_or_default();
    if !found.is_empty() {
        insert_search_cache(ctx, key, vec![json!({ "id": id })]);
    }
    if id.is_empty() { None } else { Some(id) }
}

/// "Radio" of a track on YouTube Music: about 50 tracks that people play after it. Works for music of any language.
pub async fn yt_radio(ctx: &Ctx, video_id: &str) -> Vec<Value> {
    if !valid_video_id(video_id) {
        return Vec::new();
    }
    let key = format!("radio:{video_id}");
    if let Some((t, v)) = ctx.search_cache.lock().unwrap().get(&key)
        && t.elapsed() < Duration::from_secs(30 * 60)
    {
        return v.clone();
    }
    let body = json!({
        "context": { "client": { "clientName": "WEB_REMIX", "clientVersion": "1.20250101.01.00", "hl": "en", "gl": "US" } },
        "videoId": video_id, "playlistId": format!("RDAMVM{video_id}"), "isAudioOnly": true
    });
    let Ok(resp) = ctx
        .client
        .post("https://music.youtube.com/youtubei/v1/next?prettyPrint=false")
        .header("Origin", "https://music.youtube.com")
        .header("Referer", "https://music.youtube.com/")
        .header("User-Agent", UA)
        .timeout(Duration::from_secs(10))
        .json(&body)
        .send()
        .await
    else {
        return Vec::new();
    };
    let Ok(root) = resp.json::<Value>().await else { return Vec::new() };
    let mut rows = Vec::new();
    find_all(&root, "playlistPanelVideoRenderer", &mut rows);
    let mut out: Vec<Value> = Vec::new();
    for r in rows {
        let id = text(r.get("videoId"));
        let title = text(r.pointer("/title/runs/0/text"));
        if id.is_empty() || title.is_empty() || id == video_id {
            continue;
        }
        // "Artist & Artist • 14M views • 149K likes"
        let mut parts: Vec<String> = vec![String::new()];
        for run in r.pointer("/longBylineText/runs").and_then(Value::as_array).into_iter().flatten() {
            let t = text(run.get("text"));
            if t.trim() == "\u{2022}" {
                parts.push(String::new());
            } else {
                parts.last_mut().unwrap().push_str(t);
            }
        }
        let artist = parts[0].trim().to_string();
        if artist.is_empty() {
            continue;
        }
        let dur = parse_duration(text(r.pointer("/lengthText/runs/0/text")));
        if dur > 0 && !(40..=660).contains(&dur) {
            continue;
        }
        let thumb = format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg");
        let mut item = track(id, title, artist.strip_suffix(" - Topic").unwrap_or(&artist), "", dur, &thumb, false);
        item["platform"] = json!("ytmusic");
        if let Some(v) = parts
            .get(1)
            .and_then(|p| p.trim().strip_suffix(" views").or_else(|| p.trim().strip_suffix(" plays")))
        {
            item["playsText"] = json!(v.trim());
        }
        out.push(item);
    }
    if !out.is_empty() {
        insert_search_cache(ctx, key, out.clone());
    }
    out
}

pub async fn deezer_chart(ctx: &Ctx, limit: usize) -> Vec<Value> {
    let url = format!("https://api.deezer.com/chart/0/tracks?limit={limit}");
    let Ok(resp) = ctx.client.get(url).timeout(Duration::from_secs(6)).send().await else { return Vec::new() };
    let Ok(root) = resp.json::<Value>().await else { return Vec::new() };
    root.get("data")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .enumerate()
                .map(|(i, it)| {
                    let cover = ["cover_xl", "cover_big", "cover_medium"]
                        .iter()
                        .map(|k| text(it.pointer(&format!("/album/{k}"))))
                        .find(|s| !s.is_empty())
                        .unwrap_or("")
                        .to_string();
                    json!({
                        "id": format!("dz-{}", it.get("id").and_then(Value::as_u64).unwrap_or(0)),
                        "title": text(it.get("title")),
                        "artist": text(it.pointer("/artist/name")),
                        "thumbnail": cover, "cover": cover,
                        "duration": it.get("duration").and_then(Value::as_u64).unwrap_or(0),
                        "platform": "ytmusic", "url": "",
                        "rank": it.get("rank").cloned().unwrap_or(Value::Null), "chartPosition": i + 1
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

// Direct audio URL for a page URL (cached for a few hours).
// The page (YouTube watch URL...) a track plays from. Tracks that only have a name are looked up once and remembered.
pub async fn page_url_for(ctx: &Arc<Ctx>, id: &str, url: &str, query: &str) -> Result<String, String> {
    page_url_for_hint(ctx, id, url, query, None).await
}

/// The real title and artist of a YouTube video (its own page data), to check that a track is what its audio really is.
pub async fn video_meta(ctx: &Ctx, id: &str) -> Value {
    if !valid_video_id(id) {
        return json!({ "success": false });
    }
    // YouTube Music knows the clean title and artist of the video
    let body = json!({
        "context": { "client": { "clientName": "WEB_REMIX", "clientVersion": "1.20250101.01.00", "hl": "en", "gl": "US" } },
        "videoId": id, "isAudioOnly": true
    });
    if let Ok(resp) = ctx
        .client
        .post("https://music.youtube.com/youtubei/v1/next?prettyPrint=false")
        .header("Origin", "https://music.youtube.com")
        .header("Referer", "https://music.youtube.com/")
        .header("User-Agent", UA)
        .timeout(Duration::from_secs(8))
        .json(&body)
        .send()
        .await
        && let Ok(root) = resp.json::<Value>().await
    {
        let mut rows = Vec::new();
        find_all(&root, "playlistPanelVideoRenderer", &mut rows);
        if let Some(r) = rows.iter().find(|r| text(r.get("videoId")) == id) {
            let title = text(r.pointer("/title/runs/0/text")).trim().to_string();
            let artist = r
                .pointer("/longBylineText/runs/0/text")
                .or_else(|| r.pointer("/shortBylineText/runs/0/text"))
                .map(|v| text(Some(v)).trim().trim_end_matches(" - Topic").to_string())
                .unwrap_or_default();
            if !title.is_empty() && !artist.is_empty() {
                return json!({ "success": true, "title": title, "fullTitle": title, "artist": artist });
            }
        }
    }
    let url = format!("https://www.youtube.com/oembed?url=https://www.youtube.com/watch?v={id}&format=json");
    let Ok(resp) = ctx.client.get(url).timeout(Duration::from_secs(8)).send().await else { return json!({ "success": false }) };
    let Ok(v) = resp.json::<Value>().await else { return json!({ "success": false }) };
    let title = text(v.get("title")).trim().to_string();
    let author = text(v.get("author_name")).trim().trim_end_matches(" - Topic").to_string();
    if title.is_empty() {
        return json!({ "success": false });
    }
    // "Artist - Title (Official Video)" -> the title alone, when the artist is in front of it
    let low = title.to_lowercase();
    let artist_low = author.to_lowercase();
    let clean = match title.split_once(" - ") {
        Some((a, rest)) if !artist_low.is_empty() && (a.to_lowercase().contains(&artist_low) || artist_low.contains(&a.to_lowercase())) => rest.trim().to_string(),
        _ => title.clone(),
    };
    let _ = low;
    json!({ "success": true, "title": clean, "fullTitle": title, "artist": author })
}

/// What the listener asked for: the artist, the title and the length, to tell the right recording from a similar one.
pub struct TrackHint<'a> {
    pub artist: &'a str,
    pub title: &'a str,
    pub duration: f64,
}

const VERSION_TAGS: [(&str, f64); 10] = [
    ("live", 3.0),
    ("remix", 4.0),
    ("cover", 4.0),
    ("karaoke", 5.0),
    ("instrumental", 4.0),
    ("acoustic", 2.0),
    ("slowed", 4.0),
    ("sped", 4.0),
    ("nightcore", 5.0),
    ("reverb", 3.0),
];

/// True when two titles are the same kind of version: a live recording is not a studio one, a remix is not the original.
pub fn same_version(a: &str, b: &str) -> bool {
    let (wa, wb) = (title_words(a), title_words(b));
    VERSION_TAGS.iter().all(|(t, _)| wa.iter().any(|w| w == t) == wb.iter().any(|w| w == t))
}

/// The time (seconds) of the last timestamp of a timed lyric, 0 when there is none.
fn last_timestamp(lrc: &str) -> f64 {
    let mut last = 0.0f64;
    for l in lrc.lines() {
        let l = l.trim_start();
        let Some(rest) = l.strip_prefix('[') else { continue };
        let Some(end) = rest.find(']') else { continue };
        let Some((m, sec)) = rest[..end].split_once(':') else { continue };
        if let (Ok(m), Ok(sec)) = (m.parse::<f64>(), sec.parse::<f64>()) {
            last = last.max(m * 60.0 + sec);
        }
    }
    last
}

/// Timestamps removed: the text of a timed lyric as plain lines.
fn strip_times(lrc: &str) -> String {
    lrc.lines()
        .filter_map(|l| {
            let mut rest = l.trim();
            while rest.starts_with('[') {
                match rest.find(']') {
                    Some(i) if rest[1..i].chars().next().is_some_and(|c| c.is_ascii_digit()) => rest = rest[i + 1..].trim_start(),
                    _ => break,
                }
            }
            // word timestamps of the enhanced format
            let mut clean = String::new();
            let mut skip = false;
            for c in rest.chars() {
                match c {
                    '<' => skip = true,
                    '>' => skip = false,
                    _ if !skip => clean.push(c),
                    _ => {}
                }
            }
            let clean = clean.trim().to_string();
            if clean.is_empty() { None } else { Some(clean) }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn title_words(s: &str) -> Vec<String> {
    s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect()
}

/// Regular YouTube uploads are commonly titled "Artist - Song (Official Audio)", sometimes on a label channel.
/// When the text before the dash matches a wanted artist, returns `(true, "Song (Official Audio)")`.
fn split_leading_artist<'a>(raw_title: &'a str, want_artists: &[String]) -> (bool, &'a str) {
    if !want_artists.is_empty() {
        for sep in [" - ", " – ", " — "] {
            if let Some((left, right)) = raw_title.split_once(sep) {
                let left_norm: String = left
                    .to_lowercase()
                    .chars()
                    .filter(|c| c.is_alphanumeric())
                    .collect();
                if !left_norm.is_empty()
                    && !right.trim().is_empty()
                    && want_artists
                        .iter()
                        .any(|a| left_norm == *a || (a.chars().count() >= 3 && left_norm.contains(a.as_str()))
                            || (left_norm.chars().count() >= 3 && a.contains(left_norm.as_str())))
                {
                    return (true, right.trim());
                }
            }
        }
    }
    (false, raw_title)
}

/// How well a search result fits the wanted track: the title first, then the artist, the length and the kind of version (live, remix...).
fn match_score(cand: &Value, hint: &TrackHint, index: usize) -> f64 {
    let norm = |s: &str| -> String { s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect() };
    let want_artists: Vec<String> = hint.artist.split([',', '&', ';', '/']).map(&norm).filter(|a| !a.is_empty()).collect();
    let raw_cand_title = text(cand.get("title"));
    let (title_has_artist, stripped_cand_title) = split_leading_artist(raw_cand_title, &want_artists);
    let (want_title, cand_title) = (base_title(hint.title), base_title(stripped_cand_title));
    let mut score = 0.0;
    if !want_title.is_empty() && want_title == cand_title {
        score += 6.0;
    } else if want_title.chars().count() >= 4
        && cand_title.chars().count() >= 4
        && (want_title.contains(&cand_title) || cand_title.contains(&want_title))
    {
        score += 1.5;
    } else {
        score -= 3.0;
    }
    let cand_artist = norm(text(cand.get("artist")));
    if want_artists.is_empty()
        || title_has_artist
        || want_artists.iter().any(|a| cand_artist.contains(a.as_str()) || a.contains(cand_artist.as_str()))
    {
        score += 3.0;
    } else {
        score -= 2.0;
    }
    let dur = cand.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
    if hint.duration > 0.0 && dur > 0.0 {
        let d = (hint.duration - dur).abs();
        score += if d <= 3.0 { 3.0 } else if d <= 8.0 { 2.0 } else if d <= 20.0 { 0.5 } else if d > 40.0 { -3.0 } else { -1.0 };
    }
    let (want_w, cand_w) = (title_words(hint.title), title_words(raw_cand_title));
    for (tag, weight) in VERSION_TAGS {
        if want_w.iter().any(|w| w == tag) != cand_w.iter().any(|w| w == tag) {
            score -= weight;
        }
    }
    score - index as f64 * 0.1
}

/// The best fitting result; without a hint the first one, as before.
pub fn best_match<'a>(found: &'a [Value], hint: Option<&TrackHint>) -> Option<&'a Value> {
    let Some(hint) = hint.filter(|h| !h.title.trim().is_empty()) else { return found.first() };
    let mut best: Option<(f64, &Value)> = None;
    for (i, c) in found.iter().take(10).enumerate() {
        let sc = match_score(c, hint, i);
        if best.is_none_or(|(b, _)| sc > b) {
            best = Some((sc, c));
        }
    }
    best.map(|b| b.1)
}

// Catalog releases often carry the version in parentheses or after a dash.
// Keep those words together when searching the wider YouTube catalog.
fn recording_query(hint: &TrackHint<'_>, fallback: &str) -> String {
    let title = hint.title.trim();
    let artist = hint.artist.trim();
    if artist.is_empty() || artist.eq_ignore_ascii_case("unknown artist") {
        return fallback.to_string();
    }
    let Some((name, suffix)) = [" (", " [", " - ", " – ", " — "]
        .iter().find_map(|sep| title.rsplit_once(sep)) else {
        return fallback.to_string();
    };
    let version = suffix.trim_end_matches([')', ']']).trim();
    let tags = title_words(version);
    if name.is_empty() || !VERSION_TAGS.iter().any(|(tag, _)| tags.iter().any(|s| s == tag)) {
        return fallback.to_string();
    }
    let mut query = format!("\"{artist}\" \"{name}\" \"{version}\"");
    if tags.iter().any(|s| s == "slowed" || s == "sped") {
        for unwanted in ["reverb", "8d"] {
            if !tags.iter().any(|s| s == unwanted) {
                query.push_str(" -");
                query.push_str(unwanted);
            }
        }
    }
    query
}

fn recording_version_matches(want: &[String], candidate: &[String]) -> bool {
    let has = |words: &[String], tag: &str| words.iter().any(|w| w == tag);
    if VERSION_TAGS.iter().any(|(tag, _)| has(want, tag) != has(candidate, tag)) {
        return false;
    }
    if ["8d", "boosted", "extended"].iter().any(|tag| has(want, tag) != has(candidate, tag)) {
        return false;
    }
    !(has(want, "slowed") || has(want, "sped"))
        || ["ultra", "super", "mega", "extremely", "extra", "slightly", "perfect"].iter()
            .all(|tag| has(want, tag) == has(candidate, tag))
}

/// The result that is certainly the wanted recording, or None. Nothing "similar" is accepted:
/// the artist must fit, the kind of version (live, remix...) must be the same, and the title must be the same
/// with a length that differs by a few seconds at most (or an almost identical title with the length within 2 seconds).
pub fn exact_match<'a>(found: &'a [Value], hint: &TrackHint) -> Option<&'a Value> {
    let want_title = base_title(hint.title);
    if want_title.is_empty() {
        return None;
    }
    let norm = |s: &str| -> String { s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect() };
    let want_artists: Vec<String> = hint.artist.split([',', '&', ';', '/']).map(&norm).filter(|a| !a.is_empty()).collect();
    let want_w = title_words(hint.title);
    let mut best: Option<(f64, &Value)> = None;
    for (i, c) in found.iter().take(40).enumerate() {
        let raw_cand_title = text(c.get("title"));
        let (title_has_artist, stripped_cand_title) = split_leading_artist(raw_cand_title, &want_artists);
        let cand_artist = norm(text(c.get("artist")));
        // A label channel may put the performer after the song, e.g. "Title (Slowed) - Artist".
        let trailing_artist = [" - ", " – ", " — ", " · "].iter().any(|sep| {
            raw_cand_title.rsplit_once(sep).is_some_and(|(song, credits)| {
                base_title(song) == want_title && credits.split([',', '&', ';', '/'])
                    .any(|name| want_artists.contains(&norm(name)))
            })
        });
        if !want_artists.is_empty()
            && !title_has_artist
            && !trailing_artist
            && (cand_artist.is_empty() || !want_artists.iter().any(|a| {
                cand_artist == *a || (a.chars().count() >= 3 && cand_artist.contains(a.as_str()))
                    || (cand_artist.chars().count() >= 3 && a.contains(cand_artist.as_str()))
            }))
        {
            continue;
        }
        let cand_w = title_words(stripped_cand_title);
        if !recording_version_matches(&want_w, &cand_w) {
            continue;
        }
        let dur = c.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
        let diff = if hint.duration > 0.0 && dur > 0.0 { Some((hint.duration - dur).abs()) } else { None };
        let same_title = base_title(stripped_cand_title) == want_title;
        if (trailing_artist || i >= 10) && (!same_title || diff.is_none_or(|d| d > 4.0)) {
            continue;
        }
        if (title_has_artist || trailing_artist) && diff.is_some_and(|d| d > 4.0) {
            continue;
        }
        let ok = if same_title {
            diff.is_none_or(|d| d <= 10.0)
        } else {
            let shared = want_w.iter().filter(|w| cand_w.contains(w)).count() as f64;
            let all = (want_w.len() + cand_w.len()) as f64 - shared;
            diff.is_some_and(|d| d <= 2.0) && all > 0.0 && shared / all >= 0.5
        };
        if !ok {
            continue;
        }
        let rank = diff.unwrap_or(5.0) + if same_title { 0.0 } else { 3.0 } + i as f64 * 0.1;
        if best.is_none_or(|(b, _)| rank < b) {
            best = Some((rank, c));
        }
    }
    best.map(|b| b.1)
}

/// Tracks that only came with a name (Deezer lists) get their real YouTube video before they are offered:
/// the one that is certainly the same recording, or the track is left out, so that nothing offered can play something else.
pub async fn confirm_tracks(ctx: &Ctx, tracks: Vec<Value>) -> Vec<Value> {
    async fn one(ctx: &Ctx, t: Option<&Value>) -> Option<Value> {
        let t = t?;
        let id = text(t.get("id"));
        if !is_catalog_id(id) {
            return Some(t.clone());
        }
        let (artist, title) = (text(t.get("artist")), text(t.get("title")));
        let key = format!("dzvid:{id}");
        let cached = ctx.search_cache.lock().unwrap().get(&key).filter(|(at, _)| at.elapsed() < Duration::from_secs(24 * 3600)).map(|(_, v)| v.clone());
        let video = match cached {
            Some(v) => text(v.first().and_then(|x| x.get("id"))).to_string(),
            None => {
                let found = ytm_search(ctx, &format!("{artist} {title}")).await.unwrap_or_default();
                let hint = TrackHint { artist, title, duration: t.get("duration").and_then(Value::as_f64).unwrap_or(0.0) };
                let vid = exact_match(&found, &hint).map(|m| text(m.get("id")).to_string()).unwrap_or_default();
                if !found.is_empty() {
                    insert_search_cache(ctx, key, vec![json!({ "id": vid })]);
                }
                vid
            }
        };
        if !valid_video_id(&video) {
            return None;
        }
        let mut out = t.clone();
        out["id"] = json!(video);
        out["url"] = json!(format!("https://www.youtube.com/watch?v={video}"));
        out["source"] = json!("ytmusic");
        Some(out)
    }
    let mut out = Vec::with_capacity(tracks.len());
    for chunk in tracks.chunks(4) {
        let (a, b, c, d) = tokio::join!(one(ctx, chunk.first()), one(ctx, chunk.get(1)), one(ctx, chunk.get(2)), one(ctx, chunk.get(3)));
        out.extend([a, b, c, d].into_iter().flatten());
    }
    out
}

fn recording_cache_key(query: &str, hint: Option<&TrackHint<'_>>) -> String {
    let Some(h) = hint else { return format!("search:{}", query.trim().to_lowercase()) };
    format!("recording:{:?}:{:?}:{}:{}", h.artist.trim().to_lowercase(), h.title.trim().to_lowercase(),
        h.duration.round() as u64, query.trim().to_lowercase())
}

pub async fn page_url_for_hint(ctx: &Arc<Ctx>, id: &str, url: &str, query: &str, hint: Option<&TrackHint<'_>>) -> Result<String, String> {
    if is_direct_stream_url(url) && !is_catalog_id(id) {
        return Ok(url.to_string());
    }
    lookup_recording(ctx, query, hint, None).await
}

fn pick_recording(mut found: Vec<Value>, hint: Option<&TrackHint<'_>>, avoid: Option<&str>) -> Option<Value> {
    if let Some(id) = avoid {
        found.retain(|c| text(c.get("id")) != id && crate::cache::key_for(text(c.get("url"))) != id);
    }
    match hint {
        Some(h) => exact_match(&found, h).cloned(),
        None => best_match(&found, None).cloned(),
    }
}

async fn lookup_recording(ctx: &Arc<Ctx>, query: &str, hint: Option<&TrackHint<'_>>, avoid: Option<&str>) -> Result<String, String> {
    let q = query.trim();
    if q.is_empty() {
        return Err("could not find the track on YouTube".into());
    }
    let key = recording_cache_key(q, hint);
    let _guard = if avoid.is_none() {
        if let Some(u) = cached_stream(ctx, &key) {
            return Ok(u);
        }
        let guard = claim_resolution(ctx, &key).await;
        if let Some(u) = cached_stream(ctx, &key) {
            return Ok(u);
        }
        guard
    } else {
        None
    };
    let active_hint = hint.filter(|h| !h.title.trim().is_empty());
    let select = |found| pick_recording(found, active_hint, avoid);
    let mut picked = select(ytm_search(ctx, q).await.unwrap_or_default());
    if picked.is_none() {
        let refined = active_hint.map_or_else(|| q.to_string(), |h| recording_query(h, q));
        let limit = if avoid.is_some() { 40 } else { 25 };
        picked = select(ytdlp_search(ctx, "ytsearch", &refined, limit, "youtube").await);
        if picked.is_none() && let Some(h) = active_hint {
            if avoid.is_some() {
                let plain = format!("{} {} official audio", h.artist, h.title.replace(['(', ')', '[', ']'], ""));
                let exclusions = refined.split_whitespace().filter(|s| matches!(*s, "-8d" | "-reverb")).collect::<Vec<_>>().join(" ");
                picked = select(ytdlp_search(ctx, "ytsearch", &format!("{plain} {exclusions}"), 40, "youtube").await);
            } else if refined != q {
                picked = select(ytdlp_search(ctx, "ytsearch", q, 15, "youtube").await);
            }
        }
    }
    let first = picked.ok_or(if active_hint.is_some() {
        "No exact match for this track on YouTube Music. Find it through the search so that the right one plays"
    } else {
        "could not find the track on YouTube"
    })?;
    let page = text(first.get("url")).to_string();
    if avoid.is_none() {
        insert_stream_cache_with_ttl(ctx, key, page.clone(), STREAM_TTL);
    }
    Ok(page)
}

fn cached_stream(ctx: &Ctx, page_url: &str) -> Option<String> {
    let now = Instant::now();
    let cache = ctx.stream_cache.lock().unwrap();
    cache.get(page_url).filter(|(exp, _)| now < *exp).map(|(_, u)| u.clone())
}

// Resolves several YouTube pages with ONE yt-dlp start (starting the tool costs more than a page).
struct ResolvingGuard {
    ctx: Arc<Ctx>,
    urls: Vec<String>,
}

impl Drop for ResolvingGuard {
    fn drop(&mut self) {
        let mut busy = self.ctx.resolving.lock().unwrap();
        for p in &self.urls {
            busy.remove(p);
        }
    }
}

async fn claim_resolution(ctx: &Arc<Ctx>, key: &str) -> Option<ResolvingGuard> {
    for _ in 0..80 {
        if ctx.resolving.lock().unwrap().insert(key.to_string()) {
            return Some(ResolvingGuard { ctx: ctx.clone(), urls: vec![key.to_string()] });
        }
        if cached_stream(ctx, key).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    None
}

async fn resolve_batch(ctx: &Arc<Ctx>, pages: Vec<String>) {
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, BufReader};

    let mut safe_pages = Vec::new();
    let has_proxy = ctx.client.active_proxy().is_some();
    for p in pages {
        if crate::net::validate_public_http_url_with_proxy(&p, has_proxy).await.is_ok() {
            safe_pages.push(p);
        }
    }
    let todo: Vec<String> = {
        let mut busy = ctx.resolving.lock().unwrap();
        safe_pages.into_iter().filter(|p| cached_stream(ctx, p).is_none() && busy.insert(p.clone())).collect()
    };
    if todo.is_empty() {
        return;
    }
    let _guard = ResolvingGuard { ctx: ctx.clone(), urls: todo.clone() };

    let mut std_cmd = tools::ytdlp_command(ctx);
    std_cmd.env("PYTHONUNBUFFERED", "1");
    std_cmd.args([
        "-q",
        "--no-warnings",
        "--no-playlist",
        "--ignore-errors",
        "--socket-timeout",
        "15",
        "-f",
        "bestaudio[ext=m4a]/bestaudio",
        "--print",
        "%(id)s|%(url)s",
        "--",
    ]);
    std_cmd.args(&todo);

    let mut cmd = tokio::process::Command::from(std_cmd);
    cmd.kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let Ok(mut child) = cmd.spawn() else {
        return;
    };
    let pid = child.id();

    struct ChildTreeGuard(Option<u32>);
    impl Drop for ChildTreeGuard {
        fn drop(&mut self) {
            if let Some(p) = self.0.take() {
                std::thread::spawn(move || tools::kill_process_tree(p));
            }
        }
    }
    let mut tree_guard = ChildTreeGuard(pid);

    let Some(stdout) = child.stdout.take() else {
        return;
    };
    let mut lines = BufReader::new(stdout).lines();
    let work = async {
        while let Ok(Some(line)) = lines.next_line().await {
            let Some((id, direct)) = line.trim().split_once('|') else {
                continue;
            };
            if !direct.starts_with("http") {
                continue;
            }
            if let Some(page) = todo.iter().find(|p| crate::cache::key_for(p) == id) {
                insert_resolved_stream_cache(ctx, page.clone(), direct.to_string());
            }
        }
        let _ = child.wait().await;
    };

    if tokio::time::timeout(Duration::from_secs(45), work).await.is_ok() {
        tree_guard.0 = None;
    } else {
        if let Some(p) = tree_guard.0.take() {
            let _ = tauri::async_runtime::spawn_blocking(move || tools::kill_process_tree(p)).await;
        }
        let _ = child.kill().await;
        let _ = child.wait().await;
    }
}

// Gets streams ready before the listener presses play (search results, the next tracks, a hovered row).
pub async fn prefetch(ctx: Arc<Ctx>, tracks: Vec<Value>) {
    let mut pages: Vec<String> = Vec::new();
    for t in tracks.iter().take(12) {
        let id = text(t.get("id"));
        if !id.is_empty() && crate::cache::find(&ctx, id).is_some() {
            continue;
        }
        let query = match text(t.get("searchQuery")).trim() {
            "" => format!("{} {}", text(t.get("artist")), text(t.get("title"))),
            q => q.to_string(),
        };
        let hint = TrackHint { artist: text(t.get("artist")), title: text(t.get("title")), duration: t.get("duration").and_then(Value::as_f64).unwrap_or(0.0) };
        let Ok(page) = page_url_for_hint(&ctx, id, text(t.get("url")), &query, Some(&hint)).await else { continue };
        if crate::cache::find(&ctx, &crate::cache::key_for(&page)).is_some() || cached_stream(&ctx, &page).is_some() {
            continue;
        }
        if page.contains("youtube.com/watch") {
            if !pages.contains(&page) {
                pages.push(page);
            }
        } else {
            let _ = resolve_direct(&ctx, &page).await;
        }
    }
    for chunk in pages.chunks(4) {
        resolve_batch(&ctx, chunk.to_vec()).await;
    }
}

pub async fn resolve_direct(ctx: &Arc<Ctx>, page_url: &str) -> Result<String, String> {
    resolve_direct_inner(ctx, page_url, false).await
}

async fn resolve_direct_inner(ctx: &Arc<Ctx>, page_url: &str, force_refresh: bool) -> Result<String, String> {
    let validated = crate::net::validate_public_http_url_with_proxy(page_url, ctx.client.active_proxy().is_some()).await?.to_string();
    let page_url = validated.as_str();
    if force_refresh {
        ctx.stream_cache.lock().unwrap().remove(page_url);
    } else if let Some(u) = cached_stream(ctx, page_url) {
        return Ok(u);
    }
    let _guard = if force_refresh { None } else { claim_resolution(ctx, page_url).await };
    if !force_refresh && let Some(u) = cached_stream(ctx, page_url) {
        return Ok(u);
    }
    let ctx2 = ctx.clone();
    let url = page_url.to_string();
    let direct = tauri::async_runtime::spawn_blocking(move || -> Result<String, String> {
        let mut cmd = tools::ytdlp_command(&ctx2);
        cmd.args(["-q", "--no-warnings", "--no-playlist", "--socket-timeout", "15", "-f", "bestaudio[ext=m4a]/bestaudio", "-g", "--"]).arg(&url);
        let out = tools::run_cmd_timeout(cmd, Duration::from_secs(30))?;
        out.lines()
            .map(str::trim)
            .find(|l| l.starts_with("http"))
            .map(String::from)
            .ok_or_else(|| "yt-dlp returned no stream URL".to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    insert_resolved_stream_cache(ctx, page_url.to_string(), direct.clone());
    Ok(direct)
}

pub async fn stream_info(ctx: &Arc<Ctx>, q: &std::collections::HashMap<String, String>) -> Result<Value, String> {
    let get = |k: &str| q.get(k).cloned().unwrap_or_default();
    let mut url = get("url");
    let has_direct_url = is_direct_stream_url(&url);
    let for_share = get("forShare") == "1";
    let force_ytdlp = matches!(q.get("forceYtDlp").map(String::as_str), Some("1" | "true"));
    if force_ytdlp && has_direct_url {
        ctx.stream_cache.lock().unwrap().remove(&url);
    }
    if !for_share && !force_ytdlp {
        let id = get("id");
        let cached = if id.is_empty() { None } else { crate::cache::find(ctx, &id) }
            .or_else(|| if !has_direct_url { None } else { crate::cache::find(ctx, &crate::cache::key_for(&url)) })
            .or_else(|| {
                if get("podcast") == "1" { return None; }
                crate::cache::find_by_meta(ctx, &get("artist"), &get("title"), get("duration").parse().unwrap_or(0.0))
            });
        if let Some((key, _)) = cached {
            let local = format!("http://127.0.0.1:{}/api/local-track?id={}", ctx.port, urlencode(&key));
            return Ok(json!({ "success": true, "isLocal": true, "streamUrl": local, "rawStreamUrl": local, "proxyUrl": local, "isHls": false }));
        }
    }
    let query = if !get("q").is_empty() { get("q") } else { format!("{} {}", get("artist"), get("title")) };
    let (h_artist, h_title) = (get("artist"), get("title"));
    let dur_hint = get("duration").parse::<f64>().unwrap_or(0.0);
    let avoid = q.get("avoidId").map(String::as_str).filter(|id| force_ytdlp && valid_video_id(id) && !h_title.trim().is_empty());
    let needs_lookup = !has_direct_url || is_catalog_id(&get("id")) || avoid.is_some();
    if needs_lookup {
        let hint = TrackHint { artist: &h_artist, title: &h_title, duration: dur_hint };
        if force_ytdlp {
            let search_key = recording_cache_key(&query, Some(&hint));
            ctx.stream_cache.lock().unwrap().remove(&search_key);
        }
        url = lookup_recording(ctx, &query, Some(&hint), avoid).await?;
        // The track may already be saved for offline under its YouTube id.
        if !for_share
            && !force_ytdlp
            && let Some((key, _)) = crate::cache::find(ctx, &crate::cache::key_for(&url))
        {
            let local = format!("http://127.0.0.1:{}/api/local-track?id={}", ctx.port, urlencode(&key));
            return Ok(json!({ "success": true, "isLocal": true, "streamUrl": local, "rawStreamUrl": local, "proxyUrl": local, "isHls": false }));
        }
    }
    let raw = match resolve_direct_inner(ctx, &url, force_ytdlp).await {
        Ok(r) => r,
        Err(first_err) => {
            let low_err = first_err.to_ascii_lowercase();
            let can_fallback_meta = !needs_lookup
                && !h_title.trim().is_empty()
                && (low_err.contains("drm")
                    || low_err.contains("unavailable")
                    || low_err.contains("private video"));
            if can_fallback_meta {
                let hint = TrackHint { artist: &h_artist, title: &h_title, duration: dur_hint };
                let alt = lookup_recording(ctx, &query, Some(&hint), Some(&crate::cache::key_for(&url))).await.ok();
                if let Some(alt_url) = alt.filter(|u| is_direct_stream_url(u))
                    && let Ok(alt_raw) = resolve_direct_inner(ctx, &alt_url, force_ytdlp).await
                {
                    url = alt_url;
                    alt_raw
                } else {
                    return Err(humanize_ytdlp_error(&first_err));
                }
            } else {
                return Err(humanize_ytdlp_error(&first_err));
            }
        }
    };
    let resolved_id = crate::cache::key_for(&url);
    let is_hls = raw.contains(".m3u8");
    let proxied = format!("http://127.0.0.1:{}/api/audio-proxy?url={}", ctx.port, urlencode(&raw));
    if for_share {
        return Ok(json!({ "success": true, "streamUrl": raw, "shareWebUrl": url }));
    }
    // Nothing is saved here: tracks go to the offline library only when they are liked (see offline_save).
    Ok(json!({
        "success": true, "isLocal": false,
        "streamUrl": if is_hls { raw.clone() } else { proxied.clone() },
        "rawStreamUrl": raw, "proxyUrl": proxied, "isHls": is_hls,
        "resolvedId": if valid_video_id(&resolved_id) { json!(resolved_id) } else { Value::Null }
    }))
}

pub fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn custom_lyrics_path(ctx: &Ctx, title: &str, artist: &str) -> std::path::PathBuf {
    let key = format!("{}\u{1}{}", title.trim().to_lowercase(), artist.trim().to_lowercase());
    let dir = ctx.data_dir.join("lyrics-custom");
    let _ = std::fs::create_dir_all(&dir);
    dir.join(format!("{}.lrc", crate::sha256_hex16(&key)))
}

fn legacy_custom_lyrics_path(ctx: &Ctx, title: &str, artist: &str) -> std::path::PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    format!("{}\u{1}{}", title.trim().to_lowercase(), artist.trim().to_lowercase()).hash(&mut h);
    ctx.data_dir
        .join("lyrics-custom")
        .join(format!("{:016x}.lrc", h.finish()))
}

/// "Song (feat. X) - 2011 Remaster" -> "song": what two spellings of a title have in common.
fn base_title(t: &str) -> String {
    let mut out = String::new();
    let mut depth = 0i32;
    for c in t.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1).max(0),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let low = out.to_lowercase();
    let cut = [" - ", " – ", " — "].iter().filter_map(|d| low.find(d)).min().unwrap_or(low.len());
    low[..cut].chars().filter(|c| c.is_alphanumeric()).collect()
}

/// The LRCLIB entry that is really this recording: same title, same artist and (above all) the same length, so the timing fits.
/// Returns the text, whether it is timed and how many seconds its length differs from the track's.
async fn lrclib_best(ctx: &Ctx, title: &str, artist: &str, dur: f64) -> Option<(String, bool, f64)> {
    let ua = "Jeem";
    let mut items: Vec<Value> = Vec::new();
    let get_url = format!(
        "https://lrclib.net/api/get?track_name={}&artist_name={}{}",
        urlencode(title),
        urlencode(artist),
        if dur > 0.0 { format!("&duration={}", dur.round()) } else { String::new() }
    );
    let search_url = format!("https://lrclib.net/api/search?track_name={}&artist_name={}", urlencode(title), urlencode(artist));
    let loose_url = format!("https://lrclib.net/api/search?q={}", urlencode(&format!("{artist} {title}")));
    let (g, sr, lo) = tokio::join!(
        async { ctx.client.get(get_url).header("User-Agent", ua).timeout(Duration::from_secs(8)).send().await.ok()?.json::<Value>().await.ok() },
        async { ctx.client.get(search_url).header("User-Agent", ua).timeout(Duration::from_secs(8)).send().await.ok()?.json::<Value>().await.ok() },
        async { ctx.client.get(loose_url).header("User-Agent", ua).timeout(Duration::from_secs(8)).send().await.ok()?.json::<Value>().await.ok() }
    );
    if let Some(v) = g.filter(|v| v.get("id").is_some()) {
        items.push(v);
    }
    for list in [sr, lo].into_iter().flatten() {
        if let Value::Array(a) = list {
            items.extend(a);
        }
    }
    let want_title = base_title(title);
    let want_artists: Vec<String> = artist
        .split([',', '&', ';', '/'])
        .map(|a| a.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>())
        .filter(|a| !a.is_empty())
        .collect();
    let mut best: Option<(f64, &Value, f64)> = None;
    for it in &items {
        if it.get("instrumental").and_then(Value::as_bool).unwrap_or(false) {
            continue;
        }
        let synced = !text(it.get("syncedLyrics")).is_empty();
        let plain = !text(it.get("plainLyrics")).is_empty();
        if !synced && !plain {
            continue;
        }
        let got = base_title(text(it.get("trackName")));
        let mut score = if got == want_title {
            4.0
        } else if !got.is_empty() && !want_title.is_empty() && (got.contains(&want_title) || want_title.contains(&got)) {
            2.0
        } else {
            -6.0
        };
        if !same_version(title, text(it.get("trackName"))) {
            score -= 5.0;
        }
        let who: String = text(it.get("artistName")).to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
        score += if want_artists.is_empty() || want_artists.iter().any(|a| who.contains(a.as_str()) || a.contains(who.as_str())) { 2.0 } else { -2.0 };
        if synced {
            score += 2.0;
        }
        let their = it.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
        let mut diff = if dur > 0.0 && their > 0.0 { (their - dur).abs() } else { 0.0 };
        // The listed length can be wrong (the timing of a studio version under a live recording's length): the timing itself tells.
        if synced && dur > 0.0 {
            let over = last_timestamp(text(it.get("syncedLyrics"))) - dur;
            if over > 3.0 {
                score -= 10.0;
                diff = diff.max(over);
            }
        }
        if dur > 0.0 && their > 0.0 {
            score += if diff <= 1.0 { 5.0 } else if diff <= 2.0 { 4.0 } else if diff <= 4.0 { 2.0 } else if diff <= 8.0 { -1.0 } else { -4.0 };
        }
        if best.as_ref().is_none_or(|b| score > b.0) {
            best = Some((score, it, diff));
        }
    }
    let (score, it, diff) = best?;
    if score < 1.0 {
        return None;
    }
    let synced = text(it.get("syncedLyrics"));
    if !synced.is_empty() {
        Some((synced.to_string(), true, diff))
    } else {
        Some((text(it.get("plainLyrics")).to_string(), false, diff))
    }
}

/// Lyrics for a track. The sources are tried in turn until one has them: LRCLIB (the recording with the same length), NetEase, then
/// plain text from LRCLIB or Genius. `approx` is set when the timing may be a little off.
pub async fn lyrics(ctx: &Ctx, title: &str, artist: &str, duration: &str) -> Value {
    let empty = json!({ "success": true, "lyrics": "", "isCustom": false, "isExplicit": false });
    if title.trim().is_empty() {
        return empty;
    }
    if let Ok(custom) = std::fs::read_to_string(custom_lyrics_path(ctx, title, artist))
        .or_else(|_| std::fs::read_to_string(legacy_custom_lyrics_path(ctx, title, artist)))
    {
        return json!({ "success": true, "lyrics": custom, "isCustom": true, "isExplicit": false });
    }
    let dur = duration.parse::<f64>().unwrap_or(0.0);
    let is_timed = |t: &str| t.lines().filter(|l| l.trim_start().starts_with('[') && l.contains(':')).count() >= 4;
    let mut found = String::new();
    let mut approx = false;
    let mut unsynced = false;
    let mut length_off = 0.0;
    if let Some((text, timed, diff)) = lrclib_best(ctx, title, artist, dur).await {
        approx = timed && dur > 0.0 && diff > 3.5;
        length_off = if timed { diff } else { 0.0 };
        found = text;
    }
    // LRCLIB has no timed text, or only for a recording of another length: the second source is asked.
    if (!is_timed(&found) || approx)
        && let Some(lrc) = crate::extras::netease_lrc(ctx, title, artist, dur).await
    {
        found = lrc;
        approx = false;
        length_off = 0.0;
    }
    // The only timed text is for a recording that is clearly another one (a studio version for a live track...):
    // its timing would be wrong all the way through, so the words are shown without timing instead.
    if is_timed(&found) && dur > 0.0 {
        let over = last_timestamp(&found) - dur;
        if over > 3.0 {
            length_off = length_off.max(over);
            approx = true;
        }
    }
    if is_timed(&found) && dur > 0.0 && length_off > 6.0 {
        found = strip_times(&found);
        approx = false;
        unsynced = true;
    }
    // Still nothing: plain text from Genius, so the track at least shows its words.
    if found.trim().is_empty()
        && let Some(text) = crate::extras::genius_plain(ctx, title, artist).await
    {
        found = text;
    }
    json!({ "success": true, "lyrics": found, "isCustom": false, "isExplicit": false, "approx": approx, "unsynced": unsynced })
}

fn dz_track(it: &Value, i: usize) -> Value {
    let cover = ["cover_xl", "cover_big", "cover_medium"]
        .iter()
        .map(|k| text(it.pointer(&format!("/album/{k}"))))
        .find(|s| !s.is_empty())
        .unwrap_or("")
        .to_string();
    json!({
        "id": format!("dz-{}", it.get("id").and_then(Value::as_u64).unwrap_or(0)),
        "title": text(it.get("title")), "artist": text(it.pointer("/artist/name")),
        "thumbnail": cover, "cover": cover,
        "duration": it.get("duration").and_then(Value::as_u64).unwrap_or(0),
        "platform": "ytmusic", "url": "", "rank": i
    })
}

// "66.1M" for "Artist • 66.1M monthly audience" on YouTube Music; None when the artist is not found there.
pub async fn ytm_monthly_audience(ctx: &Ctx, name: &str) -> Option<String> {
    let body = json!({
        "context": { "client": { "clientName": "WEB_REMIX", "clientVersion": "1.20250101.01.00", "hl": "en", "gl": "US" } },
        "query": name,
        "params": "EgWKAQIgAWoMEA4QChADEAQQCRAF"
    });
    let root: Value = ctx
        .client
        .post("https://music.youtube.com/youtubei/v1/search?prettyPrint=false")
        .header("Origin", "https://music.youtube.com")
        .header("Referer", "https://music.youtube.com/")
        .header("User-Agent", UA)
        .timeout(Duration::from_secs(8))
        .json(&body)
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;
    let want: String = name.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
    let sections = root
        .pointer("/contents/tabbedSearchResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents")
        .and_then(Value::as_array)?;
    for section in sections {
        for wrap in section.pointer("/musicShelfRenderer/contents").and_then(Value::as_array).into_iter().flatten() {
            let Some(cols) = wrap.pointer("/musicResponsiveListItemRenderer/flexColumns").and_then(Value::as_array) else { continue };
            let col = |i: usize| runs_text(cols.get(i).and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs"))).concat();
            let got: String = col(0).to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
            if got != want {
                continue;
            }
            let sub = col(1);
            let part = sub.split(" • ").find(|p| p.contains("monthly audience"))?;
            return Some(part.replace("monthly audience", "").trim().to_string());
        }
    }
    None
}

pub async fn artist_info(ctx: &Ctx, name: &str) -> Value {
    let clean = name.replace(" - Topic", "").trim().to_string();
    let mut artist = json!({
        "name": clean, "bio": "", "avatar": "", "banner": "", "albums": [],
        "isVerified": false, "isKnownArtist": false, "fans": 0, "monthlyListeners": "", "tracks": []
    });
    if clean.is_empty() {
        return artist;
    }
    let search = format!("https://api.deezer.com/search/artist?q={}&limit=1", urlencode(&clean));
    let Ok(r) = ctx.client.get(search).timeout(Duration::from_secs(6)).send().await else { return artist };
    let Ok(root) = r.json::<Value>().await else { return artist };
    let Some(a) = root.pointer("/data/0") else { return artist };
    let id = a.get("id").and_then(Value::as_u64).unwrap_or(0);
    artist["name"] = json!(text(a.get("name")));
    artist["avatar"] = json!(text(a.get("picture_xl")));
    artist["banner"] = json!(text(a.get("picture_xl")));
    artist["fans"] = json!(a.get("nb_fan").and_then(Value::as_u64).unwrap_or(0));
    artist["isKnownArtist"] = json!(true);
    artist["deezerId"] = json!(id);
    let top = format!("https://api.deezer.com/artist/{id}/top?limit=50");
    let display_name = text(a.get("name")).to_string();
    let (top_res, releases, audience) = tokio::join!(
        async { ctx.client.get(top).timeout(Duration::from_secs(8)).send().await.ok()?.json::<Value>().await.ok() },
        dz_releases(ctx, id, &display_name),
        ytm_monthly_audience(ctx, &display_name)
    );
    if let Some(a) = audience {
        artist["monthlyListeners"] = json!(format!("{a} monthly listeners"));
        artist["monthlyAudience"] = json!(a);
    }
    if let Some(items) = top_res.as_ref().and_then(|v| v.get("data")).and_then(Value::as_array) {
        artist["tracks"] = Value::Array(items.iter().enumerate().map(|(i, it)| dz_track(it, i)).collect());
    }
    artist["albums"] = Value::Array(releases);
    artist
}

async fn dz_releases(ctx: &Ctx, id: u64, artist_name: &str) -> Vec<Value> {
    let url = format!("https://api.deezer.com/artist/{id}/albums?limit=100");
    let Some(v) = async { ctx.client.get(url).timeout(Duration::from_secs(8)).send().await.ok()?.json::<Value>().await.ok() }.await else {
        return Vec::new();
    };
    let mut list: Vec<(String, Value)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for it in v.get("data").and_then(Value::as_array).cloned().unwrap_or_default() {
        let title = text(it.get("title")).to_string();
        let kind = text(it.get("record_type")).to_string();
        if title.is_empty() || !seen.insert(format!("{}:{}", title.to_lowercase(), kind)) {
            continue;
        }
        let date = text(it.get("release_date")).to_string();
        let cover = ["cover_xl", "cover_big", "cover_medium"].iter().map(|k| text(it.get(*k))).find(|s| !s.is_empty()).unwrap_or("").to_string();
        list.push((date.clone(), json!({
            "id": it.get("id").and_then(Value::as_u64).map(|n| format!("dz:{n}")).unwrap_or_default(),
            "title": title, "artist": artist_name, "cover": cover,
            "year": date.chars().take(4).collect::<String>(), "releaseDate": date, "recordType": kind,
            "source": "deezer"
        })));
    }
    list.sort_by(|a, b| b.0.cmp(&a.0));
    list.into_iter().map(|(_, v)| v).collect()
}

fn norm_artist_name(s: &str) -> String {
    s.to_lowercase()
        .replace('ё', "е")
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

fn clean_itunes_release(it: &Value, fallback_artist: &str) -> Option<Value> {
    if text(it.get("wrapperType")) != "collection" {
        return None;
    }
    let raw_title = text(it.get("collectionName")).trim().to_string();
    let raw_date = text(it.get("releaseDate")).trim();
    if raw_title.is_empty() || raw_date.starts_with("0000") {
        return None;
    }
    let date_slice = raw_date.get(..10)?;
    let date = date_slice.to_string();
    let cover = text(it.get("artworkUrl100")).replace("100x100", "600x600");
    if cover.is_empty() {
        return None;
    }
    let lower = raw_title.to_ascii_lowercase();
    let track_count = it.get("trackCount").and_then(Value::as_u64).unwrap_or(0);
    let (title, record_type) = if lower.ends_with(" - single") {
        let end = raw_title.len().saturating_sub(9);
        (raw_title.get(..end).unwrap_or(&raw_title).trim().to_string(), "single")
    } else if lower.ends_with(" - ep") {
        let end = raw_title.len().saturating_sub(5);
        (raw_title.get(..end).unwrap_or(&raw_title).trim().to_string(), "ep")
    } else if track_count > 0 && track_count <= 3 {
        (raw_title, "single")
    } else if track_count > 3 && track_count <= 6 {
        (raw_title, "ep")
    } else {
        (raw_title, "album")
    };
    if title.is_empty() {
        return None;
    }
    let artist = {
        let a = text(it.get("artistName")).trim();
        if a.is_empty() { fallback_artist.to_string() } else { a.to_string() }
    };
    Some(json!({
        "id": it.get("collectionId").and_then(Value::as_u64).map(|n| n.to_string()).unwrap_or_default(),
        "title": title,
        "artist": artist,
        "cover": cover,
        "year": date.chars().take(4).collect::<String>(),
        "releaseDate": date,
        "recordType": record_type,
        "trackCount": track_count,
        "source": "itunes"
    }))
}

async fn itunes_artist_releases(client: &reqwest::Client, name: &str, want: &str) -> Vec<Value> {
    let search = format!(
        "https://itunes.apple.com/search?term={}&entity=musicArtist&limit=5",
        urlencode(name)
    );
    let Ok(resp) = client.get(search).timeout(Duration::from_secs(8)).send().await else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(root) = resp.json::<Value>().await else {
        return Vec::new();
    };
    let Some(hit) = root
        .get("results")
        .and_then(Value::as_array)
        .and_then(|arr| arr.iter().find(|a| norm_artist_name(text(a.get("artistName"))) == want))
    else {
        return Vec::new();
    };
    let Some(artist_id) = hit.get("artistId").and_then(Value::as_u64) else {
        return Vec::new();
    };
    let display = text(hit.get("artistName")).trim().to_string();
    let lookup = format!("https://itunes.apple.com/lookup?id={artist_id}&entity=album&limit=60");
    let Ok(lresp) = client.get(lookup).timeout(Duration::from_secs(8)).send().await else {
        return Vec::new();
    };
    if !lresp.status().is_success() {
        return Vec::new();
    }
    let Ok(lroot) = lresp.json::<Value>().await else {
        return Vec::new();
    };
    let mut out: Vec<Value> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for it in lroot.get("results").and_then(Value::as_array).cloned().unwrap_or_default() {
        let Some(rel) = clean_itunes_release(&it, &display) else { continue };
        let key = norm_artist_name(text(rel.get("title")));
        if !key.is_empty() && seen.insert(key) {
            out.push(rel);
        }
    }
    out.sort_by(|a, b| text(b.get("releaseDate")).cmp(text(a.get("releaseDate"))));
    out.truncate(3);
    out
}

async fn deezer_artist_releases(client: &reqwest::Client, name: &str, want: &str) -> Vec<Value> {
    let search = format!("https://api.deezer.com/search/artist?q={}&limit=5", urlencode(name));
    let Ok(resp) = client.get(search).timeout(Duration::from_secs(6)).send().await else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(root) = resp.json::<Value>().await else {
        return Vec::new();
    };
    let Some(hit) = root
        .get("data")
        .and_then(Value::as_array)
        .and_then(|arr| arr.iter().find(|a| norm_artist_name(text(a.get("name"))) == want))
    else {
        return Vec::new();
    };
    let Some(id) = hit.get("id").and_then(Value::as_u64) else {
        return Vec::new();
    };
    let display = text(hit.get("name")).to_string();
    let url = format!("https://api.deezer.com/artist/{id}/albums?limit=100");
    let Ok(aresp) = client.get(url).timeout(Duration::from_secs(6)).send().await else {
        return Vec::new();
    };
    if !aresp.status().is_success() {
        return Vec::new();
    }
    let Ok(v) = aresp.json::<Value>().await else {
        return Vec::new();
    };
    let mut out: Vec<Value> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for it in v.get("data").and_then(Value::as_array).cloned().unwrap_or_default() {
        let title = text(it.get("title")).to_string();
        let date = text(it.get("release_date")).to_string();
        let key = norm_artist_name(&title);
        if title.is_empty() || date.len() < 4 || date.starts_with("0000") || !seen.insert(key) {
            continue;
        }
        let cover = ["cover_xl", "cover_big", "cover_medium"]
            .iter()
            .map(|k| text(it.get(*k)))
            .find(|s| !s.is_empty())
            .unwrap_or("")
            .to_string();
        if cover.is_empty() {
            continue;
        }
        out.push(json!({
            "id": it.get("id").and_then(Value::as_u64).map(|n| format!("dz:{n}")).unwrap_or_default(),
            "title": title, "artist": display, "cover": cover,
            "year": date.chars().take(4).collect::<String>(), "releaseDate": date,
            "recordType": text(it.get("record_type")), "source": "deezer"
        }));
    }
    out.sort_by(|a, b| text(b.get("releaseDate")).cmp(text(a.get("releaseDate"))));
    out.truncate(3);
    out
}

/// Newest releases of the given artists (up to three per artist), newest first.
/// Uses iTunes Search API first (reliable worldwide) and falls back to Deezer if needed.
pub async fn new_releases(ctx: &Ctx, artists: &[String], force_refresh: bool) -> Vec<Value> {
    const REL_TTL: Duration = Duration::from_secs(2 * 3600);
    let mut seen_artists = std::collections::HashSet::new();
    let mut cached_all: Vec<Value> = Vec::new();
    let mut todo: Vec<(String, String, String)> = Vec::new();

    for raw in artists.iter() {
        let name = raw.replace(" - Topic", "").trim().to_string();
        if name.is_empty() {
            continue;
        }
        let want = norm_artist_name(&name);
        if want.is_empty() || !seen_artists.insert(want.clone()) {
            continue;
        }
        if seen_artists.len() > 14 {
            break;
        }
        let cache_key = format!("newrel:{want}");
        if !force_refresh {
            let hit = ctx
                .search_cache
                .lock()
                .unwrap()
                .get(&cache_key)
                .filter(|(t, _)| t.elapsed() < REL_TTL)
                .map(|(_, v)| v.clone());
            if let Some(list) = hit {
                cached_all.extend(list);
                continue;
            }
        }
        todo.push((cache_key, name, want));
    }

    let mut all: Vec<Value> = cached_all;
    // Fetch in small parallel chunks so we stay fast without triggering upstream rate limits.
    for chunk in todo.chunks(4) {
        let mut handles = Vec::with_capacity(chunk.len());
        for (cache_key, name, want) in chunk {
            let client = ctx.client.clone();
            let cache_key = cache_key.clone();
            let name = name.clone();
            let want = want.clone();
            handles.push((
                cache_key,
                tauri::async_runtime::spawn(async move {
                    let mut list = itunes_artist_releases(&client, &name, &want).await;
                    if list.is_empty() {
                        list = deezer_artist_releases(&client, &name, &want).await;
                    }
                    list
                }),
            ));
        }
        for (cache_key, h) in handles {
            if let Ok(list) = h.await
                && !list.is_empty()
            {
                insert_search_cache(ctx, cache_key, list.clone());
                all.extend(list);
            }
        }
    }

    let mut dedup = std::collections::HashSet::new();
    all.sort_by(|a, b| text(b.get("releaseDate")).cmp(text(a.get("releaseDate"))));
    all.retain(|it| {
        let k = format!(
            "{}:{}",
            norm_artist_name(text(it.get("artist"))),
            norm_artist_name(text(it.get("title")))
        );
        dedup.insert(k)
    });
    all
}

/// Every track from the artist's releases, newest release first.
pub async fn artist_all_tracks(ctx: &Ctx, id: u64, artist_name: &str) -> Vec<Value> {
    if id == 0 {
        return Vec::new();
    }
    let releases: Vec<Value> = dz_releases(ctx, id, artist_name).await.into_iter().take(40).collect();
    let mut handles = Vec::new();
    for rel in &releases {
        let client = ctx.client.clone();
        let rid = text(rel.get("id")).strip_prefix("dz:").unwrap_or(text(rel.get("id"))).to_string();
        handles.push(tauri::async_runtime::spawn(async move {
            let url = format!("https://api.deezer.com/album/{rid}/tracks?limit=100");
            client.get(url).timeout(Duration::from_secs(10)).send().await.ok()?.json::<Value>().await.ok()
        }));
    }
    let mut out: Vec<Value> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (rel, h) in releases.iter().zip(handles) {
        let Ok(Some(v)) = h.await else { continue };
        for it in v.get("data").and_then(Value::as_array).cloned().unwrap_or_default() {
            let title = text(it.get("title")).to_string();
            let key: String = title.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
            if title.is_empty() || !seen.insert(key) {
                continue;
            }
            let who = text(it.pointer("/artist/name"));
            out.push(json!({
                "id": format!("dz-{}", it.get("id").and_then(Value::as_u64).unwrap_or(0)),
                "title": title, "artist": if who.is_empty() { artist_name } else { who },
                "thumbnail": text(rel.get("cover")), "cover": text(rel.get("cover")),
                "album": text(rel.get("title")), "releaseDate": text(rel.get("releaseDate")),
                "duration": it.get("duration").and_then(Value::as_u64).unwrap_or(0),
                "platform": "ytmusic", "url": ""
            }));
        }
    }
    out
}

// ---- "Top moment": the most replayed part of a track, from YouTube's own "Most replayed" data ----

fn moments_path(ctx: &Ctx) -> std::path::PathBuf {
    ctx.data_dir.join("top-moments.json")
}

fn moments_load(ctx: &Ctx) -> serde_json::Map<String, Value> {
    std::fs::read_to_string(moments_path(ctx))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

/// Returns `{ time, views }`: `time` is null when YouTube has no replay data for the video.
pub async fn top_moment(ctx: &Arc<Ctx>, id: &str, url: &str, query: &str) -> Value {
    let Ok(page) = page_url_for(ctx, id, url, query).await else {
        return json!({ "success": false });
    };
    let Ok(valid_page) = crate::net::validate_host_url(&page, &["youtube.com", "youtu.be"]) else {
        return json!({ "success": true, "time": null });
    };
    let page = if valid_page.host_str().is_some_and(|h| h.eq_ignore_ascii_case("youtu.be")) {
        let vid = valid_page.path().trim_matches('/');
        if valid_video_id(vid) {
            format!("https://www.youtube.com/watch?v={vid}")
        } else {
            return json!({ "success": true, "time": null });
        }
    } else {
        valid_page.to_string()
    };
    if !page.contains("youtube.com/watch") {
        return json!({ "success": true, "time": null });
    }
    let key = crate::cache::key_for(&page);
    {
        let _lock = ctx.moments_lock.lock().unwrap();
        if let Some(saved) = moments_load(ctx).get(&key) {
            return json!({ "success": true, "time": saved.get("time").cloned().unwrap_or(Value::Null), "views": saved.get("views").cloned().unwrap_or(Value::Null) });
        }
    }
    let ctx2 = ctx.clone();
    let info = tauri::async_runtime::spawn_blocking(move || -> Option<Value> {
        let mut cmd = tools::ytdlp_command(&ctx2);
        cmd.args(["-J", "--no-warnings", "--no-playlist", "--skip-download", "--"]).arg(&page);
        serde_json::from_str::<Value>(&tools::run_cmd(cmd).ok()?).ok()
    })
    .await
    .ok()
    .flatten();
    let Some(info) = info else { return json!({ "success": false }) };
    let duration = info.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
    // The first seconds are always "most replayed" (everyone starts there): look past the intro.
    let mut best: Option<(f64, f64)> = None;
    for seg in info.get("heatmap").and_then(Value::as_array).into_iter().flatten() {
        let start = seg.get("start_time").and_then(Value::as_f64).unwrap_or(0.0);
        let value = seg.get("value").and_then(Value::as_f64).unwrap_or(0.0);
        if duration > 0.0 && (start < duration * 0.08 || start > duration * 0.95) {
            continue;
        }
        if best.is_none_or(|(_, v)| value > v) {
            best = Some((start, value));
        }
    }
    let time = best.filter(|(_, v)| *v >= 0.15).map(|(t, _)| json!(t)).unwrap_or(Value::Null);
    let views = info.get("view_count").cloned().unwrap_or(Value::Null);
    {
        let _lock = ctx.moments_lock.lock().unwrap();
        let mut all = moments_load(ctx);
        if all.len() > 3000 {
            all.clear();
        }
        all.insert(key, json!({ "time": time, "views": views }));
        let _ = crate::atomic_write(&moments_path(ctx), Value::Object(all).to_string().as_bytes());
    }
    json!({ "success": true, "time": time, "views": views })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_itunes_release_handles_unicode_safely() {
        let bad_date = json!({
            "wrapperType": "collection",
            "collectionName": "Ночь - Single",
            "releaseDate": "2026-абвгдеёж",
            "artworkUrl100": "https://example.com/100x100.jpg"
        });
        assert!(clean_itunes_release(&bad_date, "Artist").is_none());

        let good = json!({
            "wrapperType": "collection",
            "collectionId": 42,
            "collectionName": "Трек - Single",
            "artistName": "Артист",
            "releaseDate": "2026-12-01T00:00:00Z",
            "artworkUrl100": "https://example.com/100x100.jpg",
            "trackCount": 1
        });
        let rel = clean_itunes_release(&good, "Fallback").expect("valid release");
        assert_eq!(rel["title"], "Трек");
        assert_eq!(rel["recordType"], "single");
        assert_eq!(rel["releaseDate"], "2026-12-01");
    }

    #[test]
    fn stream_ttl_honors_url_expire_and_short_hls_soundcloud_ttl() {
        let now = 1_750_000_000;
        let yt_exp = now + 960;
        let yt_url = format!("https://rr1---sn-abc.googlevideo.com/videoplayback?expire={yt_exp}&id=123");
        assert_eq!(
            stream_ttl_for_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ", &yt_url, now),
            Duration::from_secs(900)
        );

        let sc_hls = "https://cf-media.sndcdn.com/playlist.m3u8?Policy=abc";
        assert_eq!(
            stream_ttl_for_url("https://soundcloud.com/a/b", sc_hls, now),
            SHORT_STREAM_TTL
        );

        let sc_signed = format!("https://cf-media.sndcdn.com/track.mp3?Expires={}", now + 660);
        assert_eq!(
            stream_ttl_for_url("https://soundcloud.com/a/b", &sc_signed, now),
            Duration::from_secs(600)
        );
    }

    #[test]
    fn public_playlist_resolves_credits_after_title_and_keeps_the_version() {
        let h = TrackHint { artist: "Repsaj", title: "MONTAGEM BAILÃO (Slowed)", duration: 116.0 };
        assert_eq!(recording_query(&h, "old"), r#""Repsaj" "MONTAGEM BAILÃO" "Slowed" -reverb -8d"#);
        let mut results = vec![
            json!({"title":"MONTAGEM BAILÃO (Slowed)", "artist":"Another Artist", "duration":116}),
            json!({"title":"Re - MONTAGEM BAILÃO (Slowed)", "artist":"Another Artist", "duration":116}),
            json!({"title":"Repsaj - MONTAGEM BAILÃO (Slowed + Reverb)", "artist":"Channel", "duration":117}),
            json!({"title":"Repsaj - MONTAGEM BAILÃO (Perfect Slowed + Slowed)", "artist":"Channel", "duration":110}),
            json!({"title":"MONTAGEM BAILÃO (Slowed) - Repsaj", "artist":"Channel", "duration":343}),
        ];
        assert!(exact_match(&results, &h).is_none());
        results.push(json!({"id":"right","title":"MONTAGEM BAILÃO (Slowed) - Repsaj", "artist":"Channel", "duration":117}));
        assert_eq!(exact_match(&results, &h).unwrap()["id"], "right");
    }

    #[test]
    fn failed_recording_is_excluded_even_when_it_is_the_top_result() {
        let h = TrackHint { artist: "Artist", title: "Song (Ultra Slowed)", duration: 104.0 };
        let mut results = vec![
            json!({"id":"aaaaaaaaaaa","artist":"Artist","title":"Song (Ultra Slowed)","duration":104}),
            json!({"url":"https://www.youtube.com/watch?v=aaaaaaaaaaa","artist":"Artist","title":"Song (Ultra Slowed)","duration":104}),
            json!({"id":"bbbbbbbbbbb","artist":"Artist","title":"Song (Slowed)","duration":104}),
        ];
        assert!(pick_recording(results.clone(), Some(&h), Some("aaaaaaaaaaa")).is_none());
        results.push(json!({"id":"ccccccccccc","artist":"Label","title":"Song (Ultra Slowed) — Artist","duration":106}));
        assert_eq!(pick_recording(results, Some(&h), Some("aaaaaaaaaaa")).unwrap()["id"], "ccccccccccc");
    }

    #[test]
    fn wider_search_finds_late_matches_without_playing_modified_audio() {
        let h = TrackHint { artist:"MXZI", title:"MONTAGEM TOMADA (Ultra Slowed)", duration:106.0 };
        let mut results = vec![json!({"title":"MONTAGEM TOMADA (8D Ultra Slowed)", "artist":"MXZI", "duration":107}); 19];
        results[0] = json!({"title":"MONTAGEM TOMADA (Super Slowed)", "artist":"MXZI", "duration":106});
        results[1] = json!({"title":"MONTAGEM TOMADA (Ultra Slowed)", "artist":"", "duration":106});
        results[2] = json!({"title":"MONTAGEM TOMADA (Ultra Slowed)", "artist":"MXZI", "duration":300});
        assert!(exact_match(&results, &h).is_none());
        results.push(json!({"id":"late","title":"MXZI - MONTAGEM TOMADA (Ultra Slowed)", "artist":"Channel", "duration":108}));
        assert_eq!(exact_match(&results, &h).unwrap()["id"], "late");
        let other = TrackHint { artist:"MXZI", title:"MONTAGEM TOMADA (Slowed)", duration:106.0 };
        assert_ne!(recording_cache_key("same", Some(&h)), recording_cache_key("same", Some(&other)));
        assert_ne!(recording_cache_key("same", Some(&h)), recording_cache_key("same", None));
        let regular = TrackHint { artist:"Artist", title:"Song", duration:123.0 };
        assert_eq!(recording_query(&regular, "Artist Song"), "Artist Song");
    }

    #[test]
    fn direct_stream_url_and_catalog_ids_reject_drm_sites_and_11_char_catalog_prefixes() {
        assert!(is_direct_stream_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ"));
        assert!(is_direct_stream_url("https://music.youtube.com/watch?v=dQw4w9WgXcQ&list=RDAMVMdQw4w9WgXcQ"));
        assert!(is_direct_stream_url("https://youtu.be/dQw4w9WgXcQ?si=abc"));
        assert!(is_direct_stream_url("https://www.youtube.com/shorts/dQw4w9WgXcQ"));
        assert!(is_direct_stream_url("https://soundcloud.com/artist/track-name"));
        assert!(is_direct_stream_url("https://on.soundcloud.com/AbCdEf123"));

        // Catalog / DRM sites and collection pages must never go directly into yt-dlp
        assert!(!is_direct_stream_url("https://www.deezer.com/track/3135556"));
        assert!(!is_direct_stream_url("https://open.spotify.com/track/4uLU6hMCjMI75M1A2tKUQC"));
        assert!(!is_direct_stream_url("https://music.apple.com/us/album/starlight/123?i=456"));
        assert!(!is_direct_stream_url("https://music.yandex.ru/album/123/track/456"));
        assert!(!is_direct_stream_url("https://tidal.com/browse/track/12345"));
        assert!(!is_direct_stream_url("https://www.youtube.com/playlist?list=PL12345"));
        assert!(!is_direct_stream_url("https://music.youtube.com/search?q=starlight"));
        assert!(!is_direct_stream_url("https://soundcloud.com/artist/sets/my-album"));

        // 11-char catalog IDs like dz-31355560 or ym-12345678 must not masquerade as YouTube video IDs
        assert!(valid_video_id("dQw4w9WgXcQ"));
        assert!(is_catalog_id("dz-31355560"));
        assert!(!valid_video_id("dz-31355560"));
        assert!(!valid_video_id("ym-12345678"));
        assert!(!valid_video_id("am-12345678"));
        assert!(!valid_video_id("sp_12345678"));

        assert_eq!(
            humanize_ytdlp_error("ERROR: [DRM] The requested site is known to use DRM protection. It will NOT be supported."),
            "This source uses DRM protection and cannot be streamed directly"
        );

        // Regular YouTube uploads titled "Artist - Song (Official Audio)" on label channels match exact_match,
        // while remixes/slowed edits and remaster suffixes on normal titles are still distinguished properly.
        let hint = TrackHint { artist: "RAIZHELL", title: "Nitrous", duration: 133.0 };
        let yt_candidates = vec![
            json!({ "id": "wrong111111", "title": "RAIZHELL - Nitrous (Slowed + Reverb)", "artist": "Trash", "duration": 134.0 }),
            json!({ "id": "right222222", "title": "RAIZHELL - Nitrous (Official Audio)", "artist": "Trash", "duration": 133.0 }),
        ];
        let matched = exact_match(&yt_candidates, &hint).expect("should match label-channel Artist - Song upload");
        assert_eq!(matched["id"], "right222222");

        let muse_hint = TrackHint { artist: "Muse", title: "Starlight", duration: 240.0 };
        let remaster = vec![json!({ "id": "muse3333333", "title": "Starlight - 2006 Remaster", "artist": "Muse", "duration": 241.0 })];
        assert_eq!(exact_match(&remaster, &muse_hint).unwrap()["id"], "muse3333333");
    }
}
