// Pure candidate merging, scoring, version filtering, and MMR diversification for "My Vibe".
use std::collections::{HashMap, HashSet};

use serde_json::Value;

fn s(v: Option<&Value>) -> &str {
    v.and_then(Value::as_str).unwrap_or("")
}

pub const ARTIST_BAN_THRESHOLD: f64 = -6.0;

pub fn fold(input: &str) -> String {
    input
        .chars()
        .map(|c| match c {
            'ё' => 'е',
            'Ё' => 'Е',
            _ => c,
        })
        .collect()
}

fn norm_folded(input: &str) -> String {
    fold(input)
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

fn split_primary_artist(folded: &str) -> String {
    let trimmed = folded.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    // Protect Slash-containing band names like AC/DC before splitting collaborations.
    const SLASH_TOKEN: &str = "\u{E000}";
    let mut work = trimmed.to_string();
    for pat in ["AC/DC", "ac/dc", "Ac/Dc", "AC / DC", "ac / dc"] {
        if work.contains(pat) {
            work = work.replace(pat, &format!("AC{SLASH_TOKEN}DC"));
        }
    }
    let first_delim = work.split([',', '&', ';', '/']).next().unwrap_or(&work);
    let low = first_delim.to_lowercase();
    let feat_cut = [
        " feat.",
        " feat ",
        " ft.",
        " ft ",
        " featuring ",
        " with ",
        " x ",
        " × ",
        " (feat",
        " [feat",
        " (ft.",
        " [ft.",
    ]
    .iter()
    .filter_map(|m| low.find(m))
    .min()
    .unwrap_or(low.len());
    first_delim[..feat_cut]
        .replace(SLASH_TOKEN, "/")
        .trim()
        .to_string()
}

fn strip_channel_suffixes(primary: &str) -> String {
    let mut cur = primary.trim().to_string();
    loop {
        let low = cur.to_lowercase();
        let mut changed = false;
        for suf in [
            " - topic",
            "- topic",
            " - official",
            " official channel",
            " official",
            " records",
        ] {
            if low.ends_with(suf) {
                let keep = cur.len() - suf.len();
                let cand = cur[..keep].trim_end_matches([' ', '-', '_', '–', '—']).trim();
                if !cand.is_empty() {
                    cur = cand.to_string();
                    changed = true;
                    break;
                }
            }
        }
        if !changed && low.ends_with("vevo") && cur.len() > 5 {
            let cand = cur[..cur.len() - 4].trim_end_matches([' ', '-', '_']).trim();
            if cand.chars().count() >= 2 {
                cur = cand.to_string();
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    cur
}

/// Normalized primary artist key aligned with frontend JS (`getTrackNormalizedKey` / `waveMainArtist`).
pub fn artist_key(artist: &str) -> String {
    let folded = fold(artist);
    let primary = split_primary_artist(&folded);
    let cleaned = strip_channel_suffixes(&primary);
    let alnum = norm_folded(&cleaned);
    if !alnum.is_empty() {
        alnum
    } else {
        cleaned.chars().filter(|c| !c.is_whitespace()).collect()
    }
}

pub fn first_artist_norm(artist: &str) -> String {
    artist_key(artist)
}

fn is_edition_or_meta_suffix(suffix_low: &str) -> bool {
    const EDITION_KEYWORDS: &[&str] = &[
        "remaster",
        "live",
        "official",
        "audio",
        "video",
        "lyric",
        "visualizer",
        "remix",
        "edit",
        "version",
        "mix",
        "mono",
        "stereo",
        "deluxe",
        "edition",
        "bonus",
        "explicit",
        "clean",
        "radio",
        "acoustic",
        "instrumental",
        "demo",
        "session",
        "anniversary",
        "soundtrack",
        "ost",
        "prod",
        "slowed",
        "sped up",
        "speed up",
        "nightcore",
        "reverb",
        "karaoke",
        "cover",
        "extended",
    ];
    EDITION_KEYWORDS.iter().any(|kw| suffix_low.contains(kw))
}

/// Cleans a track title while stripping a leading `"{Artist} - "` YouTube prefix first
/// and only chopping trailing `" - ..."` suffixes when they match edition/remaster/live/official tags.
pub fn clean_title(artist: &str, title: &str) -> String {
    let art_norm = artist_key(artist);
    let ft = fold(title);
    let trimmed = ft.trim();

    // 1. If the title starts with "{Artist} - {Real Title}", strip the leading artist prefix first!
    let mut body = trimmed;
    for sep in [" - ", " – ", " — "] {
        if let Some((left, right)) = body.split_once(sep) {
            let left_norm = artist_key(left);
            if !art_norm.is_empty()
                && !left_norm.is_empty()
                && (left_norm == art_norm || art_norm.contains(&left_norm) || left_norm.contains(&art_norm))
                && !right.trim().is_empty()
            {
                body = right.trim();
                break;
            }
        }
    }

    // 2. Strip parentheticals/brackets (falling back to inner text if the entire title was bracketed, e.g. "(Intro)").
    let mut no_brackets = String::new();
    let mut inner_only = String::new();
    let mut depth = 0i32;
    for c in body.chars() {
        match c {
            '(' | '[' => {
                depth += 1;
                inner_only.push(' ');
            }
            ')' | ']' => {
                depth = (depth - 1).max(0);
                inner_only.push(' ');
            }
            _ if depth == 0 => no_brackets.push(c),
            _ => inner_only.push(c),
        }
    }
    let stage = if norm_folded(&no_brackets).is_empty() {
        inner_only
    } else {
        no_brackets
    };

    // 3. Strip featuring clauses.
    let low = stage.to_lowercase();
    let feat_cut = [" feat.", " feat ", " ft.", " ft ", " featuring "]
        .iter()
        .filter_map(|m| low.find(m))
        .min()
        .unwrap_or(low.len());
    let mut base = low[..feat_cut].trim().to_string();

    // 4. Only chop trailing " - ..." if the suffix matches edition/remaster/live/official keywords.
    for sep in [" - ", " – ", " — "] {
        if let Some((left, right)) = base.split_once(sep)
            && !left.trim().is_empty()
            && is_edition_or_meta_suffix(right)
        {
            base = left.trim().to_string();
            break;
        }
    }

    let out = norm_folded(&base);
    if !out.is_empty() {
        out
    } else {
        let fallback = norm_folded(body);
        if !fallback.is_empty() {
            fallback
        } else {
            body.chars().filter(|c| !c.is_whitespace()).collect()
        }
    }
}

/// Normalized track key that folds `ё`/`Ё` -> `е`/`Е`, strips leading `"Artist - "` prefixes,
/// parentheticals, featuring clauses, and edition suffixes.
pub fn nkey(artist: &str, title: &str) -> String {
    format!("{}::{}", artist_key(artist), clean_title(artist, title))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Alt {
    None,
    Soft,
    Strong,
}

fn has_word_phrase(haystack: &str, needle: &str) -> bool {
    for (start, _) in haystack.match_indices(needle) {
        let before_ok = haystack[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric());
        let after_ok = haystack[start + needle.len()..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric());
        if before_ok && after_ok {
            return true;
        }
    }
    false
}

pub fn alt_version(title: &str) -> Alt {
    let low = title.to_lowercase();
    const STRONG: &[&str] = &[
        "sped up",
        "speed up",
        "slowed",
        "nightcore",
        "8d audio",
        "8d",
        "karaoke",
        "bass boosted",
        "reverb",
        "1 hour",
        "10 hours",
        "hour loop",
    ];
    if STRONG.iter().any(|p| has_word_phrase(&low, p)) {
        return Alt::Strong;
    }

    let mut bracket_text = String::new();
    let mut depth = 0i32;
    for c in low.chars() {
        match c {
            '(' | '[' => {
                depth += 1;
                bracket_text.push(' ');
            }
            ')' | ']' => {
                depth = (depth - 1).max(0);
                bracket_text.push(' ');
            }
            _ if depth > 0 => bracket_text.push(c),
            _ => {}
        }
    }
    let after_dash = low.split_once(" - ").map(|(_, rest)| rest).unwrap_or("");

    const SOFT: &[&str] = &[
        "remix",
        "live",
        "cover",
        "acoustic",
        "instrumental",
        "mashup",
        "extended",
    ];
    if SOFT
        .iter()
        .any(|p| has_word_phrase(&bracket_text, p) || has_word_phrase(after_dash, p))
    {
        return Alt::Soft;
    }

    Alt::None
}

pub fn allow_alt_from_seeds(titles: &[&str]) -> bool {
    if titles.len() < 2 {
        return false;
    }
    let strong = titles
        .iter()
        .filter(|t| alt_version(t) == Alt::Strong)
        .count();
    strong >= 2 && strong * 10 >= titles.len() * 3
}

#[derive(Clone, Debug)]
pub struct Cand {
    pub track: Value,
    pub key: String,
    pub artist: String,
    pub support: f64,
    pub radios: usize,
    pub best_pos: usize,
    pub source: usize,
}

pub fn merge_radios(radios: &[(f64, Vec<Value>)]) -> Vec<Cand> {
    let max_w = radios
        .iter()
        .filter(|(_, list)| !list.is_empty())
        .map(|(w, _)| *w)
        .fold(0.0_f64, f64::max);

    struct Acc {
        cand: Cand,
        best_contrib: f64,
    }

    let mut items: Vec<Acc> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();

    for (r_idx, (raw_w, list)) in radios.iter().enumerate() {
        if list.is_empty() {
            continue;
        }
        let w_r = if max_w > 0.0 {
            (*raw_w / max_w).max(0.3)
        } else {
            1.0
        };
        let mut seen_in_radio: HashSet<String> = HashSet::new();
        for (pos, t) in list.iter().enumerate() {
            let artist_raw = s(t.get("artist"));
            let title_raw = s(t.get("title"));
            if artist_raw.trim().is_empty() || title_raw.trim().is_empty() {
                continue;
            }
            let artist = first_artist_norm(artist_raw);
            let key = nkey(artist_raw, title_raw);
            if artist.is_empty() || key.is_empty() || key.starts_with("::") || key.ends_with("::") {
                continue;
            }
            if !seen_in_radio.insert(key.clone()) {
                continue;
            }
            let contrib = w_r / (1.0 + pos as f64 / 12.0);
            if let Some(&idx) = index.get(&key) {
                let acc = &mut items[idx];
                acc.cand.support += contrib;
                acc.cand.radios += 1;
                if pos < acc.cand.best_pos {
                    acc.cand.best_pos = pos;
                }
                if contrib > acc.best_contrib {
                    acc.best_contrib = contrib;
                    acc.cand.source = r_idx;
                }
            } else {
                let idx = items.len();
                index.insert(key.clone(), idx);
                items.push(Acc {
                    cand: Cand {
                        track: t.clone(),
                        key,
                        artist,
                        support: contrib,
                        radios: 1,
                        best_pos: pos,
                        source: r_idx,
                    },
                    best_contrib: contrib,
                });
            }
        }
    }

    items.into_iter().map(|acc| acc.cand).collect()
}

pub struct Signals<'a> {
    pub affinity: &'a HashMap<String, f64>,
    pub sound: &'a HashMap<String, f64>,
    pub track_neg: &'a HashMap<String, f64>,
    pub artist_hits: &'a HashMap<String, usize>,
    pub dominant: u8,
    pub language: &'a str,
    pub popular: bool,
    pub allow_alt: bool,
}

pub fn score(c: &Cand, s: &Signals, noise: f64, views: f64, script: u8) -> Option<f64> {
    let af = s.affinity.get(&c.artist).copied().filter(|v| v.is_finite()).unwrap_or(0.0);
    if af <= ARTIST_BAN_THRESHOLD {
        return None;
    }
    let neg = s
        .track_neg
        .get(&c.key)
        .copied()
        .filter(|v| v.is_finite())
        .unwrap_or(0.0)
        .min(0.0);
    if neg <= -3.5 {
        return None;
    }
    let hits = s.artist_hits.get(&c.artist).copied().unwrap_or(1).max(1);
    let snd = s
        .sound
        .get(&c.artist)
        .copied()
        .filter(|v| v.is_finite())
        .unwrap_or(0.0)
        .clamp(-1.5, 1.5);

    let mut sc = 1.2 * c.support
        + 0.8 * (c.radios.saturating_sub(1) as f64)
        + 0.5 * ((hits - 1) as f64)
        + 0.45 * af.clamp(ARTIST_BAN_THRESHOLD, 4.0)
        + 0.9 * snd
        + 0.8 * neg;

    if s.popular {
        sc += (views.max(1.0).log10() - 5.0).max(0.0) * 0.5;
    } else if views > 0.0 {
        sc += (0.08 * (views.log10() - 4.0).max(0.0)).min(0.3);
        if views < 2000.0 && af <= 0.0 {
            sc -= 0.4;
        }
    }

    if s.language.is_empty() && s.dominant != 0 && script != s.dominant {
        sc -= 1.6;
    }

    if !s.allow_alt {
        let title = c.track.get("title").and_then(Value::as_str).unwrap_or("");
        match alt_version(title) {
            Alt::Strong => sc -= 2.5,
            Alt::Soft if s.language == "instrumental" && title.to_lowercase().contains("instrumental") => {}
            Alt::Soft => sc -= 0.8,
            Alt::None => {}
        }
    }

    Some(sc + noise)
}

pub fn diversify(mut scored: Vec<(f64, Cand)>, take: usize) -> Vec<Cand> {
    let mut out: Vec<Cand> = Vec::with_capacity(take.min(scored.len()));
    let mut cnt_artist: HashMap<String, usize> = HashMap::new();
    let mut recent_sources: Vec<usize> = Vec::new();

    while out.len() < take && !scored.is_empty() {
        let mut best_idx = 0usize;
        let mut best_val = f64::NEG_INFINITY;
        for (i, (sc, cand)) in scored.iter().enumerate() {
            let artist_cnt = cnt_artist.get(&cand.artist).copied().unwrap_or(0) as f64;
            let src_matches = recent_sources
                .iter()
                .rev()
                .take(2)
                .filter(|&&src| src == cand.source)
                .count() as f64;
            let val = *sc - 1.2 * artist_cnt - 0.25 * src_matches;
            if val > best_val {
                best_val = val;
                best_idx = i;
            }
        }
        let (_, chosen) = scored.remove(best_idx);
        *cnt_artist.entry(chosen.artist.clone()).or_insert(0) += 1;
        recent_sources.push(chosen.source);
        out.push(chosen);
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn mk(artist: &str, title: &str) -> Value {
        json!({ "id": format!("{artist}-{title}"), "artist": artist, "title": title })
    }

    #[test]
    fn alt_version_classifies_strong_soft_and_none() {
        assert_eq!(alt_version("Song (Sped Up)"), Alt::Strong);
        assert_eq!(alt_version("song slowed + reverb"), Alt::Strong);
        assert_eq!(alt_version("Nightcore - X"), Alt::Strong);
        assert_eq!(alt_version("X (Karaoke Version)"), Alt::Strong);
        assert_eq!(alt_version("Track [8D Audio]"), Alt::Strong);
        assert_eq!(alt_version("Track Bass Boosted"), Alt::Strong);
        assert_eq!(alt_version("Track 10 Hours"), Alt::Strong);

        assert_eq!(alt_version("X (Remix)"), Alt::Soft);
        assert_eq!(alt_version("X - Live"), Alt::Soft);
        assert_eq!(alt_version("X [Acoustic]"), Alt::Soft);
        assert_eq!(alt_version("X (Instrumental)"), Alt::Soft);

        assert_eq!(alt_version("Live Your Life"), Alt::None);
        assert_eq!(alt_version("Speed of Light"), Alt::None);
        assert_eq!(alt_version("Нет сердца"), Alt::None);
    }

    #[test]
    fn fold_and_nkey_normalize_yo_and_suffixes() {
        assert_eq!(
            nkey("Ёлка", "Прованс (Official Video)"),
            nkey("елка", "прованс")
        );
        assert_eq!(
            nkey("owar1 & соня лирика", "Нет сердца (Official Audio)"),
            "owar1::нетсердца"
        );
        // YouTube "Artist - Song" titles must not collapse different songs into "artist::artist"
        assert_eq!(nkey("Кино", "Кино - Группа крови"), "кино::группакрови");
        assert_eq!(nkey("Кино", "Кино - Кукушка"), "кино::кукушка");
        assert_ne!(
            nkey("Кино", "Кино - Группа крови"),
            nkey("Кино", "Кино - Кукушка")
        );
        assert_eq!(
            nkey("Pink Floyd", "Time - Remastered 2011"),
            "pinkfloyd::time"
        );
        // Hyphenated song titles without edition keywords keep both parts
        assert_eq!(
            nkey("Pink Floyd", "Speak to Me - Breathe"),
            "pinkfloyd::speaktomebreathe"
        );
        // Artist key alignment (Topic, VEVO, feat., AC/DC)
        assert_eq!(artist_key("AC/DC"), "acdc");
        assert_eq!(artist_key("AC/DC feat. Brian Johnson"), "acdc");
        assert_eq!(artist_key("Eminem feat. Rihanna"), "eminem");
        assert_eq!(artist_key("EminemVEVO"), "eminem");
        assert_eq!(artist_key("Кино - Topic"), "кино");
        assert_eq!(artist_key("Official HIGE DANdism"), "officialhigedandism");
    }

    #[test]
    fn merge_radios_aggregates_overlap_and_support() {
        let r0 = vec![mk("ArtistA", "Shared Song"), mk("ArtistB", "Only R0")];
        let r1 = vec![mk("ArtistA", "Shared Song (Official Audio)"), mk("ArtistC", "Only R1")];
        let merged = merge_radios(&[(1.0, r0), (0.8, r1)]);

        let shared = merged.iter().find(|c| c.artist == "artista").unwrap();
        let single = merged.iter().find(|c| c.artist == "artistb").unwrap();
        assert_eq!(shared.radios, 2);
        assert_eq!(single.radios, 1);
        assert!(shared.support > single.support);
        assert_eq!(shared.source, 0);
    }

    #[test]
    fn score_filters_negatives_and_penalizes_alt_unless_allowed() {
        let mut affinity = HashMap::new();
        let sound = HashMap::new();
        let mut track_neg = HashMap::new();
        let artist_hits = HashMap::new();

        let normal = Cand {
            track: mk("ArtistA", "Normal Track"),
            key: nkey("ArtistA", "Normal Track"),
            artist: first_artist_norm("ArtistA"),
            support: 1.0,
            radios: 1,
            best_pos: 0,
            source: 0,
        };
        let sped = Cand {
            track: mk("ArtistA", "Normal Track (Sped Up)"),
            key: nkey("ArtistA", "Sped Track"),
            artist: first_artist_norm("ArtistA"),
            support: 1.0,
            radios: 1,
            best_pos: 0,
            source: 0,
        };

        let sig = Signals {
            affinity: &affinity,
            sound: &sound,
            track_neg: &track_neg,
            artist_hits: &artist_hits,
            dominant: 0,
            language: "",
            popular: false,
            allow_alt: false,
        };
        let s_norm = score(&normal, &sig, 0.0, 0.0, 0).unwrap();
        let s_sped = score(&sped, &sig, 0.0, 0.0, 0).unwrap();
        assert!(s_sped < s_norm - 2.0);

        let sig_allow = Signals { allow_alt: true, ..sig };
        let s_sped_allowed = score(&sped, &sig_allow, 0.0, 0.0, 0).unwrap();
        assert!((s_sped_allowed - s_norm).abs() < 1e-9);

        track_neg.insert(normal.key.clone(), -4.0);
        let sig_neg = Signals {
            affinity: &affinity,
            sound: &sound,
            track_neg: &track_neg,
            artist_hits: &artist_hits,
            dominant: 0,
            language: "",
            popular: false,
            allow_alt: false,
        };
        assert!(score(&normal, &sig_neg, 0.0, 0.0, 0).is_none());

        track_neg.clear();
        // Single quick skip (-4.5) penalizes the artist without banning them outright
        affinity.insert(normal.artist.clone(), -4.5);
        let sig_single_skip = Signals {
            affinity: &affinity,
            sound: &sound,
            track_neg: &track_neg,
            artist_hits: &artist_hits,
            dominant: 0,
            language: "",
            popular: false,
            allow_alt: false,
        };
        let s_skipped = score(&normal, &sig_single_skip, 0.0, 0.0, 0).expect("single skip must not ban artist");
        assert!(s_skipped < s_norm);

        // Multiple skips / explicit dislike (<= -6.0) bans the artist
        affinity.insert(normal.artist.clone(), -6.5);
        let sig_af = Signals {
            affinity: &affinity,
            sound: &sound,
            track_neg: &track_neg,
            artist_hits: &artist_hits,
            dominant: 0,
            language: "",
            popular: false,
            allow_alt: false,
        };
        assert!(score(&normal, &sig_af, 0.0, 0.0, 0).is_none());
    }

    #[test]
    fn diversify_spreads_artists_and_sources() {
        let mk_cand = |artist: &str, title: &str, src: usize| Cand {
            track: mk(artist, title),
            key: nkey(artist, title),
            artist: first_artist_norm(artist),
            support: 1.0,
            radios: 1,
            best_pos: 0,
            source: src,
        };
        let scored = vec![
            (3.0, mk_cand("SameArtist", "Track 1", 0)),
            (2.9, mk_cand("SameArtist", "Track 2", 0)),
            (2.8, mk_cand("ArtistTwo", "Track A", 0)),
            (2.75, mk_cand("ArtistThree", "Track B", 1)),
            (2.7, mk_cand("ArtistFour", "Track C", 2)),
        ];
        let picked = diversify(scored, 4);
        assert_eq!(picked.len(), 4);
        let first_three_artists: HashSet<&str> =
            picked.iter().take(3).map(|c| c.artist.as_str()).collect();
        assert_eq!(first_three_artists.len(), 3);
        // After source 0 is picked first, source 1 beats source 0 (2.75 vs 2.8 - 0.25 = 2.55)
        assert_eq!(picked[0].source, 0);
        assert_eq!(picked[1].source, 1);
    }

    #[test]
    fn allow_alt_from_seeds_requires_threshold_and_min_two() {
        assert!(!allow_alt_from_seeds(&["Song (Sped Up)"]));
        assert!(!allow_alt_from_seeds(&["Song (Sped Up)", "Normal", "Other", "More"]));
        assert!(allow_alt_from_seeds(&[
            "Song (Sped Up)",
            "Track (Slowed)",
            "Normal",
            "Other",
            "More"
        ]));
        assert!(!allow_alt_from_seeds(&[
            "Song (Sped Up)",
            "Track (Slowed)",
            "A",
            "B",
            "C",
            "D",
            "E"
        ]));
    }
}
