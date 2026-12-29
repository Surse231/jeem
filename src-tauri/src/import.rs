// Playlist imports: YouTube / SoundCloud (yt-dlp), Deezer, Spotify (public embed page), Apple Music, Yandex Music.
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::{Ctx, extras, tools};

type Reply = (u16, Value);

fn s(v: Option<&Value>) -> &str {
    v.and_then(Value::as_str).unwrap_or("")
}

fn err(status: u16, code: &str, msg: &str) -> Reply {
    (
        status,
        json!({ "success": false, "code": code, "error": msg, "status": status }),
    )
}

const MAX_IMPORT_BYTES: usize = 10 * 1024 * 1024;

const YANDEX_HOSTS: &[&str] = &[
    "music.yandex.ru",
    "music.yandex.by",
    "music.yandex.kz",
    "music.yandex.uz",
    "music.yandex.com",
];

fn decode_gzip_bytes(bytes: &[u8], is_gzip: bool) -> Result<Vec<u8>, u16> {
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(502u16);
    }
    if is_gzip || bytes.starts_with(&[0x1f, 0x8b]) {
        let decoder = flate2::read::GzDecoder::new(bytes);
        let mut limited = std::io::Read::take(decoder, MAX_IMPORT_BYTES as u64 + 1);
        let mut out = Vec::new();
        std::io::Read::read_to_end(&mut limited, &mut out).map_err(|_| 502u16)?;
        if out.len() > MAX_IMPORT_BYTES {
            return Err(502u16);
        }
        Ok(out)
    } else {
        Ok(bytes.to_vec())
    }
}

async fn response_bytes_gz(r: reqwest::Response) -> Result<Vec<u8>, u16> {
    let is_gzip = r
        .headers()
        .get(reqwest::header::CONTENT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.to_ascii_lowercase().contains("gzip"));
    let bytes = crate::net::read_bytes_limited(r, MAX_IMPORT_BYTES)
        .await
        .map_err(|_| 502u16)?;
    decode_gzip_bytes(&bytes, is_gzip)
}

async fn response_text_gz(r: reqwest::Response) -> Result<String, u16> {
    let raw = response_bytes_gz(r).await?;
    Ok(String::from_utf8_lossy(&raw).into_owned())
}

async fn get_json(ctx: &Ctx, url: &str) -> Option<Value> {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::ACCEPT_ENCODING,
        reqwest::header::HeaderValue::from_static("gzip"),
    );
    let r = crate::net::send_public_get_with_headers(ctx, url, headers, Duration::from_secs(30))
        .await
        .ok()?;
    let raw = response_bytes_gz(r).await.ok()?;
    serde_json::from_slice::<Value>(&raw).ok()
}

fn between<'a>(body: &'a str, start_marker: &str, end_marker: &str) -> Option<&'a str> {
    let i = body.find(start_marker)? + start_marker.len();
    let rest = &body[i..];
    let j = rest.find(end_marker)?;
    Some(&rest[..j])
}

// <script ... id="ID" ...>JSON</script>
fn script_json(body: &str, id: &str) -> Option<Value> {
    let pos = body.find(&format!("id=\"{id}\""))?;
    let after = &body[pos..];
    let start = after.find('>')? + 1;
    let end = after[start..].find("</script>")?;
    serde_json::from_str(&after[start..start + end]).ok()
}

fn parse_iso_duration(v: &str) -> f64 {
    let Some(rest) = v.strip_prefix("PT") else {
        return 0.0;
    };
    let mut total = 0.0;
    let mut num = String::new();
    for c in rest.chars() {
        match c {
            '0'..='9' | '.' => num.push(c),
            'H' => {
                total += num.parse::<f64>().unwrap_or(0.0) * 3600.0;
                num.clear();
            }
            'M' => {
                total += num.parse::<f64>().unwrap_or(0.0) * 60.0;
                num.clear();
            }
            'S' => {
                total += num.parse::<f64>().unwrap_or(0.0);
                num.clear();
            }
            _ => num.clear(),
        }
    }
    total.round()
}

