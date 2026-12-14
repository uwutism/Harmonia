use lofty::config::ParseOptions;
use lofty::picture::PictureType;
use lofty::prelude::*;
use lofty::probe::Probe;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Debug, Clone, Copy)]
pub struct ProbeOptions {
    pub read_artwork: bool,
}

impl Default for ProbeOptions {
    fn default() -> Self {
        Self { read_artwork: true }
    }
}

#[derive(Debug, Clone)]
pub struct Artwork {
    pub data: Vec<u8>,
    pub mime_type: String,
}

#[derive(Debug, Clone, Default)]
pub struct Metadata {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub track_number: Option<i32>,
    pub disc_number: Option<i32>,
    pub release_date: Option<String>,
    pub genre: Option<String>,
    pub duration_ms: i64,
    pub bitrate: Option<i32>,
    pub sample_rate: Option<i32>,
    pub channels: Option<i32>,
    pub artwork: Option<Artwork>,
}

fn clean_opt_text(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

#[derive(Debug, Clone, Copy)]
struct Mp3ProbeSummary {
    duration_ms: i64,
    avg_bitrate_kbps: i32,
    sample_rate: i32,
    channels: i32,
    has_vbr_header: bool,
    is_variable_bitrate: bool,
}

fn mpeg_bitrate_kbps(version_id: u8, layer_code: u8, idx: usize) -> Option<u32> {
    if idx == 0 || idx >= 15 {
        return None;
    }
    const V1_L1: [u32; 15] = [
        0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448,
    ];
    const V1_L2: [u32; 15] = [
        0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384,
    ];
    const V1_L3: [u32; 15] = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
    ];
    const V2_L1: [u32; 15] = [
        0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256,
    ];
    const V2_L23: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];

    let val = match (version_id, layer_code) {
        (3, 3) => V1_L1[idx],
        (3, 2) => V1_L2[idx],
        (3, 1) => V1_L3[idx],
        (0 | 2, 3) => V2_L1[idx],
        (0 | 2, 1 | 2) => V2_L23[idx],
        _ => return None,
    };
    Some(val)
}

fn mpeg_sample_rate(version_id: u8, sr_idx: usize) -> Option<u32> {
    const V1: [u32; 3] = [44100, 48000, 32000];
    const V2: [u32; 3] = [22050, 24000, 16000];
    const V25: [u32; 3] = [11025, 12000, 8000];
    if sr_idx >= 3 {
        return None;
    }
    match version_id {
        3 => Some(V1[sr_idx]),
        2 => Some(V2[sr_idx]),
        0 => Some(V25[sr_idx]),
        _ => None,
    }
}

fn mpeg_frame_info(header: &[u8]) -> Option<(usize, u32, u32, u32, i32)> {
    if header.len() < 4 || header[0] != 0xFF || (header[1] & 0xE0) != 0xE0 {
        return None;
    }
    let version_id = (header[1] >> 3) & 0x03;
    let layer_code = (header[1] >> 1) & 0x03;
    if version_id == 1 || layer_code == 0 {
        return None;
    }
    let br_idx = ((header[2] >> 4) & 0x0F) as usize;
    let sr_idx = ((header[2] >> 2) & 0x03) as usize;
    let padding = ((header[2] >> 1) & 0x01) as usize;
    let channels = if ((header[3] >> 6) & 0x03) == 3 { 1 } else { 2 };

    let bitrate_kbps = mpeg_bitrate_kbps(version_id, layer_code, br_idx)?;
    let sample_rate = mpeg_sample_rate(version_id, sr_idx)?;
    let samples_per_frame = match (version_id, layer_code) {
        (_, 3) => 384,
        (_, 2) => 1152,
        (3, 1) => 1152,
        (0 | 2, 1) => 576,
        _ => return None,
    };
    let frame_len = match layer_code {
        3 => (12 * bitrate_kbps as usize * 1000 / sample_rate as usize + padding) * 4,
        2 => 144 * bitrate_kbps as usize * 1000 / sample_rate as usize + padding,
        1 => {
            let coef = if version_id == 3 { 144 } else { 72 };
            coef * bitrate_kbps as usize * 1000 / sample_rate as usize + padding
        }
        _ => return None,
    };
    if frame_len < 4 {
        return None;
    }
    Some((
        frame_len,
        bitrate_kbps,
        sample_rate,
        samples_per_frame,
        channels,
    ))
}

