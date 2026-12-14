use crate::metadata::extractor::Metadata;
use std::path::Path;

/// Normalize display text: strip invisible/control chars, compose common NFD sequences
/// into canonical Unicode NFC, and collapse repeated whitespace while preserving casing.
pub fn normalize_display_text(input: &str) -> String {
    let nfc = compose_nfc_fast(input);
    let mut out = String::with_capacity(nfc.len());
    let mut first_word = true;
    for word in nfc.split_whitespace() {
        let cleaned: String = word
            .chars()
            .filter(|&c| {
                !c.is_control()
                    && !matches!(
                        c,
                        '\u{FEFF}' | '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{2060}'
                    )
            })
            .collect();
        if cleaned.is_empty() {
            continue;
        }
        if !first_word {
            out.push(' ');
        }
        out.push_str(&cleaned);
        first_word = false;
    }
    out
}

/// Case-insensitive canonical lookup key aligned with `normalize_display_text`.
pub fn normalize_lookup_key(input: &str) -> String {
    normalize_display_text(input).to_lowercase()
}

/// Normalize a filesystem path for hash-map deduplication (case-folded on Windows, `/` separators).
pub fn normalize_path_key(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let composed = compose_nfc_fast(&raw);
    #[cfg(windows)]
    {
        composed.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        composed
    }
}

fn compose_nfc_fast(input: &str) -> String {
    if input.is_ascii() {
        return input.to_string();
    }
    let chars: Vec<char> = input.chars().collect();
    let mut out = Vec::with_capacity(chars.len());
    for &ch in &chars {
        if let Some(&prev) = out.last() {
            if let Some(composed) = compose_pair(prev, ch) {
                *out.last_mut().unwrap() = composed;
                continue;
            }
        }
        out.push(ch);
    }
    out.into_iter().collect()
}