pub async fn playlist_import(ctx: &Arc<Ctx>, input: &str) -> Reply {
    let mut input = input.trim().to_string();
    if let Ok(short_url) = crate::net::validate_host_url(
        &input,
        &[
            "on.soundcloud.com",
            "soundcloud.app.goo.gl",
            "link.deezer.com",
            "deezer.page.link",
            "spotify.link",
            "spoti.fi",
        ],
    ) && let Some(expanded) = crate::net::expand_short_url(ctx, short_url).await
    {
        input = expanded;
    }
    if input.starts_with("spotify:") {
        return spotify_import(ctx, &input).await;
    }
    let Ok(parsed) = reqwest::Url::parse(&input) else {
        return err(400, "unsupported", "Unsupported link");
    };
    let host = parsed.host_str().unwrap_or("").to_lowercase();
    let is = |d: &str| host == d || host.ends_with(&format!(".{d}"));

    if is("spotify.com") {
        return spotify_import(ctx, &input).await;
    }
    if is("music.apple.com") {
        return apple_import(ctx, &input).await;
    }
    if YANDEX_HOSTS.iter().any(|d| is(d)) {
        return yandex_import(ctx, &input).await;
    }
    if is("deezer.com") {
        return deezer_import(ctx, parsed.path()).await;
    }
    let soundcloud = is("soundcloud.com");
    let youtube = is("youtube.com") || host == "youtu.be";
    if !soundcloud && !youtube {
        return err(400, "unsupported", "Unsupported link");
    }
    let platform = if soundcloud {
        "soundcloud"
    } else if host == "music.youtube.com" {
        "ytmusic"
    } else {
        "youtube"
    };

    let ctx2 = ctx.clone();
    let target = input.clone();
    let data = tauri::async_runtime::spawn_blocking(move || -> Result<Value, String> {
        let mut cmd = tools::ytdlp_command(&ctx2);
        cmd.args([
            "--flat-playlist",
            "--playlist-end",
            "2000",
            "-J",
            "--no-warnings",
            "--",
        ])
        .arg(&target);
        let out = tools::run_cmd(cmd)?;
        serde_json::from_str::<Value>(&out).map_err(|e| e.to_string())
    })
    .await;
    let data = match data {
        Ok(Ok(d)) => d,
        Ok(Err(e)) => return err(502, "import_failed", &e),
        Err(e) => return err(500, "import_failed", &e.to_string()),
    };
    let entries: Vec<Value> = match data.get("entries").and_then(Value::as_array) {
        Some(a) => a.clone(),
        None => vec![data.clone()],
    };
    let mut tracks = Vec::new();
    for item in &entries {
        let id = s(item.get("id"));
        let title = s(item.get("title"));
        if id.is_empty()
            || matches!(
                title,
                "[Private video]" | "[Deleted video]" | "[Unavailable video]"
            )
        {
            continue;
        }
        let url = if youtube {
            format!("https://www.youtube.com/watch?v={id}")
        } else {
            let u = s(item.get("webpage_url"));
            if u.is_empty() {
                s(item.get("url")).to_string()
            } else {
                u.to_string()
            }
        };
        if url.is_empty() {
            continue;
        }
        let artist = ["artist", "creator", "channel", "uploader"]
            .iter()
            .map(|k| s(item.get(*k)))
            .find(|v| !v.is_empty())
            .unwrap_or("")
            .trim_end_matches(" - Topic")
            .to_string();
        let thumb = if youtube {
            format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg")
        } else {
            item.get("thumbnails")
                .and_then(Value::as_array)
                .and_then(|a| a.last())
                .map(|t| s(t.get("url")).to_string())
                .filter(|u| !u.is_empty())
                .unwrap_or_else(|| s(item.get("thumbnail")).to_string())
        };
        tracks.push(json!({
            "id": id,
            "title": title,
            "artist": artist,
            "duration": item.get("duration").and_then(Value::as_f64).unwrap_or(0.0).round(),
            "thumbnail": thumb,
            "url": url,
            "platform": platform,
            "isCached": false
        }));
    }
    if tracks.is_empty() {
        return (200, json!({ "success": false, "error": "No tracks found" }));
    }
    let mut cover = s(data
        .get("thumbnails")
        .and_then(Value::as_array)
        .and_then(|a| a.last())
        .and_then(|t| t.get("url")))
    .to_string();
    if cover.is_empty() {
        cover = s(data.get("thumbnail")).to_string();
    }
    if cover.is_empty() && tracks.len() == 1 {
        cover = s(tracks[0].get("thumbnail")).to_string();
    }
    let name = if s(data.get("title")).is_empty() {
        "Imported playlist"
    } else {
        s(data.get("title"))
    };
    (
        200,
        json!({ "success": true, "name": name, "cover": cover, "tracks": tracks }),
    )
}