fn contains_vbr_tag(frame: &[u8]) -> bool {
    frame
        .windows(4)
        .any(|w| w == b"Xing" || w == b"Info" || w == b"VBRI")
}

/// Skip ID3v2 header if present and inspect the first chunk of MPEG frames to check whether
/// an Xing/Info/VBRI header exists without reading the full file into memory.
fn mp3_header_and_probe(path: &Path, existing_duration_ms: i64) -> Option<Mp3ProbeSummary> {
    let f = std::fs::File::open(path).ok()?;
    let file_len = f.metadata().ok()?.len();
    if file_len < 4 {
        return None;
    }

    let mut reader = BufReader::with_capacity(64 * 1024, f);
    let mut head = [0u8; 10];
    let mut audio_start = 0u64;
    if reader.read_exact(&mut head).is_ok() && &head[..3] == b"ID3" {
        let tag_size = (((head[6] & 0x7F) as u64) << 21)
            | (((head[7] & 0x7F) as u64) << 14)
            | (((head[8] & 0x7F) as u64) << 7)
            | ((head[9] & 0x7F) as u64);
        let footer = if (head[5] & 0x10) != 0 { 10 } else { 0 };
        audio_start = (10 + tag_size + footer).min(file_len);
    }

    let audio_end = file_len;
    if audio_end.saturating_sub(audio_start) < 4 {
        return None;
    }

    reader.seek(SeekFrom::Start(audio_start)).ok()?;

    // Fast pre-check on first 16 KB: detect Xing / Info / VBRI header before deciding whether a full frame walk is needed
    let mut peek_buf = vec![0u8; 16 * 1024];
    let peek_n = reader.read(&mut peek_buf).ok()?;
    peek_buf.truncate(peek_n);

    if existing_duration_ms > 0 {
        let mut ppos = 0usize;
        while ppos + 4 <= peek_buf.len() {
            if let Some((flen, _br, _sr, _spf, _ch)) = mpeg_frame_info(&peek_buf[ppos..]) {
                if ppos + flen <= peek_buf.len() && contains_vbr_tag(&peek_buf[ppos..ppos + flen]) {
                    // Lofty already parsed an Xing/Info/VBRI duration cleanly; avoid reading rest of file.
                    return None;
                }
                if contains_vbr_tag(&peek_buf[..peek_buf.len().min(ppos + flen + 64)]) {
                    return None;
                }
                break;
            }
            ppos += 1;
        }
    }

    // Stream MPEG frames in bounded 64 KB chunks (never loading full MP3 via read_to_end)
    reader.seek(SeekFrom::Start(audio_start)).ok()?;
    let mut buf: Vec<u8> = Vec::with_capacity(64 * 1024 + 4096);
    let mut chunk = [0u8; 64 * 1024];
    let mut eof = false;

    let mut first_sr = 0u32;
    let mut first_ch = 2i32;
    let mut first_br = 0u32;
    let mut is_vbr = false;
    let mut has_vbr_header = false;
    let mut total_secs_f64 = 0.0f64;
    let mut total_audio_bytes = 0u64;
    let mut valid_frames = 0u64;
    let mut cursor = 0usize;

    loop {
        if !eof && buf.len().saturating_sub(cursor) < 4096 {
            if cursor > 0 {
                buf.copy_within(cursor.., 0);
                buf.truncate(buf.len() - cursor);
                cursor = 0;
            }
            let n = reader.read(&mut chunk).ok()?;
            if n == 0 {
                eof = true;
            } else {
                buf.extend_from_slice(&chunk[..n]);
            }
        }

        let avail = buf.len().saturating_sub(cursor);
        if avail < 4 {
            break;
        }
        // Ignore trailing ID3v1 "TAG..." at very end if EOF reached
        let effective_end =
            if eof && avail >= 128 && &buf[buf.len() - 128..buf.len() - 125] == b"TAG" {
                buf.len() - 128
            } else {
                buf.len()
            };
        if cursor + 4 > effective_end {
            break;
        }

        if let Some((flen, br, sr, spf, ch)) = mpeg_frame_info(&buf[cursor..effective_end]) {
            if cursor + flen <= effective_end {
                let next_ok = cursor + flen + 4 > effective_end
                    || mpeg_frame_info(&buf[cursor + flen..effective_end]).is_some();
                if valid_frames > 0 || next_ok {
                    if valid_frames == 0 {
                        first_sr = sr;
                        first_ch = ch;
                        first_br = br;
                        if contains_vbr_tag(&buf[cursor..cursor + flen]) {
                            has_vbr_header = true;
                            cursor += flen;
                            continue;
                        }
                    } else if br != first_br {
                        is_vbr = true;
                    }
                    valid_frames += 1;
                    total_audio_bytes += flen as u64;
                    total_secs_f64 += f64::from(spf) / f64::from(sr);
                    cursor += flen;
                    continue;
                }
            } else if !eof {
                // Need more bytes from file for complete frame
                if cursor > 0 {
                    buf.copy_within(cursor.., 0);
                    buf.truncate(buf.len() - cursor);
                    cursor = 0;
                }
                let n = reader.read(&mut chunk).ok()?;
                if n == 0 {
                    eof = true;
                } else {
                    buf.extend_from_slice(&chunk[..n]);
                }
                continue;
            }
        }
        cursor += 1;
    }

    if valid_frames == 0 || total_secs_f64 <= 0.0 {
        return None;
    }
    let duration_ms = (total_secs_f64 * 1000.0).round() as i64;
    let avg_bitrate_kbps =
        ((total_audio_bytes as f64 * 8.0) / (total_secs_f64 * 1000.0)).round() as i32;
    Some(Mp3ProbeSummary {
        duration_ms,
        avg_bitrate_kbps: avg_bitrate_kbps.max(first_br as i32),
        sample_rate: first_sr as i32,
        channels: first_ch,
        has_vbr_header,
        is_variable_bitrate: is_vbr,
    })
}

