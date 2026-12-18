// Album and playlist search tabs (iTunes Search API and Deezer, both public).
use std::collections::HashSet;
use std::time::Duration;

use serde_json::{Value, json};

use crate::{Ctx, ytm::urlencode};

type Reply = (u16, Value);

fn s(v: Option<&Value>) -> &str {
    v.and_then(Value::as_str).unwrap_or("")
}

fn val_id(v: Option<&Value>) -> String {
    v.and_then(|x| {
        x.as_u64()
            .map(|n| n.to_string())
            .or_else(|| x.as_i64().map(|n| n.to_string()))
            .or_else(|| x.as_str().map(|s| s.trim().to_string()))
    })
    .unwrap_or_default()
}

fn clean_text(v: Option<&Value>) -> String {
    crate::extras::html_unescape(s(v).trim())
}

async fn get_json(ctx: &Ctx, url: &str) -> Option<Value> {
    ctx.client.get(url).timeout(Duration::from_secs(8)).send().await.ok()?.json::<Value>().await.ok()
}

fn art(item: &Value) -> String {
    s(item.get("artworkUrl100")).replace("100x100", "600x600")
}

fn year(item: &Value) -> String {
    s(item.get("releaseDate")).chars().take(4).collect()
}

fn norm(t: &str) -> String {
    t.to_lowercase()
        .replace('ё', "е")
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

fn itunes_album(item: &Value) -> Value {
    json!({
        "id": val_id(item.get("collectionId")),
        "title": clean_text(item.get("collectionName")),
        "artist": clean_text(item.get("artistName")),
        "year": year(item),
        "trackCount": item.get("trackCount").and_then(Value::as_u64).unwrap_or(0),
        "cover": art(item),
        "source": "itunes"
    })
}

fn deezer_album_card(item: &Value) -> Option<Value> {
    let id = val_id(item.get("id"));
    let title = clean_text(item.get("title"));
    let artist = clean_text(item.pointer("/artist/name"));
    if id.is_empty() || title.is_empty() {
        return None;
    }
    let cover = ["cover_xl", "cover_big", "cover_medium", "cover"]
        .iter()
        .map(|k| s(item.get(*k)))
        .find(|v| !v.is_empty())
        .unwrap_or("");
    let nb = item.get("nb_tracks").and_then(Value::as_u64).unwrap_or(0);
    let rec_type = s(item.get("record_type")).to_ascii_lowercase();
    if rec_type == "single" && nb > 0 && nb < 4 {
        return None;
    }
    Some(json!({
        "id": format!("dz:{id}"),
        "title": title,
        "artist": artist,
        "year": s(item.get("release_date")).chars().take(4).collect::<String>(),
        "trackCount": nb,
        "cover": cover,
        "source": "deezer"
    }))
}

pub async fn album_search(ctx: &Ctx, q: &str) -> Reply {
    let q = q.trim();
    if q.is_empty() {
        return (200, json!({ "success": true, "albums": [] }));
    }
    // A pasted Apple Music or Deezer album link resolves to exactly that album.
    let no_query = q.split(['?', '#']).next().unwrap_or(q);
    if no_query.contains("deezer.com")
        && let Some(id) = no_query
            .split("/album/")
            .nth(1)
            .and_then(|r| r.split('/').next())
            .filter(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        && let Some(d) = get_json(ctx, &format!("https://api.deezer.com/album/{id}")).await
        && let Some(card) = deezer_album_card(&d)
    {
        return (200, json!({ "success": true, "albums": [card] }));
    }
    if let Some(id) = no_query
        .split("/album/")
        .nth(1)
        .and_then(|r| {
            r.split('/')
                .map(|p| p.strip_prefix("id").unwrap_or(p))
                .find(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        })
        && let Some(d) = get_json(ctx, &format!("https://itunes.apple.com/lookup?id={id}&entity=album")).await
        && let Some(item) = d
            .get("results")
            .and_then(Value::as_array)
            .and_then(|r| r.iter().find(|x| s(x.get("wrapperType")) == "collection"))
    {
        return (200, json!({ "success": true, "albums": [itunes_album(item)] }));
    }

    let clean = q.replace(" - ", " ").split_whitespace().collect::<Vec<_>>().join(" ");
    let dz_url = format!("https://api.deezer.com/search/album?q={}&limit=20", urlencode(q));
    let it_url1 = format!("https://itunes.apple.com/search?term={}&entity=album&media=music&limit=25", urlencode(q));
    let it_url2 = format!("https://itunes.apple.com/search?term={}&entity=album&media=music&limit=25", urlencode(&clean));
    let (dz_res, it_res1, it_res2) = tokio::join!(
        get_json(ctx, &dz_url),
        get_json(ctx, &it_url1),
        async {
            if !clean.is_empty() && !clean.eq_ignore_ascii_case(q) {
                get_json(ctx, &it_url2).await
            } else {
                None
            }
        }
    );

    let mut seen = HashSet::new();
    let mut albums: Vec<Value> = Vec::new();
    if let Some(dz_data) = dz_res {
        for item in dz_data.get("data").and_then(Value::as_array).cloned().unwrap_or_default() {
            if let Some(card) = deezer_album_card(&item) {
                let key = format!("{}:{}", norm(s(card.get("title"))), norm(s(card.get("artist"))));
                if !key.starts_with(':') && seen.insert(key) {
                    albums.push(card);
                }
            }
        }
    }
    for data in [it_res1, it_res2].into_iter().flatten() {
        for item in data.get("results").and_then(Value::as_array).cloned().unwrap_or_default() {
            let cid = val_id(item.get("collectionId"));
            if cid.is_empty() {
                continue;
            }
            let name = clean_text(item.get("collectionName"));
            let lower = name.to_lowercase();
            if lower.ends_with("- single") {
                continue;
            }
            let count = item.get("trackCount").and_then(Value::as_u64).unwrap_or(0);
            if count < 4 && !lower.ends_with("- ep") {
                continue;
            }
            let key = format!("{}:{}", norm(&name), norm(&clean_text(item.get("artistName"))));
            if !key.starts_with(':') && seen.insert(key) {
                albums.push(itunes_album(&item));
            }
        }
    }
    let ql = clean.to_lowercase();
    let words: Vec<String> = ql.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() > 1).map(String::from).collect();
    let score = |a: &Value| -> i32 {
        let title = s(a.get("title")).to_lowercase();
        let artist = s(a.get("artist")).to_lowercase();
        let full = format!("{title} {artist}");
        let mut sc = 0;
        for w in &words {
            if title.contains(w.as_str()) { sc += 15 } else if artist.contains(w.as_str()) { sc += 10 }
        }
        if title == ql || full == ql {
            sc += 50;
        } else if full.contains(&ql) || (title.chars().count() >= 3 && ql.contains(&title)) {
            sc += 25;
        }
        sc
    };
    albums.sort_by_key(|a| std::cmp::Reverse(score(a)));
    albums.truncate(12);
    (200, json!({ "success": true, "albums": albums }))
}

pub async fn playlist_search(ctx: &Ctx, q: &str) -> Reply {
    let q = q.trim();
    if q.is_empty() {
        return (200, json!({ "success": true, "playlists": [] }));
    }
    let mut playlists = Vec::new();
    if let Some(d) = get_json(ctx, &format!("https://api.deezer.com/search/playlist?q={}&limit=12", urlencode(q))).await {
        for item in d.get("data").and_then(Value::as_array).cloned().unwrap_or_default() {
            let id = val_id(item.get("id"));
            if id.is_empty() {
                continue;
            }
            let cover = ["picture_xl", "picture_big", "picture_medium"].iter().map(|k| s(item.get(*k))).find(|v| !v.is_empty()).unwrap_or("");
            let author = clean_text(item.pointer("/user/name"));
            playlists.push(json!({
                "id": format!("dzpl_{id}"),
                "title": clean_text(item.get("title")),
                "author": if author.is_empty() { "Playlist".to_string() } else { author },
                "trackCount": item.get("nb_tracks").and_then(Value::as_u64).unwrap_or(0),
                "cover": cover,
                "url": if s(item.get("link")).is_empty() { format!("https://www.deezer.com/playlist/{id}") } else { s(item.get("link")).to_string() },
                "source": "deezer"
            }));
        }
    }
    if playlists.is_empty() {
        playlists = crate::ytm::ytm_playlist_search(ctx, q, 12).await;
    }
    (200, json!({ "success": true, "playlists": playlists }))
}

fn song(item: &Value, fallback_artist: &str) -> Value {
    let ms = item.get("trackTimeMillis").and_then(Value::as_u64).unwrap_or(0);
    let art_name = clean_text(item.get("artistName"));
    json!({
        "id": val_id(item.get("trackId")),
        "no": item.get("trackNumber").and_then(Value::as_u64).unwrap_or(1),
        "disc": item.get("discNumber").and_then(Value::as_u64).unwrap_or(1),
        "title": clean_text(item.get("trackName")),
        "artist": if art_name.is_empty() { fallback_artist.to_string() } else { art_name },
        "duration": (ms as f64 / 1000.0).round(), "durationMs": ms,
        "thumbnail": art(item),
        "isExplicit": s(item.get("trackExplicitness")) == "explicit"
    })
}

fn sort_tracks(t: &mut [Value]) {
    t.sort_by_key(|x| (x.get("disc").and_then(Value::as_u64).unwrap_or(1), x.get("no").and_then(Value::as_u64).unwrap_or(1)));
}

fn metadata_matches_hint(got_title: &str, got_artist: &str, want_title: &str, want_artist: &str) -> bool {
    let wt = norm(want_title);
    let wa = norm(want_artist);
    let gt = norm(got_title);
    let ga = norm(got_artist);
    let artist_ok = wa.is_empty() || ga.is_empty() || ga.contains(&wa) || wa.contains(&ga);
    let title_ok = wt.is_empty() || gt.is_empty() || gt.contains(&wt) || wt.contains(&gt);
    artist_ok && title_ok
}

async fn fetch_itunes_album_tracks(ctx: &Ctx, raw_id: &str, title: &str, artist: &str, require_hint_match: bool) -> Option<Value> {
    let d = get_json(ctx, &format!("https://itunes.apple.com/lookup?id={}&entity=song&limit=200", urlencode(raw_id))).await?;
    let results = d.get("results").and_then(Value::as_array).cloned().unwrap_or_default();
    let album = results.iter().find(|r| s(r.get("wrapperType")) == "collection" || s(r.get("collectionType")) == "Album");
    let got_title = album.map(|a| clean_text(a.get("collectionName"))).unwrap_or_default();
    let got_artist = album.map(|a| clean_text(a.get("artistName"))).unwrap_or_default();
    if require_hint_match && (!title.is_empty() || !artist.is_empty()) && !metadata_matches_hint(&got_title, &got_artist, title, artist) {
        return None;
    }
    let mut tracks: Vec<Value> = results
        .iter()
        .filter(|r| s(r.get("wrapperType")) == "track" || s(r.get("kind")) == "song")
        .map(|r| song(r, if got_artist.is_empty() { artist } else { &got_artist }))
        .collect();
    if tracks.is_empty() {
        return None;
    }
    sort_tracks(&mut tracks);
    Some(json!({
        "success": true,
        "album": {
            "id": format!("it:{}", album.map(|a| val_id(a.get("collectionId"))).filter(|v| !v.is_empty()).unwrap_or_else(|| raw_id.to_string())),
            "title": if got_title.is_empty() { title.to_string() } else { got_title },
            "artist": if got_artist.is_empty() { artist.to_string() } else { got_artist },
            "year": album.map(year).unwrap_or_default(),
            "trackCount": tracks.len(),
            "cover": album.map(art).unwrap_or_default(),
            "source": "itunes"
        },
        "tracks": tracks
    }))
}

async fn fetch_deezer_album_tracks(ctx: &Ctx, raw_id: &str, title: &str, artist: &str, require_hint_match: bool) -> Option<Value> {
    let alb_url = format!("https://api.deezer.com/album/{}", urlencode(raw_id));
    let tracks_url = format!(
        "https://api.deezer.com/album/{}/tracks?limit=200",
        urlencode(raw_id)
    );
    let (alb_info, tracks_res) = tokio::join!(get_json(ctx, &alb_url), get_json(ctx, &tracks_url));
    let alb = alb_info.as_ref();
    let got_title = alb.map(|a| clean_text(a.get("title"))).filter(|v| !v.is_empty()).unwrap_or_default();
    let got_artist = alb.map(|a| clean_text(a.pointer("/artist/name"))).filter(|v| !v.is_empty()).unwrap_or_default();
    if require_hint_match && (!title.is_empty() || !artist.is_empty()) && !metadata_matches_hint(&got_title, &got_artist, title, artist) {
        return None;
    }
    let alb_cover = alb
        .and_then(|a| {
            ["cover_xl", "cover_big", "cover_medium", "cover"]
                .iter()
                .map(|k| s(a.get(*k)))
                .find(|v| !v.is_empty())
        })
        .unwrap_or("")
        .to_string();
    let alb_year: String = alb
        .map(|a| s(a.get("release_date")).chars().take(4).collect())
        .unwrap_or_default();
    let items = tracks_res
        .as_ref()
        .and_then(|d| d.get("data"))
        .or_else(|| alb.and_then(|a| a.pointer("/tracks/data")))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let fallback_art = if got_artist.is_empty() { artist } else { &got_artist };
    let mut tracks: Vec<Value> = items
        .iter()
        .enumerate()
        .filter_map(|(i, it)| {
            let tid = val_id(it.get("id"));
            let t_title = clean_text(it.get("title"));
            if tid.is_empty() || t_title.is_empty() {
                return None;
            }
            let dur = it.get("duration").and_then(Value::as_u64).unwrap_or(0);
            let item_thumb = ["cover_xl", "cover_big", "cover_medium"]
                .iter()
                .map(|k| s(it.pointer(&format!("/album/{k}"))))
                .find(|v| !v.is_empty())
                .unwrap_or(&alb_cover);
            let t_artist = clean_text(it.pointer("/artist/name"));
            Some(json!({
                "id": format!("dz-{tid}"),
                "no": it.get("track_position").and_then(Value::as_u64).unwrap_or(i as u64 + 1),
                "disc": it.get("disk_number").and_then(Value::as_u64).unwrap_or(1),
                "title": t_title,
                "artist": if t_artist.is_empty() { fallback_art.to_string() } else { t_artist },
                "duration": dur,
                "durationMs": dur * 1000,
                "thumbnail": item_thumb,
                "isExplicit": it.get("explicit_lyrics").and_then(Value::as_bool).unwrap_or(false)
            }))
        })
        .collect();
    if tracks.is_empty() {
        return None;
    }
    sort_tracks(&mut tracks);
    Some(json!({
        "success": true,
        "album": {
            "id": format!("dz:{raw_id}"),
            "title": if got_title.is_empty() { title.to_string() } else { got_title },
            "artist": if got_artist.is_empty() { artist.to_string() } else { got_artist },
            "year": alb_year,
            "trackCount": tracks.len(),
            "cover": alb_cover,
            "source": "deezer"
        },
        "tracks": tracks
    }))
}

pub async fn album_tracks(ctx: &Ctx, id: &str, title: &str, artist: &str) -> Reply {
    let (id, title, artist) = (id.trim(), title.trim(), artist.trim());
    if id.is_empty() && title.is_empty() {
        return (400, json!({ "success": false, "error": "Invalid album id" }));
    }
    if let Some(dz_id) = id
        .strip_prefix("dz:")
        .or_else(|| id.strip_prefix("dzalb_"))
        .or_else(|| id.strip_prefix("deezer:"))
    {
        if let Some(v) = fetch_deezer_album_tracks(ctx, dz_id, title, artist, false).await {
            return (200, v);
        }
    } else if let Some(it_id) = id
        .strip_prefix("it:")
        .or_else(|| id.strip_prefix("itunes:"))
    {
        if let Some(v) = fetch_itunes_album_tracks(ctx, it_id, title, artist, false).await {
            return (200, v);
        }
    } else if !id.is_empty() {
        // Bare numeric ID: verify artist/title hint against iTunes lookup so Deezer IDs never return a colliding iTunes release,
        // and fall through to Deezer when hints don't match or iTunes has no match.
        if let Some(v) = fetch_itunes_album_tracks(ctx, id, title, artist, true).await {
            return (200, v);
        }
        if let Some(v) = fetch_deezer_album_tracks(ctx, id, title, artist, true).await {
            return (200, v);
        }
        if let Some(v) = fetch_deezer_album_tracks(ctx, id, title, artist, false).await {
            return (200, v);
        }
    }
    let term = format!("{artist} {title}").trim().to_string();
    if let Some(d) = get_json(ctx, &format!("https://itunes.apple.com/search?term={}&entity=song&limit=25", urlencode(&term))).await {
        let results = d.get("results").and_then(Value::as_array).cloned().unwrap_or_default();
        let target_cid = results
            .iter()
            .find(|r| {
                (s(r.get("wrapperType")) == "track" || s(r.get("kind")) == "song")
                    && metadata_matches_hint(&clean_text(r.get("collectionName")), &clean_text(r.get("artistName")), title, artist)
            })
            .or_else(|| results.first())
            .map(|r| val_id(r.get("collectionId")))
            .unwrap_or_default();
        if !target_cid.is_empty()
            && let Some(v) = fetch_itunes_album_tracks(ctx, &target_cid, title, artist, false).await
        {
            return (200, v);
        }
    }
    (404, json!({ "success": false, "error": "Failed to load album" }))
}