async fn deezer_import(ctx: &Arc<Ctx>, path: &str) -> Reply {
    let extract_id = |seg: &str| -> String {
        path.split(seg)
            .nth(1)
            .map(|r| r.chars().take_while(|c| c.is_ascii_digit()).collect())
            .unwrap_or_default()
    };
    let (kind, id) = {
        let pid = extract_id("/playlist/");
        if !pid.is_empty() {
            ("playlist", pid)
        } else {
            let aid = extract_id("/album/");
            if !aid.is_empty() {
                ("album", aid)
            } else {
                let tid = extract_id("/track/");
                if !tid.is_empty() {
                    ("track", tid)
                } else {
                    ("", String::new())
                }
            }
        }
    };
    if id.is_empty() {
        return err(400, "unsupported", "Unsupported Deezer link");
    }
    let Some(pl) = get_json(ctx, &format!("https://api.deezer.com/{kind}/{id}")).await else {
        return err(502, "import_failed", "Deezer playlist was not found");
    };
    if pl.get("error").is_some() || pl.get("id").is_none() {
        return err(502, "import_failed", "Deezer playlist was not found");
    }
    let mut items: Vec<Value> = if kind == "track" {
        vec![pl.clone()]
    } else {
        pl.pointer("/tracks/data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let mut next = if kind == "track" {
        String::new()
    } else {
        s(pl.pointer("/tracks/next")).to_string()
    };
    let mut pages = 0;
    while !next.is_empty() && pages < 100 {
        if !next.starts_with("https://api.deezer.com/") {
            break;
        }
        let Some(page) = get_json(ctx, &next).await else {
            break;
        };
        if let Some(a) = page.get("data").and_then(Value::as_array) {
            items.extend(a.iter().cloned());
        }
        next = s(page.get("next")).to_string();
        pages += 1;
    }
    let cover = [
        "picture_xl",
        "picture_big",
        "picture",
        "cover_xl",
        "cover_big",
        "cover",
    ]
    .iter()
    .map(|k| s(pl.get(*k)))
    .find(|v| !v.is_empty())
    .unwrap_or("");
    let tracks: Vec<Value> = items
        .iter()
        .filter(|t| {
            t.get("id").is_some()
                && !s(t.get("title")).is_empty()
                && !s(t.pointer("/artist/name")).is_empty()
        })
        .map(|t| {
            let thumb = ["cover_xl", "cover_big", "cover"]
                .iter()
                .map(|k| s(t.pointer(&format!("/album/{k}"))))
                .find(|v| !v.is_empty())
                .unwrap_or(cover);
            let raw_id = t
                .get("id")
                .map(|v| v.to_string().trim_matches('"').to_string())
                .unwrap_or_default();
            json!({
                "id": format!("dz-{raw_id}"),
                "title": s(t.get("title")),
                "artist": s(t.pointer("/artist/name")),
                "album": s(t.pointer("/album/title")),
                "duration": t.get("duration").and_then(Value::as_u64).unwrap_or(0),
                "thumbnail": thumb,
                "cover": thumb,
                "url": "",
                "platform": "ytmusic",
                "isExplicit": t.get("explicit_lyrics").and_then(Value::as_bool).unwrap_or(false)
            })
        })
        .collect();
    if tracks.is_empty() {
        return err(502, "import_failed", "No tracks found in this Deezer playlist");
    }
    (
        200,
        json!({ "success": true, "name": s(pl.get("title")), "cover": cover, "tracks": tracks }),
    )
}

/* ---------- Spotify: the public embed page only (up to 100 tracks) ---------- */

pub async fn spotify_import(ctx: &Arc<Ctx>, input: &str) -> Reply {
    let mut input = input.trim().to_string();
    if let Ok(short_url) = crate::net::validate_host_url(&input, &["spotify.link", "spoti.fi"])
        && let Some(expanded) = crate::net::expand_short_url(ctx, short_url).await
    {
        input = expanded;
    }
    let kind_id = [
        ("playlist", "playlist/"),
        ("playlist", "spotify:playlist:"),
        ("album", "album/"),
        ("album", "spotify:album:"),
        ("track", "track/"),
        ("track", "spotify:track:"),
    ]
    .iter()
    .find_map(|(kind, marker)| {
        let id: String = input
            .split(marker)
            .nth(1)?
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect();
        (id.len() == 22).then_some((*kind, id))
    });
    let Some((kind, id)) = kind_id else {
        return err(400, "spotify_error", "Invalid Spotify playlist URL");
    };
    if kind == "playlist"
        && let Some(full) = crate::spotify::playlist(ctx, &id).await
    {
        return (200, full);
    }
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::ACCEPT_LANGUAGE,
        reqwest::header::HeaderValue::from_static("en-US,en;q=0.9"),
    );
    headers.insert(
        reqwest::header::ACCEPT_ENCODING,
        reqwest::header::HeaderValue::from_static("gzip"),
    );
    let resp = crate::net::send_public_get_with_headers(
        ctx,
        &format!("https://open.spotify.com/embed/{kind}/{id}"),
        headers,
        Duration::from_secs(30),
    )
    .await;
    let Ok(resp) = resp else {
        return err(504, "spotify_error", "Network error connecting to Spotify");
    };
    let status = resp.status().as_u16();
    match status {
        404 => return err(404, "spotify_not_found", "Playlist not found"),
        403 => return err(403, "spotify_forbidden", "Spotify refused the request (403)"),
        429 => return err(429, "spotify_rate_limited", "Spotify rate limited (429)"),
        200 => {}
        _ => {
            return err(
                status,
                "spotify_error",
                &format!("Spotify returned status {status}"),
            )
        }
    }
    let body = response_text_gz(resp).await.unwrap_or_default();
    let Some(data) = script_json(&body, "__NEXT_DATA__") else {
        let private = body.to_lowercase().contains("private");
        return err(
            403,
            if private {
                "spotify_forbidden"
            } else {
                "spotify_error"
            },
            if private {
                "Private playlist"
            } else {
                "Could not parse playlist"
            },
        );
    };
    let entity = data
        .pointer("/props/pageProps/state/data/entity")
        .cloned()
        .unwrap_or(Value::Null);
    let name = {
        let n = s(entity.get("name"));
        if n.is_empty() { "Spotify Playlist" } else { n }.to_string()
    };
    let cover = entity
        .pointer("/coverArt/sources/0/url")
        .or_else(|| entity.pointer("/images/0/url"))
        .and_then(Value::as_str)
        .map(String::from)
        .or_else(|| between(&body, "property=\"og:image\" content=\"", "\"").map(extras::html_unescape))
        .unwrap_or_default();
    let mut tracks: Vec<Value> = entity
        .get("trackList")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .take(100)
                .filter_map(|t| {
                    let title = s(t.get("title")).trim().to_string();
                    if title.is_empty() {
                        return None;
                    }
                    let ms = t.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
                    let art = {
                        let a = s(t.get("image"));
                        if a.is_empty() { cover.as_str() } else { a }
                    };
                    Some(json!({
                        "title": title,
                        "artist": s(t.get("subtitle")).trim(),
                        "duration": (ms / 1000.0).round(),
                        "thumbnail": art,
                        "cover": art,
                        "isUnavailable": t.pointer("/isPlayable").and_then(Value::as_bool) == Some(false)
                    }))
                })
                .collect()
        })
        .unwrap_or_default();
    if tracks.is_empty() && kind == "track" {
        let title = s(entity.get("name")).trim().to_string();
        if !title.is_empty() {
            let artist = entity
                .get("artists")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|x| s(x.get("name")))
                        .filter(|n| !n.is_empty())
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            let ms = entity.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
            tracks.push(json!({
                "title": title,
                "artist": artist,
                "duration": (ms / 1000.0).round(),
                "thumbnail": cover,
                "cover": cover
            }));
        }
    }
    if tracks.is_empty() {
        let private = body.to_lowercase().contains("private");
        return err(
            403,
            if private {
                "spotify_forbidden"
            } else {
                "spotify_error"
            },
            if private {
                "Private playlist"
            } else {
                "Could not read tracks"
            },
        );
    }
    let total = entity
        .get("totalCount")
        .and_then(Value::as_u64)
        .unwrap_or(tracks.len() as u64);
    let limited = total as usize > tracks.len();
    (
        200,
        json!({
            "success": true,
            "name": name,
            "cover": cover,
            "tracks": tracks,
            "hasMore": false,
            "total": total,
            "limited": limited
        }),
    )
}