pub fn extract(path: &Path) -> Metadata {
    extract_with_options(path, ProbeOptions::default())
}

pub fn extract_with_options(path: &Path, opts: ProbeOptions) -> Metadata {
    let mut meta = Metadata::default();
    let parse_opts = ParseOptions::new().read_cover_art(opts.read_artwork);
    let tagged = match Probe::open(path)
        .map(|p| p.options(parse_opts))
        .and_then(|p| p.read())
    {
        Ok(t) => Some(t),
        Err(e) => {
            tracing::warn!("lofty failed for {}: {}", path.display(), e);
            None
        }
    };

    if let Some(ref tagged) = tagged {
        if let Some(tag) = tagged.primary_tag() {
            meta.title = clean_opt_text(tag.title().as_deref());
            meta.artist = clean_opt_text(tag.artist().as_deref());
            meta.album_artist = clean_opt_text(tag.get_string(ItemKey::AlbumArtist));
            meta.album = clean_opt_text(tag.album().as_deref());
            meta.track_number = tag.track().map(|n| n as i32);
            meta.disc_number = tag.disk().map(|n| n as i32);
            meta.release_date = clean_opt_text(tag.date().map(|d| d.to_string()).as_deref());
            meta.genre = clean_opt_text(tag.genre().as_deref());

            if opts.read_artwork {
                if let Some(pic) = tag.get_picture_type(PictureType::CoverFront) {
                    meta.artwork = Some(Artwork {
                        data: pic.data().to_vec(),
                        mime_type: pic.mime_type().map(|m| m.to_string()).unwrap_or_default(),
                    });
                }
            }
        }

        let props = tagged.properties();
        meta.duration_ms = props.duration().as_millis() as i64;
        meta.bitrate = props
            .audio_bitrate()
            .or(props.overall_bitrate())
            .map(|b| b as i32);
        meta.sample_rate = props.sample_rate().map(|r| r as i32);
        meta.channels = props.channels().map(|c| c as i32);
    }

    let is_mp3 = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("mp3"))
        .unwrap_or(false);
    if is_mp3 {
        // Only perform frame walk if Lofty lacked an Xing/Info/VBRI header or duration was 0ms
        if let Some(mp3) = mp3_header_and_probe(path, meta.duration_ms) {
            if meta.duration_ms <= 0
                || (!mp3.has_vbr_header
                    && (mp3.is_variable_bitrate
                        || (meta.duration_ms - mp3.duration_ms).abs() > 1500))
            {
                meta.duration_ms = mp3.duration_ms;
            }
            if meta.bitrate.is_none() || (!mp3.has_vbr_header && mp3.is_variable_bitrate) {
                meta.bitrate = Some(mp3.avg_bitrate_kbps);
            }
            if meta.sample_rate.is_none() {
                meta.sample_rate = Some(mp3.sample_rate);
            }
            if meta.channels.is_none() {
                meta.channels = Some(mp3.channels);
            }
        }
    }

    meta
}