fn compose_pair(base: char, mark: char) -> Option<char> {
    // Hangul L + V and LV + T algorithmic canonical composition (UAX #15)
    const S_BASE: u32 = 0xAC00;
    const L_BASE: u32 = 0x1100;
    const V_BASE: u32 = 0x1161;
    const T_BASE: u32 = 0x11A7;
    const L_COUNT: u32 = 19;
    const V_COUNT: u32 = 21;
    const T_COUNT: u32 = 28;
    const N_COUNT: u32 = V_COUNT * T_COUNT;
    const S_COUNT: u32 = L_COUNT * N_COUNT;

    let b = base as u32;
    let m = mark as u32;
    if (L_BASE..L_BASE + L_COUNT).contains(&b) && (V_BASE..V_BASE + V_COUNT).contains(&m) {
        let l = b - L_BASE;
        let v = m - V_BASE;
        return char::from_u32(S_BASE + (l * V_COUNT + v) * T_COUNT);
    }
    if (S_BASE..S_BASE + S_COUNT).contains(&b)
        && (b - S_BASE) % T_COUNT == 0
        && (T_BASE + 1..T_BASE + T_COUNT).contains(&m)
    {
        let t = m - T_BASE;
        return char::from_u32(b + t);
    }

    // Japanese Kana dakuten (\u{3099}) / handakuten (\u{309A})
    if mark == '\u{3099}' {
        return compose_kana_dakuten(base);
    }
    if mark == '\u{309A}' {
        return compose_kana_handakuten(base);
    }

    // Common Cyrillic & Latin combining marks (macOS HFS+ / NFD compatibility)
    match (base, mark) {
        ('И', '\u{0306}') => Some('Й'),
        ('и', '\u{0306}') => Some('й'),
        ('Е', '\u{0308}') => Some('Ё'),
        ('е', '\u{0308}') => Some('ё'),
        ('І', '\u{0308}') => Some('Ї'),
        ('і', '\u{0308}') => Some('ї'),
        ('К', '\u{0306}') => Some('Қ'),
        ('А', '\u{0300}') => Some('А'),
        ('A', '\u{0300}') => Some('À'),
        ('A', '\u{0301}') => Some('Á'),
        ('A', '\u{0302}') => Some('Â'),
        ('A', '\u{0303}') => Some('Ã'),
        ('A', '\u{0308}') => Some('Ä'),
        ('A', '\u{030A}') => Some('Å'),
        ('C', '\u{0327}') => Some('Ç'),
        ('C', '\u{0301}') => Some('Ć'),
        ('C', '\u{030C}') => Some('Č'),
        ('E', '\u{0300}') => Some('È'),
        ('E', '\u{0301}') => Some('É'),
        ('E', '\u{0302}') => Some('Ê'),
        ('E', '\u{0308}') => Some('Ë'),
        ('I', '\u{0300}') => Some('Ì'),
        ('I', '\u{0301}') => Some('Í'),
        ('I', '\u{0302}') => Some('Î'),
        ('I', '\u{0308}') => Some('Ï'),
        ('N', '\u{0303}') => Some('Ñ'),
        ('O', '\u{0300}') => Some('Ò'),
        ('O', '\u{0301}') => Some('Ó'),
        ('O', '\u{0302}') => Some('Ô'),
        ('O', '\u{0303}') => Some('Õ'),
        ('O', '\u{0308}') => Some('Ö'),
        ('S', '\u{030C}') => Some('Š'),
        ('U', '\u{0300}') => Some('Ù'),
        ('U', '\u{0301}') => Some('Ú'),
        ('U', '\u{0302}') => Some('Û'),
        ('U', '\u{0308}') => Some('Ü'),
        ('Y', '\u{0301}') => Some('Ý'),
        ('Z', '\u{030C}') => Some('Ž'),
        ('a', '\u{0300}') => Some('à'),
        ('a', '\u{0301}') => Some('á'),
        ('a', '\u{0302}') => Some('â'),
        ('a', '\u{0303}') => Some('ã'),
        ('a', '\u{0308}') => Some('ä'),
        ('a', '\u{030A}') => Some('å'),
        ('c', '\u{0327}') => Some('ç'),
        ('c', '\u{0301}') => Some('ć'),
        ('c', '\u{030C}') => Some('č'),
        ('e', '\u{0300}') => Some('è'),
        ('e', '\u{0301}') => Some('é'),
        ('e', '\u{0302}') => Some('ê'),
        ('e', '\u{0308}') => Some('ë'),
        ('i', '\u{0300}') => Some('ì'),
        ('i', '\u{0301}') => Some('í'),
        ('i', '\u{0302}') => Some('î'),
        ('i', '\u{0308}') => Some('ï'),
        ('n', '\u{0303}') => Some('ñ'),
        ('o', '\u{0300}') => Some('ò'),
        ('o', '\u{0301}') => Some('ó'),
        ('o', '\u{0302}') => Some('ô'),
        ('o', '\u{0303}') => Some('õ'),
        ('o', '\u{0308}') => Some('ö'),
        ('s', '\u{030C}') => Some('š'),
        ('u', '\u{0300}') => Some('ù'),
        ('u', '\u{0301}') => Some('ú'),
        ('u', '\u{0302}') => Some('û'),
        ('u', '\u{0308}') => Some('ü'),
        ('y', '\u{0301}') => Some('ý'),
        ('y', '\u{0308}') => Some('ÿ'),
        ('z', '\u{030C}') => Some('ž'),
        _ => None,
    }
}

fn compose_kana_dakuten(ch: char) -> Option<char> {
    let c = ch as u32;
    let mapped = match c {
        // Hiragana か..ち (skip し/す etc: pairs are step 2 in Unicode block)
        0x304B | 0x304D | 0x304F | 0x3051 | 0x3053 | // か..こ
        0x3055 | 0x3057 | 0x3059 | 0x305B | 0x305D | // さ..そ
        0x305F | 0x3061 | 0x3064 | 0x3066 | 0x3068 | // た,ち,つ,て,と
        0x306F | 0x3072 | 0x3075 | 0x3078 | 0x307B | // は..ほ
        0x30AB | 0x30AD | 0x30AF | 0x30B1 | 0x30B3 | // カ..コ
        0x30B5 | 0x30B7 | 0x30B9 | 0x30BB | 0x30BD | // サ..ソ
        0x30BF | 0x30C1 | 0x30C4 | 0x30C6 | 0x30C8 | // タ,チ,ツ,テ,ト
        0x30CF | 0x30D2 | 0x30D5 | 0x30D8 | 0x30DB   // ハ..ホ
            => c + 1,
        0x3046 => 0x3094, // う -> ゔ
        0x30A6 => 0x30F4, // ウ -> ヴ
        _ => return None,
    };
    char::from_u32(mapped)
}

