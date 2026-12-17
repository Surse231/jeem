// "My Vibe": an endless stream built from the listener's taste (Deezer artist radios)
// and, when asked for, a mood / activity / language (Deezer playlists found by keyword).
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::{Ctx, rank, ytm};

fn s(v: Option<&Value>) -> &str {
    v.and_then(Value::as_str).unwrap_or("")
}

fn norm(t: &str) -> String {
    t.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

fn has_cyrillic(t: &str) -> bool {
    t.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c))
}

/// The writing system of a text: 0 = Latin or unknown, otherwise one code per script (used to keep the stream in the listener's language).
fn script_of(t: &str) -> u8 {
    for c in t.chars() {
        let n = c as u32;
        let code = match n {
            0x0400..=0x04FF => 1,
            0xAC00..=0xD7AF | 0x1100..=0x11FF => 2,
            0x3040..=0x30FF | 0x4E00..=0x9FFF => 3,
            0x0E00..=0x0E7F => 4,
            0x0590..=0x05FF => 5,
            0x0600..=0x06FF => 6,
            0x0900..=0x097F => 7,
            0x0370..=0x03FF => 8,
            _ => 0,
        };
        if code != 0 {
            return code;
        }
    }
    0
}

struct Rng(u64);
impl Rng {
    fn new() -> Self {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
        Rng(n | 1)
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            let j = (self.next() % (i as u64 + 1)) as usize;
            v.swap(i, j);
        }
    }
}

fn track(it: &Value) -> Option<Value> {
    let id = it.get("id").and_then(Value::as_u64)?;
    let title = s(it.get("title"));
    let artist = s(it.pointer("/artist/name"));
    if title.is_empty() || artist.is_empty() {
        return None;
    }
    let cover = ["cover_xl", "cover_big", "cover_medium"]
        .iter()
        .map(|k| s(it.pointer(&format!("/album/{k}"))))
        .find(|c| !c.is_empty())
        .unwrap_or("")
        .to_string();
    Some(json!({
        "id": format!("dz-{id}"), "title": title, "artist": artist, "album": s(it.pointer("/album/title")),
        "thumbnail": cover, "cover": cover,
        "duration": it.get("duration").and_then(Value::as_u64).unwrap_or(0),
        "platform": "ytmusic", "url": "",
        "rank": it.get("rank").and_then(Value::as_u64).unwrap_or(0)
    }))
}

async fn dz(ctx: &Ctx, path: &str) -> Vec<Value> {
    let url = format!("https://api.deezer.com/{path}");
    let Ok(resp) = ctx.client.get(url).timeout(Duration::from_secs(7)).send().await else { return Vec::new() };
    let Ok(root) = resp.json::<Value>().await else { return Vec::new() };
    root.get("data").and_then(Value::as_array).cloned().unwrap_or_default()
}

// Tracks by artists similar to `name` (and by the artist): the taste part of the stream.
async fn artist_radio(ctx: &Ctx, name: &str, popular: bool) -> Vec<Value> {
    let found = dz(ctx, &format!("search/artist?q={}&limit=1", ytm::urlencode(name))).await;
    let Some(id) = found.first().and_then(|a| a.get("id")).and_then(Value::as_u64) else { return Vec::new() };
    let mut out: Vec<Value> = dz(ctx, &format!("artist/{id}/radio")).await.iter().filter_map(track).collect();
    if popular {
        out.extend(dz(ctx, &format!("artist/{id}/top?limit=10")).await.iter().filter_map(track));
    }
    out
}

// Tracks from a public playlist that matches a mood / activity keyword.
async fn keyword_pool(ctx: &Ctx, keyword: &str, rng: &mut Rng) -> Vec<Value> {
    let lists = dz(ctx, &format!("search/playlist?q={}&limit=8", ytm::urlencode(keyword))).await;
    let usable: Vec<u64> = lists
        .iter()
        .filter(|p| p.get("nb_tracks").and_then(Value::as_u64).unwrap_or(0) >= 20)
        .filter_map(|p| p.get("id").and_then(Value::as_u64))
        .collect();
    if usable.is_empty() {
        return Vec::new();
    }
    let id = usable[(rng.next() % usable.len() as u64) as usize];
    dz(ctx, &format!("playlist/{id}/tracks?limit=80")).await.iter().filter_map(track).collect()
}

fn keyword(settings: &Value, russian: bool) -> Option<String> {
    let pick = |key: &str, table: &[(&str, &str, &str)]| -> Option<String> {
        let v = s(settings.get(key));
        table.iter().find(|(k, _, _)| *k == v).map(|(_, en, ru)| if russian { ru.to_string() } else { en.to_string() })
    };
    let activity = pick(
        "activity",
        &[
            ("wake", "morning", "доброе утро"),
            ("morning", "morning coffee indie", "доброе утро музыка"),
            ("day", "daytime chill hits", "дневной ритм музыка"),
            ("evening", "evening chill vibe", "вечерняя музыка"),
            ("night", "late night drive", "ночной драйв"),
            ("commute", "road trip", "в дорогу"),
            ("work", "focus", "для работы"),
            ("workout", "workout", "тренировка"),
            ("sleep", "sleep", "для сна"),
        ],
    );
    let mood = pick(
        "mood",
        &[
            ("energetic", "energy", "энергичная музыка"),
            ("happy", "happy", "весёлая музыка"),
            ("calm", "chill", "спокойная музыка"),
            ("sad", "sad", "грустная музыка"),
        ],
    );
    let mut words: Vec<String> = [activity, mood].into_iter().flatten().collect();
    if s(settings.get("language")) == "instrumental" {
        words.push("instrumental".into());
    }
    if words.is_empty() { None } else { Some(words.join(" ")) }
}