/* ---------- Apple Music ---------- */

fn apple_art(node: &Value) -> String {
    let u = s(node
        .pointer("/artwork/dictionary/url")
        .or_else(|| node.pointer("/artwork/url")));
    u.replace("{w}x{h}bb.{f}", "600x600bb.jpg")
        .replace("{w}x{h}", "600x600")
}

struct AppleWalk {
    tracks: Vec<Value>,
    seen: std::collections::HashSet<String>,
    title: String,
    cover: String,
    total: u64,
}

fn apple_walk(node: &Value, w: &mut AppleWalk) {
    match node {
        Value::Array(a) => a.iter().for_each(|n| apple_walk(n, w)),
        Value::Object(o) => {
            if w.title.is_empty() {
                let kind = s(node.pointer("/contentDescriptor/kind"));
                let ty = s(o.get("type"));
                if kind == "playlist" || ty == "playlists" || ty == "playlist" {
                    let t = s(o.get("title")).to_string();
                    w.title = if t.is_empty() {
                        s(node.pointer("/attributes/name")).to_string()
                    } else {
                        t
                    };
                    w.cover = apple_art(node);
                } else if s(o.get("@type")) == "MusicPlaylist" {
                    w.title = s(o.get("name")).to_string();
                }
            }
            if w.total == 0 {
                w.total = o.get("trackCount").and_then(Value::as_u64).unwrap_or(0);
            }
            let kind = s(node.pointer("/contentDescriptor/kind"));
            let ty = s(o.get("type"));
            let ld = s(o.get("@type")) == "MusicRecording";
            let is_song =
                kind == "song" || kind == "music-video" || ty == "songs" || ty == "song" || ld;
            let title = if !s(o.get("title")).is_empty() {
                s(o.get("title"))
            } else if ld || ty == "songs" {
                s(o.get("name"))
            } else {
                ""
            };
            let artist = [
                s(o.get("artistName")),
                s(o.get("artist")),
                s(node.pointer("/byArtist/name")),
            ]
            .into_iter()
            .find(|v| !v.is_empty())
            .unwrap_or("");
            if is_song && !title.is_empty() && !artist.is_empty() {
                let key = format!("{}___{}", title.to_lowercase(), artist.to_lowercase());
                if w.seen.insert(key) {
                    let dur = match o.get("durationInMillis").or_else(|| o.get("duration")) {
                        Some(Value::Number(n)) => {
                            let v = n.as_f64().unwrap_or(0.0);
                            if v > 1000.0 {
                                (v / 1000.0).round()
                            } else {
                                v.round()
                            }
                        }
                        Some(Value::String(t)) if t.starts_with("PT") => parse_iso_duration(t),
                        _ => 0.0,
                    };
                    let art = apple_art(node);
                    w.tracks.push(json!({
                        "title": title,
                        "artist": artist,
                        "duration": dur,
                        "thumbnail": art,
                        "cover": art
                    }));
                }
                return;
            }
            o.values().for_each(|n| apple_walk(n, w));
        }
        _ => {}
    }
}