fn compose_kana_handakuten(ch: char) -> Option<char> {
    let c = ch as u32;
    match c {
        0x306F | 0x3072 | 0x3075 | 0x3078 | 0x307B // は..ほ
        | 0x30CF | 0x30D2 | 0x30D5 | 0x30D8 | 0x30DB // ハ..ホ
            => char::from_u32(c + 2),
        _ => None,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FilenameParsed {
    pub title: String,
    pub track_number: Option<i32>,
    pub disc_number: Option<i32>,
}

/// Extract optional disc/track number and clean title from an audio file stem.
/// Handles `"01 - Title"`, `"01. Title"`, `"3.Hey God"`, `"1 - 18. Ibara"`, `"08 Obey The Call"`,
/// while preserving numeric titles like `"1984"` or `"21 Guns"`.
pub fn parse_filename_metadata(stem: &str) -> FilenameParsed {
    let cleaned = normalize_display_text(stem);
    if cleaned.is_empty() {
        return FilenameParsed {
            title: "Untitled".to_string(),
            track_number: None,
            disc_number: None,
        };
    }

    // 1. "<disc> - <track>. <title>" or "<disc>-<track> <title>" (e.g. "1 - 18. Ibara", "2 - 10. DIGNITY")
    if let Some((disc, rest)) = split_leading_digits(&cleaned, 2) {
        let rest_trim = rest.trim_start();
        if let Some(after_dash) = rest_trim
            .strip_prefix('-')
            .or_else(|| rest_trim.strip_prefix('–'))
        {
            let after_dash = after_dash.trim_start();
            if let Some((track, rest2)) = split_leading_digits(after_dash, 3) {
                if let Some(title) = strip_track_separator(rest2) {
                    if !title.is_empty() {
                        return FilenameParsed {
                            title,
                            track_number: Some(track),
                            disc_number: Some(disc),
                        };
                    }
                }
            }
        }
    }

    // 2. "<track>. <title>" / "<track> - <title>" / "<track>.<title>" (1..3 digits <= 299)
    if let Some((track, rest)) = split_leading_digits(&cleaned, 3) {
        if (1..=299).contains(&track) {
            if let Some(title) = strip_explicit_delimiter(rest) {
                if !title.is_empty() {
                    return FilenameParsed {
                        title,
                        track_number: Some(track),
                        disc_number: None,
                    };
                }
            }
            // 3. Leading-zero space prefix like "08 Obey The Call" or "01 Track Name"
            let raw_num_prefix_len = cleaned.len() - rest.len();
            if raw_num_prefix_len >= 2 && cleaned.starts_with('0') {
                if let Some(after_sp) = rest.strip_prefix(' ').or_else(|| rest.strip_prefix('_')) {
                    let t = normalize_display_text(after_sp);
                    if !t.is_empty() {
                        return FilenameParsed {
                            title: t,
                            track_number: Some(track),
                            disc_number: None,
                        };
                    }
                }
            }
        }
    }

    FilenameParsed {
        title: cleaned,
        track_number: None,
        disc_number: None,
    }
}

fn split_leading_digits(s: &str, max_digits: usize) -> Option<(i32, &str)> {
    let mut byte_end = 0usize;
    let mut digits = 0usize;
    for (idx, ch) in s.char_indices() {
        if ch.is_ascii_digit() {
            digits += 1;
            if digits > max_digits {
                return None;
            }
            byte_end = idx + ch.len_utf8();
        } else {
            break;
        }
    }
    if digits == 0 {
        return None;
    }
    let val = s[..byte_end].parse::<i32>().ok()?;
    Some((val, &s[byte_end..]))
}

fn strip_explicit_delimiter(rest: &str) -> Option<String> {
    let r = rest.trim_start();
    if let Some(after) = r.strip_prefix('.') {
        // Avoid stripping decimal numbers like "3.14 Something" unless followed by space or letter
        let a = after.trim_start();
        if !a.is_empty() && !(after == a && a.chars().next().is_some_and(|c| c.is_ascii_digit())) {
            return Some(normalize_display_text(a));
        }
        return None;
    }
    if let Some(after) = r.strip_prefix('-').or_else(|| r.strip_prefix('–')) {
        // Require either leading space before '-' or space after '-' to avoid hyphenated words
        if rest.starts_with(char::is_whitespace) || after.starts_with(char::is_whitespace) {
            return Some(normalize_display_text(after));
        }
    }
    if let Some(after) = r.strip_prefix(')') {
        return Some(normalize_display_text(after));
    }
    if let Some(after) = rest.strip_prefix('_') {
        if !after.is_empty() {
            return Some(normalize_display_text(&after.replace('_', " ")));
        }
    }
    None
}

fn strip_track_separator(rest: &str) -> Option<String> {
    if let Some(s) = strip_explicit_delimiter(rest) {
        return Some(s);
    }
    if let Some(after) = rest.strip_prefix(' ') {
        let t = normalize_display_text(after);
        if !t.is_empty() {
            return Some(t);
        }
    }
    None
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderHints {
    pub artist: Option<String>,
    pub album: Option<String>,
    pub disc_number: Option<i32>,
    pub release_date: Option<String>,
    pub year: Option<i32>,
}

/// Infer artist, album, release year/date, and disc number from relative folder hierarchy
/// between `music_root` and `file_path`.
pub fn infer_metadata_from_path(music_root: &Path, file_path: &Path) -> FolderHints {
    let Ok(rel) = file_path.strip_prefix(music_root) else {
        return FolderHints::default();
    };
    let mut dirs: Vec<String> = rel
        .parent()
        .map(|p| {
            p.components()
                .filter_map(|c| match c {
                    std::path::Component::Normal(s) => {
                        let clean = normalize_display_text(&s.to_string_lossy());
                        if clean.is_empty() {
                            None
                        } else {
                            Some(clean)
                        }
                    }
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();

    if dirs.is_empty() {
        return FolderHints::default();
    }

    let mut hints = FolderHints::default();

    // Check innermost directory for disc indicator ("Disc 1", "CD 2", "CD1", "Disk 02")
    if let Some(last) = dirs.last() {
        if let Some(disc) = parse_disc_folder(last) {
            hints.disc_number = Some(disc);
            dirs.pop();
        }
    }

    // Strip leading generic library container folders ("Uploads", "Music", "Collection", etc.)
    let mut start = 0usize;
    while start < dirs.len() && is_root_container_folder(&dirs[start]) {
        start += 1;
    }
    let meaningful: Vec<String> = dirs[start..]
        .iter()
        .filter(|d| !is_category_folder(d))
        .cloned()
        .collect();

    if meaningful.is_empty() {
        return hints;
    }

    let album_raw = meaningful.last().unwrap().clone();
    let (clean_album, date_opt, year_opt) = parse_album_folder(&album_raw);
    if !clean_album.is_empty() {
        hints.album = Some(clean_album);
    }
    hints.release_date = date_opt;
    hints.year = year_opt;

    if meaningful.len() >= 2 {
        let candidate_artist = meaningful[meaningful.len() - 2].clone();
        if !candidate_artist.is_empty() {
            hints.artist = Some(candidate_artist);
        }
    } else if let Some(ref album_text) = hints.album {
        // Support single-level "<Artist> - <Album>" folder naming when no parent Artist folder exists
        if let Some((art, alb)) = album_raw.split_once(" - ") {
            let art_c = normalize_display_text(art);
            let (alb_c, d2, y2) = parse_album_folder(alb);
            if !art_c.is_empty() && !alb_c.is_empty() && !looks_like_year(&art_c) {
                hints.artist = Some(art_c);
                hints.album = Some(alb_c);
                if hints.release_date.is_none() {
                    hints.release_date = d2;
                }
                if hints.year.is_none() {
                    hints.year = y2;
                }
            } else {
                let _ = album_text;
            }
        }
    }

    hints
}

fn looks_like_year(s: &str) -> bool {
    let t = s.trim();
    t.len() == 4 && t.chars().all(|c| c.is_ascii_digit())
}

fn parse_disc_folder(name: &str) -> Option<i32> {
    let low = name.trim().to_ascii_lowercase();
    for prefix in ["disc ", "disk ", "cd ", "disc", "disk", "cd"] {
        if let Some(rest) = low.strip_prefix(prefix) {
            let n = rest.trim().parse::<i32>().ok()?;
            if (1..=99).contains(&n) {
                return Some(n);
            }
        }
    }
    None
}

fn is_root_container_folder(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "uploads"
            | "music"
            | "library"
            | "collection"
            | "collections"
            | "audio"
            | "incoming"
            | "downloads"
            | "archive"
            | "archives"
            | "rips"
            | "rip"
            | "test"
    )
}

fn is_category_folder(name: &str) -> bool {
    let low = name.trim().to_ascii_lowercase();
    let stripped = low
        .split_once('.')
        .and_then(|(num, rest)| {
            if !num.is_empty() && num.chars().all(|c| c.is_ascii_digit()) {
                Some(rest.trim())
            } else {
                None
            }
        })
        .unwrap_or(low.as_str());

    matches!(
        stripped,
        "albums"
            | "album"
            | "singles"
            | "single"
            | "eps"
            | "ep"
            | "live"
            | "compilations"
            | "compilation"
            | "collaborations"
            | "collaboration"
            | "soundtracks"
            | "soundtrack"
            | "lossless"
            | "flac"
            | "mp3"
            | "wav"
            | "hi-res"
            | "hires"
            | "discography"
            | "bootlegs"
            | "demos"
            | "various"
    )
}

/// Extract leading `[2024.07.10] Album`, `[2024] Album`, `(2024) Album`, or `1985 - Album` year/date markers.
fn parse_album_folder(raw: &str) -> (String, Option<String>, Option<i32>) {
    let s = normalize_display_text(raw);
    let mut release_date: Option<String> = None;
    let mut year: Option<i32> = None;
    let mut title = s.as_str();

    // Prefix bracketed date: [2024.07.10] or [2024-07-10] or [2024]
    if let Some(after_open) = title.strip_prefix('[').or_else(|| title.strip_prefix('(')) {
        let close_char = if title.starts_with('[') { ']' } else { ')' };
        if let Some((inner, rest)) = after_open.split_once(close_char) {
            if let Some((y, rd)) = parse_date_token(inner) {
                let rem = normalize_display_text(rest);
                if !rem.is_empty() {
                    year = Some(y);
                    release_date = Some(rd);
                    let clean_rem = strip_leading_dash(&rem);
                    return (clean_rem, release_date, year);
                }
            }
        }
    }

    // Prefix "1985 - Album"
    if title.len() >= 7 && title[..4].chars().all(|c| c.is_ascii_digit()) {
        if let Ok(y) = title[..4].parse::<i32>() {
            if (1900..=2100).contains(&y) {
                let after = title[4..].trim_start();
                if let Some(rem) = after.strip_prefix('-').or_else(|| after.strip_prefix('–')) {
                    let rem = normalize_display_text(rem);
                    if !rem.is_empty() {
                        return (rem, Some(y.to_string()), Some(y));
                    }
                }
            }
        }
    }

    // Trailing year tag like "Album (2024)" — keep title normalized cleanly without dropping album qualifiers
    title = title.trim();
    (title.to_string(), release_date, year)
}

fn strip_leading_dash(s: &str) -> String {
    let t = s
        .trim_start()
        .strip_prefix('-')
        .or_else(|| s.trim_start().strip_prefix('–'))
        .unwrap_or(s);
    normalize_display_text(t)
}

fn parse_date_token(token: &str) -> Option<(i32, String)> {
    let clean = token.trim();
    if clean.len() == 4 && clean.chars().all(|c| c.is_ascii_digit()) {
        let y = clean.parse::<i32>().ok()?;
        if (1900..=2100).contains(&y) {
            return Some((y, y.to_string()));
        }
    }
    let normalized = clean.replace(['.', '/'], "-");
    let parts: Vec<&str> = normalized.split('-').collect();
    if parts.len() >= 2
        && parts[0].len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    {
        let y = parts[0].parse::<i32>().ok()?;
        if (1900..=2100).contains(&y) {
            return Some((y, normalized));
        }
    }
    None
}

#[derive(Debug, Clone)]
pub struct ResolvedTrackMetadata {
    pub title: String,
    pub track_number: i32,
    pub disc_number: i32,
    pub album_title: String,
    pub album_artist: String,
    pub credited_artists: Vec<String>,
    pub genre: Option<String>,
    pub release_date: Option<String>,
    pub year: Option<i32>,
}

/// Parse delimited multi-artist fields (`feat.`, `ft.`, `&`, `/`, `,`, `;`, `vs.`, `x`) cleanly.
pub fn split_artists(s: &str) -> Vec<String> {
    let normalized = normalize_display_text(s);
    let spaced = normalized
        .replace(" feat. ", "\0")
        .replace(" Feat. ", "\0")
        .replace(" FEAT. ", "\0")
        .replace(" ft. ", "\0")
        .replace(" Ft. ", "\0")
        .replace(" featuring ", "\0")
        .replace(" & ", "\0")
        .replace(" / ", "\0")
        .replace(" ; ", "\0")
        .replace(';', "\0")
        .replace(", ", "\0");

    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for part in spaced.split('\0') {
        let clean = normalize_display_text(part);
        if clean.is_empty() {
            continue;
        }
        let key = clean.to_lowercase();
        if seen.insert(key) {
            out.push(clean);
        }
    }
    out
}

pub fn dedupe_artist_names(names: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for raw in names {
        let trimmed = normalize_display_text(&raw);
        if trimmed.is_empty() {
            continue;
        }
        let key = trimmed.to_lowercase();
        if seen.insert(key) {
            out.push(trimmed);
        }
    }
    out
}

pub fn parse_year_opt(release_date: Option<&str>) -> Option<i32> {
    release_date.and_then(|d| d.trim().get(..4).and_then(|y| y.parse::<i32>().ok()))
}

/// Resolve canonical track metadata using priority:
/// 1. Explicit overrides (uploads) -> 2. Embedded tags -> 3. Directory hierarchy -> 4. Filename fallback.
pub fn resolve_track_metadata(
    meta: &Metadata,
    music_root: &Path,
    file_path: &Path,
    artist_override: Option<&str>,
    album_override: Option<&str>,
) -> ResolvedTrackMetadata {
    let folder = infer_metadata_from_path(music_root, file_path);
    let stem = file_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "Untitled".to_string());
    let file_parsed = parse_filename_metadata(&stem);

    let title = meta
        .title
        .as_deref()
        .map(normalize_display_text)
        .filter(|s| !s.is_empty())
        .unwrap_or(file_parsed.title);

    let track_number = meta
        .track_number
        .filter(|&n| n > 0)
        .or(file_parsed.track_number)
        .unwrap_or(0);

    let disc_number = meta
        .disc_number
        .filter(|&n| n > 0)
        .or(file_parsed.disc_number)
        .or(folder.disc_number)
        .unwrap_or(0);

    let tag_credited = meta
        .artist
        .as_deref()
        .map(split_artists)
        .unwrap_or_default();

    let resolved_album_artist = artist_override
        .map(normalize_display_text)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            meta.album_artist
                .as_deref()
                .map(normalize_display_text)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| tag_credited.first().cloned())
        .or_else(|| folder.artist.clone())
        .unwrap_or_else(|| "Unknown Artist".to_string());

    let credited_artists = if !tag_credited.is_empty() {
        tag_credited
    } else if let Some(over) = artist_override.map(split_artists).filter(|v| !v.is_empty()) {
        over
    } else {
        vec![resolved_album_artist.clone()]
    };

    let album_title = album_override
        .map(normalize_display_text)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            meta.album
                .as_deref()
                .map(normalize_display_text)
                .filter(|s| !s.is_empty())
        })
        .or(folder.album)
        .unwrap_or_else(|| "Unknown Album".to_string());

    let genre = meta
        .genre
        .as_deref()
        .map(normalize_display_text)
        .filter(|s| !s.is_empty());

    let release_date = meta
        .release_date
        .as_deref()
        .map(normalize_display_text)
        .filter(|s| !s.is_empty())
        .or(folder.release_date);

    let year = parse_year_opt(release_date.as_deref()).or(folder.year);

    ResolvedTrackMetadata {
        title,
        track_number,
        disc_number,
        album_title,
        album_artist: resolved_album_artist,
        credited_artists: dedupe_artist_names(credited_artists),
        genre,
        release_date,
        year,
    }
}