fn is_youtube_id(id: &str) -> bool {
    id.len() == 11 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn track_key(artist: &str, title: &str) -> String {
    format!("{}::{}", norm(artist), norm(title))
}

/// Key that ignores "(Official Video)", "[Remix]", "feat. ...", leading "Artist - " and similar, so another upload of a liked track is still recognised.
fn loose_key(artist: &str, title: &str) -> String {
    let first = artist.split([',', '&', ';']).next().unwrap_or(artist);
    format!("{}::{}", norm(first), rank::clean_title(artist, title))
}

/// Pick `n` items without repeats; heavier items are more likely.
fn pick_weighted(rng: &mut Rng, items: &[(usize, f64)], n: usize) -> Vec<usize> {
    let mut pool: Vec<(usize, f64)> = items
        .iter()
        .map(|&(idx, w)| (idx, if w.is_finite() && w > 0.0 { w } else { 0.01 }))
        .collect();
    let mut out = Vec::new();
    while out.len() < n && !pool.is_empty() {
        let total: f64 = pool.iter().map(|x| x.1).sum();
        if !total.is_finite() || total <= 0.0 {
            let at = (rng.next() as usize) % pool.len();
            out.push(pool.remove(at).0);
            continue;
        }
        let mut r = (rng.next() % 10_000) as f64 / 10_000.0 * total;
        let mut at = pool.len() - 1;
        for (i, x) in pool.iter().enumerate() {
            if r < x.1 {
                at = i;
                break;
            }
            r -= x.1;
        }
        out.push(pool.remove(at).0);
    }
    out
}

fn views_of(t: &Value) -> f64 {
    let p = s(t.get("playsText")).trim().to_uppercase();
    let (num, mult) = match p.chars().last() {
        Some('M') => (&p[..p.len() - 1], 1e6),
        Some('K') => (&p[..p.len() - 1], 1e3),
        Some('B') => (&p[..p.len() - 1], 1e9),
        _ => (p.as_str(), 1.0),
    };
    num.replace(',', "").parse::<f64>().unwrap_or(0.0) * mult
}

fn parse_track_neg(learn: &Value) -> HashMap<String, f64> {
    let mut out: HashMap<String, f64> = HashMap::new();
    let Some(obj) = learn.pointer("/trackNeg").and_then(Value::as_object) else {
        return out;
    };
    for (k, v) in obj {
        let Some(val) = v.as_f64() else {
            continue;
        };
        if val >= 0.0 {
            continue;
        }
        let mut it = k.splitn(2, "::");
        let a = it.next().unwrap_or("");
        let t = it.next().unwrap_or("");
        let nk = rank::nkey(a, t);
        if nk.is_empty() || nk.starts_with("::") || nk.ends_with("::") {
            continue;
        }
        out.entry(nk).and_modify(|e| *e += val).or_insert(val);
    }
    out
}

async fn seed_video_id(ctx: &Ctx, t: Option<&Value>) -> Option<String> {
    let t = t?;
    let id = s(t.get("id"));
    if is_youtube_id(id) {
        return Some(id.to_string());
    }
    let artist = s(t.get("artist"));
    let title = s(t.get("title"));
    if artist.is_empty() || title.is_empty() {
        return None;
    }
    ytm::find_video_id_len(
        ctx,
        artist,
        title,
        t.get("duration").and_then(Value::as_f64).unwrap_or(0.0),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn recommend_similar_artist(
    ctx: &Arc<Ctx>,
    artist: &str,
    seed_track_id: &str,
    seed_is_strong: bool,
    avoid_ids: &HashSet<String>,
    avoid_artists: &HashSet<String>,
    avoid_keys: &HashSet<String>,
    limit: usize,
) -> Vec<Value> {
    let mut rng = Rng::new();
    let clean_artist = artist.split([',', '&', ';']).next().unwrap_or(artist).trim();
    if clean_artist.is_empty() {
        return Vec::new();
    }
    let yt_seed = if is_youtube_id(seed_track_id) { seed_track_id.to_string() } else { String::new() };
    let (dz_tracks, yt_tracks) = tokio::join!(
        artist_radio(ctx, clean_artist, true),
        async {
            if yt_seed.is_empty() { Vec::new() } else { ytm::yt_radio(ctx, &yt_seed).await }
        }
    );

    let yt_keys: HashSet<String> = yt_tracks
        .iter()
        .map(|t| rank::nkey(s(t.get("artist")), s(t.get("title"))))
        .filter(|k| !k.is_empty() && !k.ends_with("::"))
        .collect();
    let dz_keys: HashSet<String> = dz_tracks
        .iter()
        .map(|t| rank::nkey(s(t.get("artist")), s(t.get("title"))))
        .filter(|k| !k.is_empty() && !k.ends_with("::"))
        .collect();

    let seed_norm = rank::first_artist_norm(clean_artist);
    let mut mixed: Vec<Value> = Vec::new();
    let max_len = dz_tracks.len().max(yt_tracks.len());
    for i in 0..max_len {
        if let Some(t) = yt_tracks.get(i) {
            mixed.push(t.clone());
        }
        if let Some(t) = dz_tracks.get(i) {
            mixed.push(t.clone());
        }
    }

    if !seed_is_strong {
        mixed.retain(|t| rank::alt_version(s(t.get("title"))) != rank::Alt::Strong);
    }

    // Lift tracks agreed upon by both YouTube Music and Deezer radios to the front.
    let (overlap, rest): (Vec<Value>, Vec<Value>) = mixed.into_iter().partition(|t| {
        let nk = rank::nkey(s(t.get("artist")), s(t.get("title")));
        yt_keys.contains(&nk) && dz_keys.contains(&nk)
    });
    let mut mixed: Vec<Value> = overlap.into_iter().chain(rest).collect();

    // Light shuffle inside small windows so order stays relevant yet fresh on refresh.
    for chunk in mixed.chunks_mut(6) {
        rng.shuffle(chunk);
    }

    let mut out: Vec<Value> = Vec::new();
    let mut deferred_same: Vec<Value> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut per_artist: HashMap<String, usize> = HashMap::new();

    for t in mixed {
        if out.len() >= limit + 6 {
            break;
        }
        let id = s(t.get("id")).to_lowercase();
        let title = s(t.get("title"));
        let art = s(t.get("artist"));
        if title.is_empty() || art.is_empty() {
            continue;
        }
        let nk = rank::nkey(art, title);
        if (!seed_track_id.is_empty() && id == seed_track_id.to_lowercase())
            || avoid_ids.contains(&id)
            || avoid_keys.contains(&track_key(art, title))
            || avoid_keys.contains(&loose_key(art, title))
            || avoid_keys.contains(&nk)
        {
            continue;
        }
        let first = rank::first_artist_norm(art);
        if first != seed_norm && avoid_artists.contains(&first) {
            continue;
        }
        if !seen.insert(nk) {
            continue;
        }
        // Keep the stream focused on similar artists rather than flooding it with the seed artist alone.
        if first == seed_norm {
            if deferred_same.len() < 3 {
                deferred_same.push(t);
            }
            continue;
        }
        let cnt = per_artist.entry(first).or_insert(0);
        if *cnt >= 2 {
            continue;
        }
        *cnt += 1;
        out.push(t);
    }

    for (i, t) in deferred_same.into_iter().enumerate() {
        let pos = ((i + 1) * 4).min(out.len());
        out.insert(pos, t);
    }

    let mut confirmed = ytm::confirm_tracks(ctx, out).await;
    confirmed.truncate(limit);
    confirmed
}

pub async fn recommend(ctx: &Arc<Ctx>, body: &Value, limit: usize) -> Vec<Value> {
    let mut rng = Rng::new();
    let settings = body.get("settings").cloned().unwrap_or(Value::Null);
    let language = s(settings.get("language")).to_string();
    let familiarity = s(settings.get("familiarity")).to_string();
    let region = s(body.get("region")).to_string();

    let list = |p: &str| -> HashSet<String> {
        body.pointer(p).and_then(Value::as_array).into_iter().flatten().map(|v| s(Some(v)).to_lowercase()).collect()
    };
    let avoid_ids = list("/avoid/ids");
    let avoid_artists: HashSet<String> = list("/avoid/artists")
        .iter()
        .flat_map(|a| [norm(a), rank::first_artist_norm(a)])
        .filter(|a| !a.is_empty())
        .collect();
    let avoid_keys: HashSet<String> = list("/avoid/keys")
        .iter()
        .flat_map(|k| {
            let mut it = k.splitn(2, "::");
            let a = it.next().unwrap_or("");
            let t = it.next().unwrap_or("");
            [format!("{}::{}", norm(a), norm(t)), rank::nkey(a, t)]
        })
        .filter(|k| !k.is_empty() && !k.starts_with("::") && !k.ends_with("::"))
        .collect();

    let sim_artist = s(body.get("similarArtist")).trim();
    if !sim_artist.is_empty() {
        let sim_track_id = s(body.get("similarTrackId")).trim();
        let sim_title = {
            let explicit = s(body.get("similarTitle")).trim();
            let from_settings = s(settings.get("similarTitle")).trim();
            if !explicit.is_empty() {
                explicit.to_string()
            } else if !from_settings.is_empty() {
                from_settings.to_string()
            } else if !sim_track_id.is_empty() {
                let id_low = sim_track_id.to_lowercase();
                ["favorites", "history", "seeds"]
                    .iter()
                    .filter_map(|k| body.get(*k).and_then(Value::as_array))
                    .flatten()
                    .find(|t| s(t.get("id")).to_lowercase() == id_low)
                    .map(|t| s(t.get("title")).to_string())
                    .unwrap_or_default()
            } else {
                String::new()
            }
        };
        let seed_is_strong = !sim_title.is_empty() && rank::alt_version(&sim_title) == rank::Alt::Strong;
        let sim = recommend_similar_artist(
            ctx,
            sim_artist,
            sim_track_id,
            seed_is_strong,
            &avoid_ids,
            &avoid_artists,
            &avoid_keys,
            limit,
        )
        .await;
        if !sim.is_empty() {
            return sim;
        }
    }
    let known: HashSet<String> = if familiarity == "unknown" {
        list("/knownArtists")
            .iter()
            .flat_map(|a| [norm(a), rank::first_artist_norm(a)])
            .filter(|a| !a.is_empty())
            .collect()
    } else {
        HashSet::new()
    };

    let arr = |k: &str| -> Vec<Value> { body.get(k).and_then(Value::as_array).cloned().unwrap_or_default() };
    let no_chart = body.get("noChart").and_then(Value::as_bool).unwrap_or(false);
    let favorites = arr("favorites");
    let history = arr("history");
    let liked_now = arr("likedNow");
    let explicit_seeds = arr("seeds");
    let favorite_keys: HashSet<String> = favorites.iter().map(|t| track_key(s(t.get("artist")), s(t.get("title")))).collect();
    // every liked track (the client sends all of them in "favoriteAll"): the stream never offers them as new
    let all_liked = arr("favoriteAll");
    let liked_loose: HashSet<String> = favorites
        .iter()
        .chain(all_liked.iter())
        .flat_map(|t| {
            let a = s(t.get("artist"));
            let ti = s(t.get("title"));
            [loose_key(a, ti), rank::nkey(a, ti)]
        })
        .collect();
    let liked_ids: HashSet<String> = favorites.iter().chain(all_liked.iter()).map(|t| s(t.get("id")).to_lowercase()).filter(|i| !i.is_empty()).collect();
    let is_liked = |t: &Value| -> bool {
        let a = s(t.get("artist"));
        let ti = s(t.get("title"));
        liked_ids.contains(&s(t.get("id")).to_lowercase())
            || liked_loose.contains(&loose_key(a, ti))
            || liked_loose.contains(&rank::nkey(a, ti))
    };
    let recent_artists: HashSet<String> = list("/recentArtists")
        .iter()
        .map(|a| rank::first_artist_norm(a))
        .filter(|a| !a.is_empty())
        .collect();

    // What the listener taught the stream with their own reactions (computed in the app, see waveLearnPayload):
    // how much they like each artist, how close each artist's sound is to what fits now, which seeds fit now,
    // how often to try something new, recent positive session tracks, per-track skip penalties, and what plays now.
    let learn = body.get("learn").cloned().unwrap_or(Value::Null);
    let num_map = |p: &str| -> HashMap<String, f64> {
        learn
            .pointer(p)
            .and_then(Value::as_object)
            .map(|o| {
                o.iter()
                    .filter_map(|(k, v)| {
                        let key = rank::first_artist_norm(k);
                        let val = v.as_f64().filter(|x| x.is_finite())?;
                        if key.is_empty() { None } else { Some((key, val)) }
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let affinity = num_map("/artist");
    let sound = num_map("/sound");
    let track_neg = parse_track_neg(&learn);
    let seed_boost: HashMap<String, f64> = learn
        .pointer("/seedBoost")
        .and_then(Value::as_object)
        .map(|o| {
            o.iter()
                .filter_map(|(k, v)| {
                    let val = v.as_f64().filter(|x| x.is_finite())?;
                    let mut it = k.splitn(2, "::");
                    Some((
                        rank::nkey(it.next().unwrap_or(""), it.next().unwrap_or("")),
                        val.clamp(0.2, 2.5),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    let explore_rate = learn
        .get("exploreRate")
        .and_then(Value::as_f64)
        .filter(|x| x.is_finite())
        .unwrap_or(0.1)
        .clamp(0.0, 0.4);
    let aff_of = |a: &str| -> f64 { affinity.get(a).copied().unwrap_or(0.0) };

    // Seeds: everything the listener liked (newer likes count more), what they were just given a like for, and a little of the recent history.
    let mut seeds: Vec<Value> = Vec::new();
    let mut weights: Vec<(usize, f64)> = Vec::new();
    let mut seen_seed = HashSet::new();
    let mut push_seed = |t: &Value, w: f64, seeds: &mut Vec<Value>, weights: &mut Vec<(usize, f64)>| {
        let a = rank::first_artist_norm(s(t.get("artist")));
        if a.is_empty() || avoid_artists.contains(&a) || s(t.get("platform")) == "local" || aff_of(&a) <= rank::ARTIST_BAN_THRESHOLD {
            return;
        }
        if !seen_seed.insert(rank::nkey(s(t.get("artist")), s(t.get("title")))) {
            return;
        }
        // one artist with many likes must not take over the stream: each further seed of the same artist weighs less
        let n_same = seeds.iter().filter(|x| rank::first_artist_norm(s(x.get("artist"))) == a).count() as f64;
        let fits_now = seed_boost
            .get(&rank::nkey(s(t.get("artist")), s(t.get("title"))))
            .copied()
            .unwrap_or(1.0);
        let liking = (1.0 + 0.2 * aff_of(&a)).clamp(0.2, 3.0);
        seeds.push(t.clone());
        weights.push((seeds.len() - 1, w * fits_now * liking / (1.0 + n_same * 0.7)));
    };
    for t in &liked_now {
        push_seed(t, 6.0, &mut seeds, &mut weights);
    }
    for (i, t) in explicit_seeds.iter().enumerate() {
        let w = t
            .get("weight")
            .and_then(Value::as_f64)
            .unwrap_or_else(|| 1.5 + 2.5 / (1.0 + i as f64 * 0.12))
            .clamp(0.2, 8.0);
        push_seed(t, w, &mut seeds, &mut weights);
    }
    for (i, t) in favorites.iter().enumerate() {
        push_seed(t, 1.0 + 2.0 / (1.0 + i as f64 * 0.08), &mut seeds, &mut weights);
    }
    for t in history.iter().take(12) {
        push_seed(t, 0.6, &mut seeds, &mut weights);
    }

    // The language of the listener's own music: a stream for someone who listens to Russian, Korean, ... music stays mostly in it.
    let own_texts: Vec<String> = seeds.iter().take(40).map(|t| format!("{} {}", s(t.get("title")), s(t.get("artist")))).collect();
    let mut counts = [0usize; 9];
    for a in &own_texts {
        counts[script_of(a) as usize] += 1;
    }
    let own = own_texts.len();
    let dominant: u8 = (1..9u8).find(|k| own >= 3 && counts[*k as usize] * 10 >= own * 7).unwrap_or(0);

    // Up to 6 distinct-artist radio slots: nowPlaying, up to 2 recent session tracks, likedNow, then weighted seeds.
    let mut slots: Vec<(f64, Value)> = Vec::new();
    let mut used_slot_artists: HashSet<String> = HashSet::new();

    if let Some(np) = learn.get("nowPlaying").filter(|n| is_youtube_id(s(n.get("id")))) {
        let a = rank::first_artist_norm(s(np.get("artist")));
        if a.is_empty() || (!avoid_artists.contains(&a) && aff_of(&a) > rank::ARTIST_BAN_THRESHOLD) {
            if !a.is_empty() {
                used_slot_artists.insert(a);
            }
            slots.push((1.0, np.clone()));
        }
    }

    let session_items: Vec<Value> = learn
        .get("session")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut session_added = 0usize;
    for st in &session_items {
        if slots.len() >= 6 || session_added >= 2 {
            break;
        }
        let artist = s(st.get("artist"));
        let title = s(st.get("title"));
        let a = rank::first_artist_norm(artist);
        if a.is_empty() || title.is_empty() || avoid_artists.contains(&a) || aff_of(&a) <= rank::ARTIST_BAN_THRESHOLD {
            continue;
        }
        if used_slot_artists.insert(a) {
            slots.push((0.9, st.clone()));
            session_added += 1;
        }
    }

    for lt in &liked_now {
        if slots.len() >= 6 {
            break;
        }
        let artist = s(lt.get("artist"));
        let title = s(lt.get("title"));
        let a = rank::first_artist_norm(artist);
        if a.is_empty() || title.is_empty() || avoid_artists.contains(&a) || aff_of(&a) <= rank::ARTIST_BAN_THRESHOLD {
            continue;
        }
        if used_slot_artists.insert(a) {
            slots.push((1.0, lt.clone()));
        }
    }

    {
        let max_seed_w = weights.iter().map(|x| x.1).fold(0.0_f64, f64::max).max(1e-6);
        let mut pool = weights.clone();
        while slots.len() < 6 && !pool.is_empty() {
            let idx = pick_weighted(&mut rng, &pool, 1)[0];
            let w = pool.iter().find(|x| x.0 == idx).map(|x| x.1).unwrap_or(1.0);
            pool.retain(|x| x.0 != idx);
            let a = rank::first_artist_norm(s(seeds[idx].get("artist")));
            if !a.is_empty() && used_slot_artists.insert(a) {
                let norm_w = (w / max_seed_w).clamp(0.4, 1.0);
                slots.push((norm_w, seeds[idx].clone()));
            }
        }
    }

    // Resolve up to 6 seed video IDs in parallel, then fetch their YouTube Music radios in parallel.
    let (id0, id1, id2, id3, id4, id5) = tokio::join!(
        seed_video_id(ctx, slots.first().map(|(_, t)| t)),
        seed_video_id(ctx, slots.get(1).map(|(_, t)| t)),
        seed_video_id(ctx, slots.get(2).map(|(_, t)| t)),
        seed_video_id(ctx, slots.get(3).map(|(_, t)| t)),
        seed_video_id(ctx, slots.get(4).map(|(_, t)| t)),
        seed_video_id(ctx, slots.get(5).map(|(_, t)| t)),
    );
    let mut seen_vid: HashSet<String> = HashSet::new();
    let resolved_ids: [String; 6] = [id0, id1, id2, id3, id4, id5].map(|opt| match opt {
        Some(v) if !v.is_empty() && seen_vid.insert(v.clone()) => v,
        _ => String::new(),
    });
    let (r0, r1, r2, r3, r4, r5) = tokio::join!(
        ytm::yt_radio(ctx, &resolved_ids[0]),
        ytm::yt_radio(ctx, &resolved_ids[1]),
        ytm::yt_radio(ctx, &resolved_ids[2]),
        ytm::yt_radio(ctx, &resolved_ids[3]),
        ytm::yt_radio(ctx, &resolved_ids[4]),
        ytm::yt_radio(ctx, &resolved_ids[5]),
    );
    let raw_radios: [(f64, Vec<Value>); 6] = [
        (slots.first().map_or(0.5, |(w, _)| *w), r0),
        (slots.get(1).map_or(0.5, |(w, _)| *w), r1),
        (slots.get(2).map_or(0.5, |(w, _)| *w), r2),
        (slots.get(3).map_or(0.5, |(w, _)| *w), r3),
        (slots.get(4).map_or(0.5, |(w, _)| *w), r4),
        (slots.get(5).map_or(0.5, |(w, _)| *w), r5),
    ];
    let popular = familiarity == "popular";

    // How many of the radios agree on an artist is a strong signal that the artist fits.
    let mut artist_hits: HashMap<String, usize> = HashMap::new();
    for (_, r) in &raw_radios {
        let mut once = HashSet::new();
        for t in r {
            let a = rank::first_artist_norm(s(t.get("artist")));
            if !a.is_empty() && once.insert(a.clone()) {
                *artist_hits.entry(a).or_insert(0) += 1;
            }
        }
    }

    let filtered_radios: Vec<(f64, Vec<Value>)> = raw_radios
        .into_iter()
        .map(|(w, r)| {
            let kept: Vec<Value> = r
                .into_iter()
                .filter(|t| {
                    let art = s(t.get("artist"));
                    let ti = s(t.get("title"));
                    let a = rank::first_artist_norm(art);
                    let artist_blocked = avoid_artists.contains(&a)
                        || art.split([',', '&', ';']).any(|p| avoid_artists.contains(&rank::first_artist_norm(p)));
                    let key = track_key(art, ti);
                    let lkey = loose_key(art, ti);
                    let nk = rank::nkey(art, ti);
                    if avoid_ids.contains(&s(t.get("id")).to_lowercase())
                        || artist_blocked
                        || avoid_keys.contains(&key)
                        || avoid_keys.contains(&lkey)
                        || avoid_keys.contains(&nk)
                        || known.contains(&a)
                    {
                        return false;
                    }
                    // tracks the listener already liked are not "new"; the "Favourite" character keeps them available
                    if familiarity != "favorite" && (favorite_keys.contains(&key) || is_liked(t)) {
                        return false;
                    }
                    let text_all = format!("{ti} {art}");
                    let cyr = has_cyrillic(&text_all);
                    if (language == "russian" && !cyr) || (language == "foreign" && cyr) {
                        return false;
                    }
                    true
                })
                .collect();
            (w, kept)
        })
        .collect();

    let seed_titles: Vec<&str> = seeds
        .iter()
        .take(40)
        .map(|t| s(t.get("title")))
        .filter(|t| !t.is_empty())
        .collect();
    let allow_alt = rank::allow_alt_from_seeds(&seed_titles);

    let signals = rank::Signals {
        affinity: &affinity,
        sound: &sound,
        track_neg: &track_neg,
        artist_hits: &artist_hits,
        dominant,
        language: &language,
        popular,
        allow_alt,
    };

    let cands = rank::merge_radios(&filtered_radios);
    let mut scored: Vec<(f64, rank::Cand)> = Vec::with_capacity(cands.len());
    for c in cands {
        let text_all = format!("{} {}", s(c.track.get("title")), s(c.track.get("artist")));
        let noise = (rng.next() % 1000) as f64 / 1000.0 * 0.35;
        if let Some(sc) = rank::score(&c, &signals, noise, views_of(&c.track), script_of(&text_all)) {
            scored.push((sc, c));
        }
    }
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut taste: Vec<Value> = rank::diversify(scored, 120).into_iter().map(|c| c.track).collect();
    let mut taste_scored = !taste.is_empty();

    // Nothing from YouTube (offline, no likes): artist radios on Deezer, then the country chart.
    let mut chart: Vec<Value> = Vec::new();
    if taste.is_empty() {
        let mut names: Vec<String> = Vec::new();
        for t in seeds.iter().take(12) {
            let first = s(t.get("artist")).split([',', '&', ';']).next().unwrap_or("").trim().to_string();
            if !first.is_empty() && !names.contains(&first) {
                names.push(first);
            }
        }
        rng.shuffle(&mut names);
        for name in names.iter().take(2) {
            taste.extend(artist_radio(ctx, name, popular).await);
        }
        if taste.is_empty() {
            chart = ytm::yt_chart(ctx, &region).await.1;
            taste = chart.clone();
            rng.shuffle(&mut taste);
        }
    } else if seeds.len() < 3 && !no_chart {
        // a new listener: the chart of the country is part of the stream
        chart = ytm::yt_chart(ctx, &region).await.1;
        let mut c = chart.clone();
        if !allow_alt {
            c.retain(|t| rank::alt_version(s(t.get("title"))) != rank::Alt::Strong);
        }
        rng.shuffle(&mut c);
        taste.extend(c.into_iter().take(15));
    }

    let russian_words = language == "russian";
    let mut themed: Vec<Value> = match keyword(&settings, russian_words) {
        Some(k) => keyword_pool(ctx, &k, &mut rng).await,
        None => Vec::new(),
    };
    rng.shuffle(&mut themed);
    if taste.is_empty() && themed.is_empty() {
        taste = ytm::deezer_chart(ctx, 60).await;
        rng.shuffle(&mut taste);
        taste_scored = false;
    }
    let instrumental = language == "instrumental";

    // Optional: an AI model the listener connected themselves re-orders the best candidates.
    if let Some(ai) = body.get("ai").filter(|a| !s(a.get("key")).is_empty()) {
        let head: Vec<Value> = taste.iter().take(40).cloned().collect();
        let liked: Vec<String> = favorites.iter().take(30).map(|t| format!("{} - {}", s(t.get("artist")), s(t.get("title")))).collect();
        let disliked: Vec<String> = body
            .get("dislikedList")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(20)
            .map(|v| s(Some(v)).to_string())
            .collect();
        let mut session_ctx: Vec<String> = Vec::new();
        if let Some(np) = learn.get("nowPlaying") {
            let a = s(np.get("artist")).trim();
            let ti = s(np.get("title")).trim();
            if !a.is_empty() && !ti.is_empty() {
                session_ctx.push(format!("{a} - {ti}"));
            }
        }
        for st in &session_items {
            if session_ctx.len() >= 5 {
                break;
            }
            let a = s(st.get("artist")).trim();
            let ti = s(st.get("title")).trim();
            if !a.is_empty() && !ti.is_empty() {
                let label = format!("{a} - {ti}");
                if !session_ctx.contains(&label) {
                    session_ctx.push(label);
                }
            }
        }
        if let Some((order, dropped)) = crate::ai::rerank(ctx, ai, &liked, &disliked, &session_ctx, &head, &settings).await {
            let mut reordered: Vec<Value> = order.iter().filter_map(|i| head.get(*i).cloned()).collect();
            let used: HashSet<usize> = order.into_iter().collect();
            reordered.extend(
                head.iter()
                    .enumerate()
                    .filter(|(i, _)| !used.contains(i) && !dropped.contains(i))
                    .map(|(_, t)| t.clone()),
            );
            reordered.extend(taste.iter().skip(40).cloned());
            taste = reordered;
        }
    }

    // Discovery: artists the listener does not know yet. How often they come is learned from the reactions to earlier new tracks
    // (explore_rate); the best new candidates are the ones the radios of the listener's own music suggest, the country chart comes after them.
    let seed_artists: HashSet<String> = seeds.iter().map(|t| rank::first_artist_norm(s(t.get("artist")))).collect();
    let familiar: HashSet<String> = list("/knownArtists")
        .iter()
        .map(|a| rank::first_artist_norm(a))
        .chain(affinity.keys().cloned())
        .chain(seed_artists.iter().cloned())
        .collect();
    let first_artist = |t: &Value| rank::first_artist_norm(s(t.get("artist")));
    // The best half of the radio candidates is the usual stream (new artists there are close to the listener's taste anyway);
    // from the weaker half, the artists the listener has never played are kept apart as the "something new" pool.
    let (taste, taste_new): (Vec<Value>, Vec<Value>) = if familiarity == "unknown" {
        (taste, Vec::new())
    } else {
        let cut = taste.len() / 2;
        let mut head = taste;
        let tail = head.split_off(cut);
        let (tail_known, tail_new): (Vec<Value>, Vec<Value>) = tail.into_iter().partition(|t| familiar.contains(&first_artist(t)));
        head.extend(tail_known);
        (head, tail_new)
    };
    let mut explore: Vec<Value> = if familiarity == "favorite" || instrumental || (no_chart && !taste.is_empty()) {
        Vec::new()
    } else {
        if chart.is_empty() {
            chart = ytm::yt_chart(ctx, &region).await.1;
        }
        chart.clone()
    };
    explore.retain(|t| !familiar.contains(&first_artist(t)));
    // a listener of music in one language is not given a chart track in another one as the "new" thing
    if dominant != 0 {
        explore.retain(|t| script_of(&format!("{} {}", s(t.get("title")), s(t.get("artist")))) == dominant);
    }
    rng.shuffle(&mut explore);
    let explore: Vec<Value> = if familiarity == "favorite" || instrumental { Vec::new() } else { taste_new.into_iter().chain(explore).collect() };
    let mut ei = explore.into_iter();

    let mut out: Vec<Value> = Vec::new();
    let mut deferred: Vec<Value> = Vec::new();
    let mut seen = HashSet::new();
    let mut per_artist: HashMap<String, usize> = HashMap::new();
    let has_themed = !themed.is_empty();
    let (mut ti, mut hi) = (taste.into_iter(), themed.into_iter());
    let themed_only = instrumental || (seeds.is_empty() && chart.is_empty() && has_themed);
    let mut turn = 0usize;
    loop {
        if out.len() >= limit + 6 {
            break;
        }
        // With a mood or activity set, every second track comes from the themed pool.
        let from_themed = themed_only || (has_themed && turn.is_multiple_of(2));
        let from_explore = !themed_only && (rng.next() % 10_000) as f64 / 10_000.0 < explore_rate;
        turn += 1;
        let next = if from_explore {
            ei.next()
                .map(|t| (t, true, false))
                .or_else(|| hi.next().map(|t| (t, false, false)))
                .or_else(|| ti.next().map(|t| (t, false, taste_scored)))
        } else if from_themed {
            hi.next()
                .map(|t| (t, false, false))
                .or_else(|| if instrumental { None } else { ti.next().map(|t| (t, false, taste_scored)) })
                .or_else(|| if instrumental { None } else { ei.next().map(|t| (t, true, false)) })
        } else {
            ti.next()
                .map(|t| (t, false, taste_scored))
                .or_else(|| hi.next().map(|t| (t, false, false)))
                .or_else(|| ei.next().map(|t| (t, true, false)))
        };
        let Some((mut t, is_new, is_scored)) = next else { break };
        // a track offered as something new is marked, so that the reaction to it teaches how often to try new music
        if is_new {
            t["waveNew"] = json!(true);
        }
        let (title, artist) = (s(t.get("title")).to_string(), s(t.get("artist")).to_string());
        let a = norm(&artist);
        let first = rank::first_artist_norm(&artist);
        let artist_blocked = avoid_artists.contains(&a)
            || avoid_artists.contains(&first)
            || artist.split([',', '&', ';']).any(|p| avoid_artists.contains(&rank::first_artist_norm(p)));
        let lkey = loose_key(&artist, &title);
        let nk = rank::nkey(&artist, &title);
        if avoid_ids.contains(&s(t.get("id")).to_lowercase())
            || artist_blocked
            || known.contains(&a)
            || known.contains(&first)
            || avoid_keys.contains(&track_key(&artist, &title))
            || avoid_keys.contains(&lkey)
            || avoid_keys.contains(&nk)
        {
            continue;
        }
        if track_neg.get(&nk).copied().unwrap_or(0.0) <= -3.5 {
            continue;
        }
        if !is_scored && !allow_alt && rank::alt_version(&title) == rank::Alt::Strong {
            continue;
        }
        if familiarity != "favorite" && is_liked(&t) {
            continue;
        }
        let cyr = has_cyrillic(&title) || has_cyrillic(&artist);
        if (language == "russian" && !cyr) || (language == "foreign" && cyr) {
            continue;
        }
        if !seen.insert(format!("{a}:{}", norm(&title))) || (!nk.ends_with("::") && !seen.insert(nk)) {
            continue;
        }
        // the artist of the last few tracks is held back; if there is not enough other music, these tracks come last
        if recent_artists.contains(&first) {
            deferred.push(t);
            continue;
        }
        let n = per_artist.entry(first).or_insert(0);
        if *n >= 1 {
            deferred.push(t);
            continue;
        }
        *n += 1;
        out.push(t);
    }
    for t in deferred {
        if out.len() >= limit + 6 {
            break;
        }
        let first = rank::first_artist_norm(s(t.get("artist")));
        let n = per_artist.entry(first).or_insert(0);
        if *n >= 2 {
            continue;
        }
        *n += 1;
        out.push(t);
    }
    // a track found only by name gets its real video here, or it is left out: everything the stream offers plays exactly itself
    let mut out = ytm::confirm_tracks(ctx, out).await;
    out.truncate(limit);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyword_supports_time_of_day_in_ru_and_en() {
        assert_eq!(keyword(&json!({ "activity": "morning" }), true).as_deref(), Some("доброе утро музыка"));
        assert_eq!(keyword(&json!({ "activity": "day" }), true).as_deref(), Some("дневной ритм музыка"));
        assert_eq!(keyword(&json!({ "activity": "evening" }), true).as_deref(), Some("вечерняя музыка"));
        assert_eq!(keyword(&json!({ "activity": "night" }), true).as_deref(), Some("ночной драйв"));
        assert_eq!(keyword(&json!({ "activity": "night" }), false).as_deref(), Some("late night drive"));
    }

    #[test]
    fn loose_key_matches_normalized_client_avoid_keys() {
        assert_eq!(
            loose_key("owar1 & соня лирика", "Нет сердца (Official Audio)"),
            format!("{}::{}", norm("owar1"), norm("нет сердца"))
        );
        assert_eq!(
            loose_key("Artist, Guest", "Song Title [prod. beat] feat. Someone"),
            format!("{}::{}", norm("artist"), norm("song title"))
        );
        assert_eq!(script_of("слезы ханой город шалаф"), 1);
    }

    #[test]
    fn parse_track_neg_normalizes_keys_with_nkey() {
        let learn = json!({
            "trackNeg": {
                "Ёлка::Прованс (Official Video)": -2.5,
                "Artist::Positive": 1.5,
                "BadArtist::Skipped Track": -4.0
            }
        });
        let parsed = parse_track_neg(&learn);
        assert_eq!(parsed.get(&rank::nkey("елка", "прованс")), Some(&-2.5));
        assert_eq!(parsed.get(&rank::nkey("BadArtist", "Skipped Track")), Some(&-4.0));
        assert!(!parsed.contains_key(&rank::nkey("Artist", "Positive")));
    }
}