pub async fn apple_import(ctx: &Arc<Ctx>, input: &str) -> Reply {
    let Ok(apple_url) = crate::net::validate_host_url(input, &["music.apple.com"]) else {
        return err(400, "invalid", "Invalid Apple Music URL");
    };
    let storefront = apple_url
        .path_segments()
        .and_then(|mut s| s.next())
        .filter(|cc| cc.len() == 2 && cc.chars().all(|c| c.is_ascii_alphabetic()))
        .map(|cc| cc.to_ascii_lowercase());
    if let Some(album_id) = apple_url
        .path()
        .split("/album/")
        .nth(1)
        .and_then(|r| {
            r.split('/')
                .find(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        })
        .map(String::from)
    {
        let country_q = storefront
            .as_deref()
            .map(|cc| format!("&country={cc}"))
            .unwrap_or_default();
        if let Some(data) = get_json(
            ctx,
            &format!("https://itunes.apple.com/lookup?id={album_id}&entity=song{country_q}"),
        )
        .await
        {
            let results = data
                .get("results")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if let Some(album) = results.iter().find(|r| s(r.get("wrapperType")) == "collection") {
                let tracks: Vec<Value> = results
                    .iter()
                    .filter(|r| s(r.get("wrapperType")) == "track")
                    .map(|t| {
                        let art = {
                            let a = s(t.get("artworkUrl100"));
                            let a = if a.is_empty() {
                                s(album.get("artworkUrl100"))
                            } else {
                                a
                            };
                            a.replace("100x100", "600x600")
                        };
                        json!({
                            "title": s(t.get("trackName")),
                            "artist": if s(t.get("artistName")).is_empty() {
                                s(album.get("artistName"))
                            } else {
                                s(t.get("artistName"))
                            },
                            "duration": (t.get("trackTimeMillis").and_then(Value::as_f64).unwrap_or(0.0) / 1000.0).round(),
                            "thumbnail": art,
                            "cover": art
                        })
                    })
                    .collect();
                if !tracks.is_empty() {
                    let cover = s(album.get("artworkUrl100")).replace("100x100", "600x600");
                    let name = if s(album.get("collectionName")).is_empty() {
                        "Album"
                    } else {
                        s(album.get("collectionName"))
                    };
                    return (
                        200,
                        json!({ "success": true, "name": name, "cover": cover, "tracks": tracks }),
                    );
                }
            }
        }
    }
    if !apple_url.path().contains("pl.") {
        return err(400, "invalid", "Invalid Apple Music playlist URL");
    }
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::ACCEPT_LANGUAGE,
        reqwest::header::HeaderValue::from_static("en-US,en;q=0.9"),
    );
    headers.insert(
        reqwest::header::ACCEPT_ENCODING,
        reqwest::header::HeaderValue::from_static("gzip"),
    );
    let resp = crate::net::send_public_get_with_headers(
        ctx,
        apple_url.as_str(),
        headers,
        Duration::from_secs(30),
    )
    .await;
    let Ok(resp) = resp else {
        return err(504, "network", "network");
    };
    let status = resp.status().as_u16();
    match status {
        404 => return err(404, "not_found", "not_found"),
        429 => return err(429, "rate_limit", "rate_limit"),
        401 | 403 => return err(403, "private", "private"),
        200 => {}
        _ => {
            return err(
                status,
                "apple_error",
                &format!("Apple Music returned status {status}"),
            )
        }
    }
    let body = response_text_gz(resp).await.unwrap_or_default();
    let parsed = script_json(&body, "serialized-server-data")
        .or_else(|| script_json(&body, "schema:music-playlist"));
    let Some(parsed) = parsed else {
        return err(403, "private", "private");
    };
    let mut w = AppleWalk {
        tracks: Vec::new(),
        seen: Default::default(),
        title: String::new(),
        cover: String::new(),
        total: 0,
    };
    apple_walk(&parsed, &mut w);
    if w.title.is_empty() {
        w.title = between(&body, "property=\"og:title\" content=\"", "\"")
            .map(extras::html_unescape)
            .map(|t| t.trim_end_matches(" on Apple Music").trim().to_string())
            .unwrap_or_default();
    }
    if w.tracks.is_empty() {
        return err(403, "private", "private");
    }
    let total = if w.total == 0 {
        w.tracks.len() as u64
    } else {
        w.total
    };
    let name = if w.title.is_empty() {
        "Apple Music Playlist".to_string()
    } else {
        w.title
    };
    (
        200,
        json!({
            "success": true,
            "name": name,
            "cover": w.cover,
            "hasMore": total as usize > w.tracks.len(),
            "total": total,
            "tracks": w.tracks
        }),
    )
}

