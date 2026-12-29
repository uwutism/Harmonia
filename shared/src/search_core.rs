//! Pure entity-aware catalog search and relevance scoring shared across
//! `harmonia-shared`, `harmonia-server`, `harmonia-desktop`, and `harmonia-android`.
//!
//! Deliberately depends only on `std` and `uuid` so `harmonia-server` can include
//! this exact implementation via `#[path]` without modifying `Cargo.lock`.

use std::collections::{HashMap, HashSet};
use uuid::Uuid;

#[derive(Debug, Clone, Copy)]
pub struct SearchArtistView<'a> {
    pub id: Uuid,
    pub name: &'a str,
    pub sort_name: Option<&'a str>,
}

#[derive(Debug, Clone, Copy)]
pub struct SearchAlbumView<'a> {
    pub id: Uuid,
    pub title: &'a str,
    pub album_artist_id: Option<Uuid>,
    pub year: Option<i32>,
}

#[derive(Debug, Clone, Copy)]
pub struct SearchTrackView<'a> {
    pub id: Uuid,
    pub title: &'a str,
    pub album_id: Uuid,
    pub artist_ids: &'a [Uuid],
    pub track_number: i32,
    pub disc_number: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BestMatchRef {
    Artist(Uuid),
    Album(Uuid),
    Track(Uuid),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RankedSearchIds {
    pub best: Option<BestMatchRef>,
    pub artist_ids: Vec<Uuid>,
    pub album_ids: Vec<Uuid>,
    pub track_ids: Vec<Uuid>,
}

/// Normalize Unicode text for whitespace, case, Cyrillic `ё -> е`, and common combining/accent diacritics.
pub fn normalize_search_text(input: &str) -> String {
    let composed = compose_nfd_latin_cyrillic(input);
    let mut out = String::with_capacity(composed.len());
    let mut prev_space = true;
    for ch in composed.chars() {
        if ch.is_control()
            || matches!(
                ch,
                '\u{FEFF}' | '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{2060}'
            )
            || ('\u{0300}'..='\u{036F}').contains(&ch)
        {
            continue;
        }
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
            continue;
        }
        prev_space = false;
        let folded = fold_char(ch);
        for lc in folded.to_lowercase() {
            out.push(lc);
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn compose_nfd_latin_cyrillic(input: &str) -> String {
    if input.is_ascii() {
        return input.to_string();
    }
    let mut out: Vec<char> = Vec::with_capacity(input.len());
    for ch in input.chars() {
        if let Some(&prev) = out.last() {
            let mapped = match (prev, ch) {
                ('И', '\u{0306}') => Some('Й'),
                ('и', '\u{0306}') => Some('й'),
                ('Е', '\u{0308}') => Some('Ё'),
                ('е', '\u{0308}') => Some('ё'),
                _ => None,
            };
            if let Some(c) = mapped {
                *out.last_mut().unwrap() = c;
                continue;
            }
        }
        out.push(ch);
    }
    out.into_iter().collect()
}

fn fold_char(ch: char) -> char {
    match ch {
        'Ё' | 'ё' => 'е',
        'Á' | 'À' | 'Â' | 'Ä' | 'Ã' | 'Å' | 'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
        'Ç' | 'Ć' | 'Č' | 'ç' | 'ć' | 'č' => 'c',
        'É' | 'È' | 'Ê' | 'Ë' | 'é' | 'è' | 'ê' | 'ë' => 'e',
        'Í' | 'Ì' | 'Î' | 'Ï' | 'í' | 'ì' | 'î' | 'ï' => 'i',
        'Ñ' | 'ñ' => 'n',
        'Ó' | 'Ò' | 'Ô' | 'Ö' | 'Õ' | 'Ø' | 'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' => 'o',
        'Š' | 'Ś' | 'š' | 'ś' => 's',
        'Ú' | 'Ù' | 'Û' | 'Ü' | 'ú' | 'ù' | 'û' | 'ü' => 'u',
        'Ý' | 'Ÿ' | 'ý' | 'ÿ' => 'y',
        'Ž' | 'Ź' | 'ž' | 'ź' => 'z',
        other => other,
    }
}

/// Extract clean lowercase alphanumeric tokens with punctuation and diacritics stripped.
pub fn search_tokens(input: &str) -> Vec<String> {
    let norm = normalize_search_text(input);
    let mut tokens = Vec::new();
    let mut cur = String::new();
    for ch in norm.chars() {
        if ch.is_alphanumeric() {
            cur.push(ch);
        } else if !cur.is_empty() {
            tokens.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

fn stripped_joined(tokens: &[String]) -> String {
    tokens.concat()
}

fn strip_feat_tokens(tokens: &[String]) -> Vec<String> {
    tokens
        .iter()
        .filter(|t| !matches!(t.as_str(), "feat" | "ft" | "featuring"))
        .cloned()
        .collect()
}

/// Computes an entity-name relevance score in `[0, 1000]` for a candidate label (`candidate`)
/// and optional `sort_name` against a query.
pub fn score_name_match(candidate: &str, sort_name: Option<&str>, query: &str) -> i32 {
    let best_primary = score_single_label(candidate, query);
    if let Some(alt) = sort_name.map(str::trim).filter(|s| !s.is_empty()) {
        // Slightly discount sort_name vs canonical display name on exact ties
        best_primary.max((score_single_label(alt, query) * 98) / 100)
    } else {
        best_primary
    }
}

fn score_single_label(candidate: &str, query: &str) -> i32 {
    let q_raw = query
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let c_raw = candidate
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    if q_raw.is_empty() || c_raw.is_empty() {
        return 0;
    }

    // Tier 1: Exact raw folded string match
    if c_raw == q_raw {
        return 1000;
    }

    let q_norm = normalize_search_text(query);
    let c_norm = normalize_search_text(candidate);
    if q_norm.is_empty() || c_norm.is_empty() {
        return 0;
    }

    // Tier 2: Exact normalized match (diacritics / whitespace / case folded)
    if c_norm == q_norm {
        return 960;
    }

    let q_tokens = search_tokens(query);
    let c_tokens = search_tokens(candidate);
    if q_tokens.is_empty() || c_tokens.is_empty() {
        if c_norm.contains(&q_norm) {
            return 600;
        }
        return 0;
    }

    let q_joined = stripped_joined(&q_tokens);
    let c_joined = stripped_joined(&c_tokens);
    if c_joined == q_joined {
        return 950;
    }

    // Strip featuring markers ("feat", "ft", "featuring") for clean multi-artist equivalence
    let q_core = strip_feat_tokens(&q_tokens);
    let c_core = strip_feat_tokens(&c_tokens);
    if !q_core.is_empty() && q_core == c_core {
        return 930;
    }

    // Tier 3: Strong prefix match (exact prefix of whole name or joined token string)
    if c_norm.starts_with(&q_norm) {
        let len_bonus = ((q_norm.len() * 40) / c_norm.len().max(1)).min(40) as i32;
        return 820 + len_bonus;
    }
    if !q_joined.is_empty() && c_joined.starts_with(&q_joined) {
        return 805;
    }
    if let Some(first_tok) = c_tokens.first() {
        if q_tokens.len() == 1 && *first_tok == q_tokens[0] {
            return 810;
        }
        if q_tokens.len() == 1 && first_tok.starts_with(&q_tokens[0]) {
            return 780;
        }
    }

    // Tier 4: Contiguous token-sequence or all-token word boundary match
    let query_match_tokens = if q_core.is_empty() {
        &q_tokens
    } else {
        &q_core
    };
    if c_tokens.len() >= query_match_tokens.len()
        && c_tokens
            .windows(query_match_tokens.len())
            .any(|w| w == query_match_tokens.as_slice())
    {
        return 760;
    }

    let all_exact_tokens = query_match_tokens
        .iter()
        .all(|qt| c_tokens.iter().any(|ct| ct == qt));
    if all_exact_tokens {
        return 720;
    }

    let all_prefix_tokens = query_match_tokens
        .iter()
        .all(|qt| c_tokens.iter().any(|ct| ct.starts_with(qt)));
    if all_prefix_tokens {
        return 670;
    }

    // Tier 5: Substring match inside normalized name
    if c_norm.contains(&q_norm) || (!q_joined.is_empty() && c_joined.contains(&q_joined)) {
        return 600;
    }

    // Tier 6: Bounded ordered fuzzy / typo-tolerant match for >= 4-char queries
    if q_joined.chars().count() >= 4 && fuzzy_ordered_match(&c_joined, &q_joined) {
        return 420;
    }

    0
}

fn fuzzy_ordered_match(candidate: &str, query: &str) -> bool {
    let q_chars: Vec<char> = query.chars().collect();
    let c_chars: Vec<char> = candidate.chars().collect();
    if q_chars.len() < 4 || c_chars.len() > q_chars.len() * 2 + 4 {
        return false;
    }
    let mut qi = 0usize;
    let mut matched = 0usize;
    let mut first_hit = None;
    let mut last_hit = 0usize;
    for (ci, &ch) in c_chars.iter().enumerate() {
        if qi < q_chars.len() && ch == q_chars[qi] {
            if first_hit.is_none() {
                first_hit = Some(ci);
            }
            last_hit = ci;
            qi += 1;
            matched += 1;
        }
    }
    if matched < q_chars.len() {
        return false;
    }
    let span = last_hit + 1 - first_hit.unwrap_or(0);
    span <= q_chars.len() + 3
}

/// Extract optional inline featured artists from track titles such as
/// `"Song (feat. Artist B & Artist C)"` or `"Song [ft. Guest]"`.
pub fn extract_title_featured_segment(title: &str) -> Option<&str> {
    let lower = title.to_ascii_lowercase();
    for marker in [
        "(feat.",
        "(ft.",
        "[feat.",
        "[ft.",
        "feat.",
        "ft.",
        "featuring ",
    ] {
        if let Some(pos) = lower.find(marker) {
            return title.get(pos..);
        }
    }
    None
}

/// Entity-aware search and relevance ranking shared between server, Desktop, and Android.
pub fn search_catalog_views<'a>(
    artists: &[SearchArtistView<'a>],
    albums: &[SearchAlbumView<'a>],
    tracks: &[SearchTrackView<'a>],
    query: &str,
) -> RankedSearchIds {
    let q_clean = query.trim();
    if q_clean.is_empty() {
        return RankedSearchIds::default();
    }

    let artist_by_id: HashMap<Uuid, SearchArtistView<'a>> =
        artists.iter().copied().map(|a| (a.id, a)).collect();
    let album_by_id: HashMap<Uuid, SearchAlbumView<'a>> =
        albums.iter().copied().map(|a| (a.id, a)).collect();

    // 1. Score Artists directly
    let mut artist_scores: HashMap<Uuid, i32> = HashMap::new();
    let mut ranked_artists: Vec<(i32, String, Uuid)> = Vec::new();
    for ar in artists {
        let sc = score_name_match(ar.name, ar.sort_name, q_clean);
        if sc > 0 {
            artist_scores.insert(ar.id, sc);
            ranked_artists.push((sc, ar.name.to_lowercase(), ar.id));
        }
    }
    ranked_artists.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));

    // 2. Score Albums (direct title match + secondary album-artist attribution)
    let mut album_direct_scores: HashMap<Uuid, i32> = HashMap::new();
    let mut ranked_albums: Vec<(i32, String, Uuid)> = Vec::new();
    for al in albums {
        let direct = score_name_match(al.title, None, q_clean);
        if direct > 0 {
            album_direct_scores.insert(al.id, direct);
        }
        let artist_attr = al
            .album_artist_id
            .and_then(|aid| artist_scores.get(&aid).copied())
            .map(|sc| (sc * 45) / 100)
            .unwrap_or(0);
        // Also allow matching combined "<artist> <album>" queries without beating direct artist exact matches
        let combined_attr = if let Some(ar_name) = al
            .album_artist_id
            .and_then(|aid| artist_by_id.get(&aid).map(|a| a.name))
        {
            let q_toks = search_tokens(q_clean);
            if q_toks.len() >= 2 {
                let both_label = format!("{} {}", ar_name, al.title);
                let comb = score_name_match(&both_label, None, q_clean);
                if direct > 0 && artist_attr > 0 {
                    (comb * 90) / 100
                } else {
                    0
                }
            } else {
                0
            }
        } else {
            0
        };
        let total = direct.max(artist_attr).max(combined_attr);
        if total > 0 {
            ranked_albums.push((total, al.title.to_lowercase(), al.id));
        }
    }
    ranked_albums.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));

    // 3. Score Tracks (direct title vs credited artists vs album association)
    // Track exact-title matches cap at 980 for Best Result tie-breaking so an exact Artist or Album
    // match (e.g. album title == title track) wins Best Result as expected.
    let mut track_best_scores: HashMap<Uuid, i32> = HashMap::new();
    let mut ranked_tracks: Vec<(i32, i32, i32, String, Uuid)> = Vec::new();
    for tr in tracks {
        let direct_raw = score_name_match(tr.title, None, q_clean);
        let direct_for_best = if direct_raw >= 990 { 980 } else { direct_raw };

        // Check credited artist ids AND album artist fallback
        let alb_opt = album_by_id.get(&tr.album_id);
        let mut max_artist_match = 0;
        for &aid in tr.artist_ids {
            if let Some(&sc) = artist_scores.get(&aid) {
                max_artist_match = max_artist_match.max(sc);
            }
        }
        if tr.artist_ids.is_empty() {
            if let Some(aid) = alb_opt.and_then(|al| al.album_artist_id) {
                max_artist_match =
                    max_artist_match.max(artist_scores.get(&aid).copied().unwrap_or(0));
            }
        }
        if max_artist_match == 0 {
            if let Some(feat_seg) = extract_title_featured_segment(tr.title) {
                max_artist_match = max_artist_match.max(score_name_match(feat_seg, None, q_clean));
            }
        }
        let artist_attr = (max_artist_match * 42) / 100;

        let album_direct = album_direct_scores.get(&tr.album_id).copied().unwrap_or(0);
        let album_attr = (album_direct * 44) / 100;

        // Multi-word query combining artist + track title
        let mut combined_score = 0;
        let q_toks = search_tokens(q_clean);
        if q_toks.len() >= 2 && direct_raw > 0 && max_artist_match > 0 {
            let mut joined_artists = String::new();
            for &aid in tr.artist_ids {
                if let Some(a) = artist_by_id.get(&aid) {
                    joined_artists.push_str(a.name);
                    joined_artists.push(' ');
                }
            }
            let combined_label = format!("{} {}", joined_artists, tr.title);
            let comb = score_name_match(&combined_label, None, q_clean);
            if comb >= 720 {
                combined_score = (comb * 95) / 100;
            }
        }

        let best_score = direct_for_best
            .max(artist_attr)
            .max(album_attr)
            .max(combined_score);
        if best_score > 0 {
            track_best_scores.insert(tr.id, best_score);
            ranked_tracks.push((
                best_score,
                tr.disc_number,
                tr.track_number,
                tr.title.to_lowercase(),
                tr.id,
            ));
        }
    }

    // 4. Select entity-aware Best Result: compare best Artist, Album (direct), and Track.
    let top_artist = ranked_artists.first().map(|x| (x.0, x.2));
    let top_album_direct = albums
        .iter()
        .filter_map(|al| {
            album_direct_scores
                .get(&al.id)
                .map(|&sc| (sc, al.title.to_lowercase(), al.id))
        })
        .max_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)).then(b.2.cmp(&a.2)))
        .map(|x| (x.0, x.2));
    let top_track = ranked_tracks
        .iter()
        .map(|x| (x.0, x.3.clone(), x.4))
        .max_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)).then(b.2.cmp(&a.2)))
        .map(|x| (x.0, x.2));

    let best = pick_best_entity(top_artist, top_album_direct, top_track);

    // 5. Refine list ordering based on Best Result entity type so sections feel cohesive:
    // - If Best Result is Album -> place all tracks from that album first in (disc, track) order!
    // - If Best Result is Artist -> place artist's owned albums & credited tracks cleanly up front.
    if let Some(BestMatchRef::Album(best_alb_id)) = best {
        let mut seen = HashSet::new();
        for tr in &ranked_tracks {
            seen.insert(tr.4);
        }
        // Guarantee all tracks belonging to the Best Album appear cleanly
        for tr in tracks {
            if tr.album_id == best_alb_id && seen.insert(tr.id) {
                ranked_tracks.push((
                    450,
                    tr.disc_number,
                    tr.track_number,
                    tr.title.to_lowercase(),
                    tr.id,
                ));
            }
        }
        ranked_tracks.sort_by(|a, b| {
            let a_in_best = tracks
                .iter()
                .find(|t| t.id == a.4)
                .is_some_and(|t| t.album_id == best_alb_id);
            let b_in_best = tracks
                .iter()
                .find(|t| t.id == b.4)
                .is_some_and(|t| t.album_id == best_alb_id);
            b_in_best
                .cmp(&a_in_best)
                .then(if a_in_best && b_in_best {
                    a.1.cmp(&b.1).then(a.2.cmp(&b.2))
                } else {
                    std::cmp::Ordering::Equal
                })
                .then(b.0.cmp(&a.0))
                .then(a.3.cmp(&b.3))
                .then(a.4.cmp(&b.4))
        });
    } else if let Some(BestMatchRef::Artist(best_art_id)) = best {
        // Ensure owned albums & tracks by Best Artist sit at the top of their sections
        ranked_tracks.sort_by(|a, b| {
            let a_t = tracks.iter().find(|t| t.id == a.4);
            let b_t = tracks.iter().find(|t| t.id == b.4);
            let a_direct_match = a_t.is_some_and(|t| t.artist_ids.contains(&best_art_id));
            let b_direct_match = b_t.is_some_and(|t| t.artist_ids.contains(&best_art_id));
            b.0.cmp(&a.0)
                .then(b_direct_match.cmp(&a_direct_match))
                .then(a.3.cmp(&b.3))
                .then(a.4.cmp(&b.4))
        });
        ranked_albums.sort_by(|a, b| {
            let a_owned = album_by_id
                .get(&a.2)
                .is_some_and(|al| al.album_artist_id == Some(best_art_id));
            let b_owned = album_by_id
                .get(&b.2)
                .is_some_and(|al| al.album_artist_id == Some(best_art_id));
            b_owned
                .cmp(&a_owned)
                .then(b.0.cmp(&a.0))
                .then(a.1.cmp(&b.1))
                .then(a.2.cmp(&b.2))
        });
    } else {
        ranked_tracks.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then(a.3.cmp(&b.3))
                .then(a.1.cmp(&b.1))
                .then(a.2.cmp(&b.2))
                .then(a.4.cmp(&b.4))
        });
    }

    RankedSearchIds {
        best,
        artist_ids: ranked_artists.into_iter().map(|x| x.2).collect(),
        album_ids: ranked_albums.into_iter().map(|x| x.2).collect(),
        track_ids: ranked_tracks.into_iter().map(|x| x.4).collect(),
    }
}

fn pick_best_entity(
    top_artist: Option<(i32, Uuid)>,
    top_album: Option<(i32, Uuid)>,
    top_track: Option<(i32, Uuid)>,
) -> Option<BestMatchRef> {
    // Priority on equal scores: Artist >= Album > Track (e.g. exact artist name beats prefix/identical track)
    let mut best_score = 0;
    let mut best: Option<BestMatchRef> = None;

    if let Some((sc, id)) = top_artist {
        if sc > best_score {
            best_score = sc;
            best = Some(BestMatchRef::Artist(id));
        }
    }
    if let Some((sc, id)) = top_album {
        if sc > best_score {
            best_score = sc;
            best = Some(BestMatchRef::Album(id));
        }
    }
    if let Some((sc, id)) = top_track {
        if sc > best_score {
            best = Some(BestMatchRef::Track(id));
        }
    }
    best
}