/* ---------- Yandex Music ---------- */

const YANDEX_API: &str = "https://api.music.yandex.net";

async fn yandex_decode_json(r: reqwest::Response) -> Result<Value, u16> {
    let raw = response_bytes_gz(r).await?;
    serde_json::from_slice::<Value>(&raw).map_err(|_| 502u16)
}

async fn yandex_get(ctx: &Ctx, path: &str) -> Result<Value, u16> {
    let r = ctx
        .client
        .get(format!("{YANDEX_API}{path}"))
        .header("User-Agent", "Yandex-Music-API")
        .header("X-Yandex-Music-Client", "YandexMusicAndroid/24023231")
        .header(reqwest::header::ACCEPT_ENCODING, "gzip")
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .map_err(|_| 504u16)?;
    if !r.status().is_success() {
        return Err(r.status().as_u16());
    }
    yandex_decode_json(r).await
}

async fn yandex_tracks_by_ids(ctx: &Ctx, ids: &[String]) -> Result<Vec<Value>, u16> {
    let mut out = Vec::new();
    for chunk in ids.chunks(100) {
        let r = ctx
            .client
            .post(format!("{YANDEX_API}/tracks"))
            .header("User-Agent", "Yandex-Music-API")
            .header("X-Yandex-Music-Client", "YandexMusicAndroid/24023231")
            .header(reqwest::header::ACCEPT_ENCODING, "gzip")
            .form(&[("track-ids", chunk.join(","))])
            .timeout(Duration::from_secs(30))
            .send()
            .await.map_err(|_| 504u16)?;
        if !r.status().is_success() {
            return Err(r.status().as_u16());
        }
        let v = yandex_decode_json(r).await?;
        let a = v.get("result").and_then(Value::as_array).ok_or(502u16)?;
        out.extend(a.iter().cloned());
    }
    Ok(out)
}

fn yandex_id(value: &Value) -> Option<String> {
    match value {
        Value::String(id) if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) => Some(id.clone()),
        Value::Number(n) => n.as_u64().map(|id| id.to_string()),
        _ => None,
    }
}

fn yandex_embedded(item: &Value) -> Option<&Value> {
    let track = item.get("track").filter(|t| t.is_object()).unwrap_or(item);
    (!s(track.get("title")).trim().is_empty()).then_some(track)
}

fn yandex_merge_items(items: &[Value], fetched: Vec<Value>) -> Vec<Value> {
    // The batch endpoint may reorder or omit tracks. Keep each original playlist position.
    let by_id: std::collections::HashMap<_, _> = fetched.into_iter()
        .filter_map(|track| Some((yandex_id(track.get("id")?)?, track))).collect();
    items.iter().filter_map(|item| {
        let mut track = yandex_embedded(item).or_else(|| by_id.get(&yandex_id(item.get("id")?)?))?.clone();
        if track.get("id").is_none() && let Some(id) = item.get("id") {
            track["id"] = id.clone();
        }
        Some(track)
    }).collect()
}

async fn yandex_resolve_items(ctx: &Ctx, items: &[Value]) -> Result<Vec<Value>, u16> {
    let missing: Vec<_> = items.iter().filter(|item| yandex_embedded(item).is_none()).filter_map(|item| {
        let id = yandex_id(item.get("id")?)?;
        Some(match item.get("albumId").and_then(yandex_id) {
            Some(album) => format!("{id}:{album}"),
            None => id,
        })
    }).collect();
    let fetched = yandex_tracks_by_ids(ctx, &missing).await?;
    Ok(yandex_merge_items(items, fetched))
}

fn yandex_cover(uri: &str) -> String {
    if uri.is_empty() {
        return String::new();
    }
    let v = uri.replace("%%", "400x400");
    if v.starts_with("http") {
        v
    } else {
        format!("https://{v}")
    }
}

fn yandex_track(t: &Value, fallback_album: &str) -> Option<Value> {
    let mut title = s(t.get("title")).trim().to_string();
    if title.is_empty() {
        return None;
    }
    let version = s(t.get("version")).trim().to_string();
    if !version.is_empty() && !title.to_lowercase().contains(&version.to_lowercase()) {
        title.push_str(&format!(" ({version})"));
    }
    let artist = t
        .get("artists")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|x| s(x.get("name")))
                .filter(|n| !n.is_empty())
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    let album = t.pointer("/albums/0");
    let cover = yandex_cover(
        [
            s(t.get("ogImage")),
            s(t.get("coverUri")),
            s(album.and_then(|a| a.get("coverUri"))),
        ]
        .into_iter()
        .find(|v| !v.is_empty())
        .unwrap_or(""),
    );
    let duration = (t.get("durationMs").and_then(Value::as_f64).unwrap_or(0.0) / 1000.0).round();
    let album_title = album
        .map(|a| s(a.get("title")))
        .filter(|v| !v.is_empty())
        .unwrap_or(fallback_album);
    let id = t.get("id").and_then(yandex_id).map(|id| format!("ym-{id}"));
    Some(json!({
        "id": id,
        "platform": "ytmusic",
        "title": title,
        "artist": artist,
        "album": album_title,
        "duration": duration,
        "cover": cover,
        "thumbnail": cover,
        "image": cover
    }))
}

fn sanitize_yandex_segment(s: &str) -> Option<String> {
    let clean: String = s
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
        .collect();
    if clean.is_empty() || clean == "." || clean.contains("..") {
        None
    } else {
        Some(clean)
    }
}

fn yandex_playlist_path(url_path: &str) -> Option<String> {
    let id = url_path.split_once("/playlists/").or_else(|| url_path.split_once("/playlist/"))?.1;
    let id = id.split('/').next()?;
    // The lk. prefix is part of the public identifier of a liked playlist.
    if id.len() < 8 || sanitize_yandex_segment(id).as_deref() != Some(id) {
        return None;
    }
    Some(format!("/playlist/{id}"))
}

pub async fn yandex_import(ctx: &Arc<Ctx>, input: &str) -> Reply {
    let fail = |status: u16| match status {
        401 | 403 => err(403, "private", "private"),
        404 => err(404, "not found", "not found"),
        429 => err(429, "too many requests", "too many requests"),
        504 => err(504, "timeout", "Yandex Music request timed out"),
        other => err(
            if other == 0 { 502 } else { other },
            "failed",
            "Failed to fetch from Yandex Music",
        ),
    };
    let text = input.trim();
    let Ok(parsed_url) = crate::net::validate_host_url(text, YANDEX_HOSTS) else {
        return err(400, "unsupported link", "Invalid Yandex Music URL");
    };
    let url_path = parsed_url.path();
    let digits = |after: &str| -> Option<String> {
        url_path
            .split(after)
            .nth(1)
            .map(|r| r.chars().take_while(char::is_ascii_digit).collect::<String>())
            .filter(|d| !d.is_empty())
    };

    let mut name = "Yandex Music Playlist".to_string();
    let mut cover = String::new();
    let raw: Vec<Value>;
    let mut expected = 0usize;

    let user_kind = url_path.split("users/").nth(1).and_then(|r| {
        let user_raw = r.split('/').next().unwrap_or("").trim();
        let user = sanitize_yandex_segment(user_raw)?;
        if let Some(kind) = digits("/playlists/") {
            Some((user, kind))
        } else if r.contains("/tracks") {
            Some((user, "3".to_string()))
        } else {
            None
        }
    });

    let playlist_path = user_kind.map(|(user, kind)| format!("/users/{user}/playlists/{kind}"))
        .or_else(|| yandex_playlist_path(url_path));
    if let Some(path) = playlist_path {
        let data = match yandex_get(ctx, &path).await {
            Ok(d) => d,
            Err(404) if path.starts_with("/playlist/") => {
                match yandex_get(ctx, &path.replacen("/playlist/", "/playlists/", 1)).await {
                    Ok(d) => d,
                    Err(c) => return fail(c),
                }
            }
            Err(c) => return fail(c),
        };
        let Some(r) = data.get("result") else { return fail(502) };
        name = if s(r.get("title")).is_empty() {
            name
        } else {
            s(r.get("title")).to_string()
        };
        cover = yandex_cover(s(r.get("ogImage")));
        let Some(items) = r.get("tracks").and_then(Value::as_array) else { return fail(502) };
        expected = items.len().max(r.get("trackCount").and_then(Value::as_u64).unwrap_or_default() as usize);
        if expected == 0 {
            return err(422, "empty_playlist", "Playlist is empty");
        }
        raw = match yandex_resolve_items(ctx, items).await {
            Ok(tracks) => tracks,
            Err(c) => return fail(c),
        };
    } else if let (Some(album), Some(track)) = (digits("album/"), digits("/track/")) {
        raw = match yandex_tracks_by_ids(ctx, &[format!("{track}:{album}")]).await {
            Ok(tracks) => tracks,
            Err(c) => return fail(c),
        };
    } else if let Some(track) = digits("track/") {
        raw = match yandex_tracks_by_ids(ctx, &[track]).await {
            Ok(tracks) => tracks,
            Err(c) => return fail(c),
        };
    } else if let Some(album) = digits("album/") {
        let data = match yandex_get(ctx, &format!("/albums/{album}/with-tracks")).await {
            Ok(d) => d,
            Err(c) => return fail(c),
        };
        let r = data.get("result").cloned().unwrap_or(Value::Null);
        name = if s(r.get("title")).is_empty() {
            "Yandex Music Album".into()
        } else {
            s(r.get("title")).to_string()
        };
        cover = yandex_cover(s(r.get("ogImage")));
        raw = r
            .get("volumes")
            .and_then(Value::as_array)
            .map(|v| {
                v.iter()
                    .filter_map(Value::as_array)
                    .flatten()
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
    } else {
        return err(400, "unsupported link", "unsupported link");
    }

    let tracks: Vec<Value> = raw.iter().filter_map(|t| yandex_track(t, &name)).collect();
    let total = expected.max(raw.len());
    if tracks.is_empty() {
        return fail(404);
    }
    if cover.is_empty() {
        cover = s(tracks[0].get("cover")).to_string();
    }
    (
        200,
        json!({
            "success": true,
            "name": name,
            "cover": cover,
            "total": total,
            "skipped": total - tracks.len(),
            "limited": tracks.len() < total,
            "tracks": tracks
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn decode_gzip_bytes_handles_plain_and_gzip() {
        let payload = br#"{"result":{"title":"Test","tracks":[]}}"#;
        let plain = decode_gzip_bytes(payload, false).expect("plain payload");
        assert_eq!(plain, payload);

        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(payload).unwrap();
        let gz = enc.finish().unwrap();

        let decoded_header = decode_gzip_bytes(&gz, true).expect("gzip via header");
        assert_eq!(decoded_header, payload);

        let decoded_magic = decode_gzip_bytes(&gz, false).expect("gzip via magic bytes");
        assert_eq!(decoded_magic, payload);
    }

    #[test]
    fn yandex_likes_keep_the_entire_public_identifier() {
        let id = "lk.01234567-89ab-cdef-0123-456789abcdef";
        for path in [format!("/playlists/{id}"), format!("/playlist/{id}/")] {
            assert_eq!(yandex_playlist_path(&path), Some(format!("/playlist/{id}")));
        }
        assert_eq!(yandex_playlist_path("/playlists/01234567"), Some("/playlist/01234567".into()));
        assert_eq!(yandex_playlist_path("/playlists/lk.12345%20bad"), None);
    }

    #[test]
    fn yandex_import_keeps_mixed_track_order_duplicates_and_stable_ids() {
        let rows = vec![
            json!({"id":12}),
            json!({"id":"42","track":{"title":"Two","version":"Live"}}),
            json!({"id":"13"}),
            json!({"id":"12"}),
            json!({"id":17,"title":"Four"}),
            json!({"id":99}),
        ];
        let fetched = vec![json!({"id":13,"title":"Three"}), json!({"id":"12","title":"One"})];
        let tracks: Vec<_> = yandex_merge_items(&rows, fetched).iter().filter_map(|t| yandex_track(t, "Album")).collect();
        assert_eq!(tracks.iter().map(|t| t["id"].as_str().unwrap()).collect::<Vec<_>>(), ["ym-12","ym-42","ym-13","ym-12","ym-17"]);
        assert_eq!(tracks[1]["title"], "Two (Live)");
    }

    #[test]
    fn iso_duration_and_yandex_hosts_are_supported() {
        assert_eq!(parse_iso_duration("PT45S"), 45.0);
        assert_eq!(parse_iso_duration("PT3M20S"), 200.0);
        assert_eq!(parse_iso_duration("PT1H2M3S"), 3723.0);
        assert!(
            crate::net::validate_host_url(
                "https://music.yandex.uz/users/testuser/playlists/1002",
                YANDEX_HOSTS
            )
            .is_ok()
        );
        assert!(
            crate::net::validate_host_url(
                "https://music.yandex.kz/album/12345",
                YANDEX_HOSTS
            )
            .is_ok()
        );
        assert_eq!(sanitize_yandex_segment("../admin"), None);
        assert_eq!(
            sanitize_yandex_segment("my_user.1"),
            Some("my_user.1".into())
        );
    }
}
