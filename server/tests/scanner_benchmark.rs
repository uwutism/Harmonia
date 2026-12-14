use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use harmonia::config::Config;
use harmonia::metadata::extractor;
use harmonia::state::AppState;
use harmonia::storage::scanner;
use tower::ServiceExt;

#[cfg(windows)]
#[repr(C)]
struct ProcessMemoryCounters {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
}

#[cfg(windows)]
unsafe extern "system" {
    fn GetCurrentProcess() -> isize;
    fn K32GetProcessMemoryInfo(
        process: isize,
        ppsmem_counters: *mut ProcessMemoryCounters,
        cb: u32,
    ) -> i32;
}

fn current_memory_mb() -> (f64, f64) {
    #[cfg(windows)]
    unsafe {
        let mut pmc = ProcessMemoryCounters {
            cb: std::mem::size_of::<ProcessMemoryCounters>() as u32,
            page_fault_count: 0,
            peak_working_set_size: 0,
            working_set_size: 0,
            quota_peak_paged_pool_usage: 0,
            quota_paged_pool_usage: 0,
            quota_peak_non_paged_pool_usage: 0,
            quota_non_paged_pool_usage: 0,
            pagefile_usage: 0,
            peak_pagefile_usage: 0,
        };
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) != 0 {
            return (
                pmc.working_set_size as f64 / (1024.0 * 1024.0),
                pmc.peak_working_set_size as f64 / (1024.0 * 1024.0),
            );
        }
    }
    (0.0, 0.0)
}

struct SqlCounterSubscriber {
    queries: AtomicUsize,
    tx_begins: AtomicUsize,
    tx_commits: AtomicUsize,
    active: AtomicBool,
    next_id: AtomicU64,
}

impl SqlCounterSubscriber {
    const fn new() -> Self {
        Self {
            queries: AtomicUsize::new(0),
            tx_begins: AtomicUsize::new(0),
            tx_commits: AtomicUsize::new(0),
            active: AtomicBool::new(false),
            next_id: AtomicU64::new(1),
        }
    }

    fn reset(&self) {
        self.queries.store(0, Ordering::SeqCst);
        self.tx_begins.store(0, Ordering::SeqCst);
        self.tx_commits.store(0, Ordering::SeqCst);
    }

    fn set_active(&self, v: bool) {
        self.active.store(v, Ordering::SeqCst);
    }

    fn snapshot(&self) -> (usize, usize, usize) {
        (
            self.queries.load(Ordering::SeqCst),
            self.tx_begins.load(Ordering::SeqCst),
            self.tx_commits.load(Ordering::SeqCst),
        )
    }
}

struct SqlFieldVisitor<'a>(&'a SqlCounterSubscriber);

impl<'a> tracing::field::Visit for SqlFieldVisitor<'a> {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "summary" || field.name() == "db.statement" {
            let upper = value.trim_start().to_ascii_uppercase();
            if upper.starts_with("BEGIN") {
                self.0.tx_begins.fetch_add(1, Ordering::Relaxed);
            } else if upper.starts_with("COMMIT") {
                self.0.tx_commits.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "summary" || field.name() == "db.statement" {
            let s = format!("{value:?}").to_ascii_uppercase();
            if s.contains("BEGIN") {
                self.0.tx_begins.fetch_add(1, Ordering::Relaxed);
            } else if s.contains("COMMIT") {
                self.0.tx_commits.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

impl tracing::Subscriber for &'static SqlCounterSubscriber {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        self.active.load(Ordering::Relaxed) && metadata.target().starts_with("sqlx::query")
    }

    fn max_level_hint(&self) -> Option<tracing::level_filters::LevelFilter> {
        Some(tracing::level_filters::LevelFilter::TRACE)
    }

    fn new_span(&self, _span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(self.next_id.fetch_add(1, Ordering::Relaxed))
    }

    fn record(&self, _span: &tracing::span::Id, _values: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _span: &tracing::span::Id, _follows: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        if self.active.load(Ordering::Relaxed)
            && event.metadata().target().starts_with("sqlx::query")
        {
            self.queries.fetch_add(1, Ordering::Relaxed);
            event.record(&mut SqlFieldVisitor(self));
        }
    }

    fn enter(&self, _span: &tracing::span::Id) {}
    fn exit(&self, _span: &tracing::span::Id) {}
}

static SQL_COUNTER: OnceLock<SqlCounterSubscriber> = OnceLock::new();

fn sql_counter() -> &'static SqlCounterSubscriber {
    let sub = SQL_COUNTER.get_or_init(SqlCounterSubscriber::new);
    let _ = tracing::subscriber::set_global_default(sub);
    sub
}

fn id3_text(id: &[u8; 4], text: &str) -> Vec<u8> {
    let payload_len = 1 + text.len();
    let mut f = Vec::with_capacity(10 + payload_len);
    f.extend_from_slice(id);
    f.extend_from_slice(&(payload_len as u32).to_be_bytes());
    f.extend_from_slice(&[0, 0]);
    f.push(0x03);
    f.extend_from_slice(text.as_bytes());
    f
}

fn id3_apic(jpeg: &[u8]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(14 + jpeg.len());
    payload.push(0x00); // ISO-8859-1
    payload.extend_from_slice(b"image/jpeg\0");
    payload.push(0x03); // Front Cover
    payload.push(0x00); // empty description
    payload.extend_from_slice(jpeg);

    let mut f = Vec::with_capacity(10 + payload.len());
    f.extend_from_slice(b"APIC");
    f.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    f.extend_from_slice(&[0, 0]);
    f.extend_from_slice(&payload);
    f
}

fn fake_jpeg(seed: u8, size: usize) -> Vec<u8> {
    let mut jpg = Vec::with_capacity(size.max(64));
    jpg.extend_from_slice(&[
        0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0x01, 0x01, 0x00, 0x00,
        0x01, 0x00, 0x01, 0x00, 0x00, 0xFF, 0xFE,
    ]);
    let body_len = size.saturating_sub(jpg.len() + 4);
    jpg.extend_from_slice(&((body_len + 2) as u16).to_be_bytes());
    jpg.resize(jpg.len() + body_len, seed);
    jpg.extend_from_slice(&[0xFF, 0xD9]);
    jpg
}

fn build_mp3(
    title: &str,
    artist: &str,
    album: &str,
    album_artist: &str,
    track_no: u32,
    genre: &str,
    year: &str,
    jpeg: &[u8],
    frames: usize,
    with_xing: bool,
) -> Vec<u8> {
    let mut tag_body = Vec::new();
    tag_body.extend_from_slice(&id3_text(b"TIT2", title));
    tag_body.extend_from_slice(&id3_text(b"TPE1", artist));
    tag_body.extend_from_slice(&id3_text(b"TALB", album));
    tag_body.extend_from_slice(&id3_text(b"TPE2", album_artist));
    tag_body.extend_from_slice(&id3_text(b"TRCK", &track_no.to_string()));
    tag_body.extend_from_slice(&id3_text(b"TCON", genre));
    tag_body.extend_from_slice(&id3_text(b"TYER", year));
    tag_body.extend_from_slice(&id3_apic(jpeg));

    let sz = tag_body.len();
    let sync = [
        ((sz >> 21) & 0x7F) as u8,
        ((sz >> 14) & 0x7F) as u8,
        ((sz >> 7) & 0x7F) as u8,
        (sz & 0x7F) as u8,
    ];
    let mut out = Vec::with_capacity(10 + sz + frames * 1044);
    out.extend_from_slice(b"ID3\x03\x00\x00");
    out.extend_from_slice(&sync);
    out.extend_from_slice(&tag_body);

    for i in 0..frames {
        let mut frame = vec![0u8; 1044];
        frame[0] = 0xFF;
        frame[1] = 0xFB;
        frame[2] = if !with_xing && i % 2 == 1 { 0x90 } else { 0xE0 };
        frame[3] = 0x00;
        if with_xing && i == 0 {
            // Stereo MPEG-1: Xing header at byte offset 36
            frame[36..40].copy_from_slice(b"Xing");
            frame[40..44].copy_from_slice(&3u32.to_be_bytes()); // frames + bytes flags
            frame[44..48].copy_from_slice(&(frames as u32).to_be_bytes());
            frame[48..52].copy_from_slice(&((frames * 1044) as u32).to_be_bytes());
        }
        let actual_len = if !with_xing && i % 2 == 1 { 417 } else { 1044 };
        out.extend_from_slice(&frame[..actual_len]);
    }
    out
}

fn build_flac(
    title: &str,
    artist: &str,
    album: &str,
    album_artist: &str,
    track_no: u32,
    genre: &str,
    date: &str,
    jpeg: &[u8],
    audio_bytes: usize,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(256 + jpeg.len() + audio_bytes);
    out.extend_from_slice(b"fLaC");

    // Block 0: STREAMINFO (type=0, last=false, len=34)
    out.push(0x00);
    out.extend_from_slice(&34u32.to_be_bytes()[1..4]);
    let mut si = [0u8; 34];
    si[0..2].copy_from_slice(&4096u16.to_be_bytes());
    si[2..4].copy_from_slice(&4096u16.to_be_bytes());
    let sr: u64 = 44100;
    let ch_minus_1: u64 = 1;
    let bps_minus_1: u64 = 15;
    let total_samples: u64 = 44100 * 180;
    let packed: u64 = (sr << 44) | (ch_minus_1 << 41) | (bps_minus_1 << 36) | total_samples;
    si[10..18].copy_from_slice(&packed.to_be_bytes());
    out.extend_from_slice(&si);

    // Block 1: VORBIS_COMMENT (type=4, last=false)
    let comments = [
        format!("TITLE={title}"),
        format!("ARTIST={artist}"),
        format!("ALBUM={album}"),
        format!("ALBUMARTIST={album_artist}"),
        format!("TRACKNUMBER={track_no}"),
        format!("GENRE={genre}"),
        format!("DATE={date}"),
    ];
    let vendor = b"HarmoniaBench";
    let mut vc = Vec::new();
    vc.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
    vc.extend_from_slice(vendor);
    vc.extend_from_slice(&(comments.len() as u32).to_le_bytes());
    for c in &comments {
        vc.extend_from_slice(&(c.len() as u32).to_le_bytes());
        vc.extend_from_slice(c.as_bytes());
    }
    out.push(0x04);
    out.extend_from_slice(&(vc.len() as u32).to_be_bytes()[1..4]);
    out.extend_from_slice(&vc);

    // Block 2: PICTURE (type=6, last=false)
    let mut pic = Vec::new();
    pic.extend_from_slice(&3u32.to_be_bytes()); // Front Cover
    pic.extend_from_slice(&10u32.to_be_bytes());
    pic.extend_from_slice(b"image/jpeg");
    pic.extend_from_slice(&0u32.to_be_bytes());
    pic.extend_from_slice(&0u32.to_be_bytes());
    pic.extend_from_slice(&0u32.to_be_bytes());
    pic.extend_from_slice(&0u32.to_be_bytes());
    pic.extend_from_slice(&0u32.to_be_bytes());
    pic.extend_from_slice(&(jpeg.len() as u32).to_be_bytes());
    pic.extend_from_slice(jpeg);
    out.push(0x06);
    out.extend_from_slice(&(pic.len() as u32).to_be_bytes()[1..4]);
    out.extend_from_slice(&pic);

    // Block 3: PADDING (type=1, last=true)
    out.push(0x81);
    out.extend_from_slice(&64u32.to_be_bytes()[1..4]);
    out.extend_from_slice(&[0u8; 64]);

    // Simulated audio payload
    out.resize(out.len() + audio_bytes, 0xAA);
    out
}

fn build_wav(samples: u32) -> Vec<u8> {
    let data_len = samples * 4;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&44100u32.to_le_bytes());
    out.extend_from_slice(&(44100u32 * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.resize(out.len() + data_len as usize, 0);
    out
}

fn esc(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn create_benchmark_dataset(music_dir: &Path) -> usize {
    let mut total = 0usize;
    let jpegs: Vec<Vec<u8>> = (0..30).map(|i| fake_jpeg(i as u8 + 1, 24_576)).collect();
    let artists = [
        "Megadeth",
        "Ado",
        "Metallica",
        "Gojira",
        "Iron Maiden",
        "Opeth",
        "Judas Priest",
        "Death",
        "Testament",
        "Kreator",
    ];
    let genres = [
        "Thrash Metal",
        "J-Pop",
        "Heavy Metal",
        "Progressive Metal",
        "Rock",
    ];

    for a_idx in 0..10 {
        let artist = artists[a_idx];
        for alb_offset in 0..3 {
            let alb_idx = a_idx * 3 + alb_offset;
            let album = format!("{artist} Studio Album {}", alb_offset + 1);
            let genre = genres[alb_idx % genres.len()];
            let dir = match alb_idx % 4 {
                0 => music_dir.join(artist).join(&album),
                1 => music_dir
                    .join("Collection")
                    .join(genre)
                    .join(artist)
                    .join(&album),
                2 => music_dir
                    .join("Library")
                    .join("Lossless")
                    .join(artist)
                    .join("1. Albums")
                    .join(&album)
                    .join("Disc 1"),
                _ => music_dir
                    .join("Archives")
                    .join(genre)
                    .join(artist)
                    .join(&album),
            };
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("cover.jpg"), &jpegs[alb_idx]).unwrap();
            std::fs::write(dir.join("notes.txt"), b"liner notes").unwrap();
            std::fs::write(dir.join("album.cue"), b"REM DATE 2024").unwrap();

            for t in 1..=10 {
                let title = format!("Track {t:02} of Album {}", alb_offset + 1);
                if t <= 6 {
                    // 180 MP3 files (~450 KB each; mix of Xing + headerless VBR)
                    let with_xing = t != 6;
                    let bytes = build_mp3(
                        &title,
                        artist,
                        &album,
                        artist,
                        t as u32,
                        genre,
                        "2024",
                        &jpegs[alb_idx],
                        400,
                        with_xing,
                    );
                    std::fs::write(dir.join(format!("{t:02} - {title}.mp3")), bytes).unwrap();
                } else if t <= 9 {
                    // 90 FLAC files (~280 KB each)
                    let bytes = build_flac(
                        &title,
                        artist,
                        &album,
                        artist,
                        t as u32,
                        genre,
                        "2024-01-15",
                        &jpegs[alb_idx],
                        262_144,
                    );
                    std::fs::write(dir.join(format!("{t:02}. {title}.flac")), bytes).unwrap();
                } else {
                    // 30 WAV files (~176 KB each)
                    let bytes = build_wav(44_100);
                    std::fs::write(dir.join(format!("{t:02} {title}.wav")), bytes).unwrap();
                }
                total += 1;
            }
        }
    }
    total
}

fn walk_collect_naive(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk_collect_naive(&p, out);
            } else if harmonia::storage::filesystem::is_audio_file(&p) {
                out.push(p);
            }
        }
    }
}

async fn hit_api(app: &axum::Router, uri: &str) -> (Duration, bool) {
    let t0 = Instant::now();
    let req = Request::builder()
        .method("GET")
        .uri(uri)
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let body = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap_or_default();
    if status != StatusCode::OK {
        eprintln!(
            "API ERROR {uri} -> {status}: {}",
            String::from_utf8_lossy(&body)
        );
    }
    (t0.elapsed(), status == StatusCode::OK)
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn benchmark_hdd_scanner_profile() {
    let counter = sql_counter();
    let root = PathBuf::from(r"D:\harmonia\_bench_tmp").join(uuid::Uuid::new_v4().to_string());
    for d in ["music", "data", "cache", "logs"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    let music_dir = root.join("music");
    let db_path = root.join("data").join("bench.db");
    std::fs::write(
        root.join("config.toml"),
        format!(
            "[server]\nhost = \"127.0.0.1\"\nport = 8080\n\n[paths]\nmusic_dir = \"{}\"\ndata_dir = \"{}\"\ncache_dir = \"{}\"\nlogs_dir = \"{}\"\n\n[database]\npath = \"{}\"\n\n[sync]\nrevision_table = \"library_revision\"\n",
            esc(&music_dir),
            esc(&root.join("data")),
            esc(&root.join("cache")),
            esc(&root.join("logs")),
            esc(&db_path),
        ),
    )
    .unwrap();

    let gen_t0 = Instant::now();
    let expected_tracks = create_benchmark_dataset(&music_dir);
    let gen_ms = gen_t0.elapsed().as_secs_f64() * 1000.0;

    // 1. Standalone micro-phase timing before DB scan (pure enumeration + stat + extract breakdown)
    let mut files = Vec::new();
    let enum_t0 = Instant::now();
    walk_collect_naive(&music_dir, &mut files);
    let enum_ms = enum_t0.elapsed().as_secs_f64() * 1000.0;

    let stat_t0 = Instant::now();
    let mut total_bytes: u64 = 0;
    for f in &files {
        total_bytes += std::fs::metadata(f).map(|m| m.len()).unwrap_or(0);
    }
    let stat_ms = stat_t0.elapsed().as_secs_f64() * 1000.0;

    let ext_t0 = Instant::now();
    let mut art_count = 0usize;
    let mut art_bytes_written = 0usize;
    let art_dir = root.join("cache").join("bench_art_probe");
    std::fs::create_dir_all(&art_dir).unwrap();
    let mut tag_extract_ms = 0.0f64;
    let mut art_write_ms = 0.0f64;
    for (idx, f) in files.iter().enumerate() {
        let t_a = Instant::now();
        let meta = extractor::extract(f);
        tag_extract_ms += t_a.elapsed().as_secs_f64() * 1000.0;
        if let Some(art) = meta.artwork {
            art_count += 1;
            let t_w = Instant::now();
            let p = art_dir.join(format!("{idx}.jpg"));
            std::fs::write(&p, &art.data).unwrap();
            art_write_ms += t_w.elapsed().as_secs_f64() * 1000.0;
            art_bytes_written += art.data.len();
        }
    }
    let ext_total_ms = ext_t0.elapsed().as_secs_f64() * 1000.0;
    let _ = std::fs::remove_dir_all(&art_dir);

    let config = Config::load(&root.join("config.toml")).unwrap();
    let pool = harmonia::database::connect_pool(&db_path).await.unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    let state = Arc::new(AppState::new(config.clone(), pool.clone()));
    let app = harmonia::api::router().with_state(state.clone());

    // Measure concurrent API latencies WHILE cold scan is running
    let scanning_flag = Arc::new(AtomicBool::new(true));
    let lat_flag = scanning_flag.clone();
    let app_for_lat = app.clone();
    let api_task = tokio::spawn(async move {
        let mut lats_ms = Vec::new();
        let mut errors = 0usize;
        let uris = [
            "/api/v1/library",
            "/api/v1/tracks",
            "/api/v1/albums",
            "/api/v1/artists",
        ];
        let mut idx = 0usize;
        while lat_flag.load(Ordering::Relaxed) {
            let (d, ok) = hit_api(&app_for_lat, uris[idx % uris.len()]).await;
            lats_ms.push(d.as_secs_f64() * 1000.0);
            if !ok {
                errors += 1;
            }
            idx += 1;
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        (lats_ms, errors)
    });

    counter.reset();
    counter.set_active(true);
    let cold_t0 = Instant::now();
    let cold_outcome = scanner::scan_directory_with_report(&state).await.unwrap();
    let cold_dur = cold_t0.elapsed();
    let cold_res = cold_outcome.result.clone();
    counter.set_active(false);
    scanning_flag.store(false, Ordering::Relaxed);
    let (mut cold_api_lats, cold_api_errors) = api_task.await.unwrap();
    cold_api_lats.sort_by(|a, b| a.total_cmp(b));
    let (cold_trace_queries, cold_begins, cold_commits) = counter.snapshot();
    let cold_queries = cold_outcome.db_queries.max(cold_trace_queries);
    let cold_txs = cold_outcome.db_transactions.max(cold_commits);

    // Warm unchanged rescan
    let warm_flag = Arc::new(AtomicBool::new(true));
    let warm_lat_flag = warm_flag.clone();
    let app_for_warm = app.clone();
    let warm_api_task = tokio::spawn(async move {
        let mut lats_ms = Vec::new();
        let mut errors = 0usize;
        while warm_lat_flag.load(Ordering::Relaxed) {
            let (d, ok) = hit_api(&app_for_warm, "/api/v1/tracks").await;
            lats_ms.push(d.as_secs_f64() * 1000.0);
            if !ok {
                errors += 1;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        (lats_ms, errors)
    });

    counter.reset();
    counter.set_active(true);
    let warm_t0 = Instant::now();
    let warm_outcome = scanner::scan_directory_with_report(&state).await.unwrap();
    let warm_dur = warm_t0.elapsed();
    let warm_res = warm_outcome.result.clone();
    counter.set_active(false);
    warm_flag.store(false, Ordering::Relaxed);
    let (mut warm_api_lats, warm_api_errors) = warm_api_task.await.unwrap();
    warm_api_lats.sort_by(|a, b| a.total_cmp(b));
    let (warm_trace_queries, warm_begins, _warm_commits) = counter.snapshot();
    let warm_queries = warm_outcome.db_queries.max(warm_trace_queries);
    let warm_txs = warm_outcome.db_transactions.max(warm_begins);

    let (rss_mb, peak_rss_mb) = current_memory_mb();
    let summary = HashMap::from([
        ("dataset_files", expected_tracks as f64),
        ("dataset_mb", total_bytes as f64 / (1024.0 * 1024.0)),
        ("gen_ms", gen_ms),
        ("micro_enum_ms", enum_ms),
        ("micro_stat_ms", stat_ms),
        ("micro_tag_extract_ms", tag_extract_ms),
        ("micro_art_write_ms", art_write_ms),
        ("micro_extract_plus_art_ms", ext_total_ms),
        ("micro_art_files", art_count as f64),
        ("micro_art_mb", art_bytes_written as f64 / (1024.0 * 1024.0)),
        ("cold_scan_ms", cold_dur.as_secs_f64() * 1000.0),
        (
            "cold_files_per_sec",
            expected_tracks as f64 / cold_dur.as_secs_f64(),
        ),
        ("cold_tracks_added", cold_res.tracks_added as f64),
        ("cold_albums_added", cold_res.albums_added as f64),
        ("cold_artists_added", cold_res.artists_added as f64),
        ("cold_sql_queries", cold_queries as f64),
        ("cold_tx_begins", cold_txs.max(cold_begins) as f64),
        ("cold_tx_commits", cold_txs as f64),
        ("cold_api_samples", cold_api_lats.len() as f64),
        ("cold_api_errors", cold_api_errors as f64),
        ("cold_api_p50_ms", percentile(&cold_api_lats, 0.50)),
        ("cold_api_p95_ms", percentile(&cold_api_lats, 0.95)),
        ("cold_api_max_ms", *cold_api_lats.last().unwrap_or(&0.0)),
        ("warm_scan_ms", warm_dur.as_secs_f64() * 1000.0),
        (
            "warm_files_per_sec",
            expected_tracks as f64 / warm_dur.as_secs_f64(),
        ),
        ("warm_tracks_added", warm_res.tracks_added as f64),
        ("warm_tracks_updated", warm_res.tracks_updated as f64),
        ("warm_skipped", warm_outcome.files_skipped_unchanged as f64),
        ("warm_sql_queries", warm_queries as f64),
        ("warm_tx_begins", warm_txs as f64),
        ("warm_api_samples", warm_api_lats.len() as f64),
        ("warm_api_errors", warm_api_errors as f64),
        ("warm_api_p50_ms", percentile(&warm_api_lats, 0.50)),
        ("warm_api_p95_ms", percentile(&warm_api_lats, 0.95)),
        ("warm_api_max_ms", *warm_api_lats.last().unwrap_or(&0.0)),
        ("rss_mb", rss_mb),
        ("peak_rss_mb", peak_rss_mb),
    ]);

    println!("=== BENCHMARK SUMMARY ===");
    let mut keys: Vec<_> = summary.keys().collect();
    keys.sort();
    for k in keys {
        println!("{k}={:.3}", summary[k]);
    }

    assert_eq!(files.len(), expected_tracks);
    assert_eq!(cold_res.tracks_added, expected_tracks);
    assert_eq!(cold_res.albums_added, 30);
    assert_eq!(cold_res.artists_added, 10);
    assert_eq!(warm_res.tracks_added, 0);
    assert_eq!(warm_res.tracks_updated, 0);
    assert_eq!(
        cold_api_errors, 0,
        "concurrent API must return 0 errors during scan"
    );
    assert_eq!(warm_api_errors, 0);

    // Concurrency sweep across fresh isolated DBs over the same 300-track HDD dataset
    for conc in [1usize, 2, 3, 4, 8] {
        let sweep_db = root.join("data").join(format!("sweep_{conc}.db"));
        let mut sw_cfg = config.clone();
        sw_cfg.database_path = sweep_db.clone();
        sw_cfg.scan_concurrency = conc;
        let sw_pool = harmonia::database::connect_pool(&sweep_db).await.unwrap();
        sqlx::migrate!("./migrations").run(&sw_pool).await.unwrap();
        let sw_state = Arc::new(AppState::new(sw_cfg, sw_pool.clone()));
        let t0 = Instant::now();
        let r = scanner::scan_directory(&sw_state).await.unwrap();
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(r.tracks_added, expected_tracks);
        println!(
            "SWEEP concurrency={conc}: cold_ms={ms:.3} files_per_sec={:.3}",
            expected_tracks as f64 / (ms / 1000.0)
        );
        sw_pool.close().await;
    }

    // Explicitly close pool before temp cleanup on Windows
    drop(app);
    drop(state);
    pool.close().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn benchmark_server_range_streaming_profile() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let root = std::env::temp_dir().join(format!("harmonia_stream_bench_{}", uuid::Uuid::new_v4()));
    for d in ["music", "data", "cache", "logs"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    let music_dir = root.join("music");
    let db_path = root.join("data").join("bench.db");
    std::fs::write(
        root.join("config.toml"),
        format!(
            "[server]\nhost = \"127.0.0.1\"\nport = 8080\n\n[paths]\nmusic_dir = \"{}\"\ndata_dir = \"{}\"\ncache_dir = \"{}\"\nlogs_dir = \"{}\"\n\n[database]\npath = \"{}\"\n\n[sync]\nrevision_table = \"library_revision\"\n",
            esc(&music_dir),
            esc(&root.join("data")),
            esc(&root.join("cache")),
            esc(&root.join("logs")),
            esc(&db_path),
        ),
    )
    .unwrap();

    // Pick one real HDD FLAC if available on F:\Harmonia\music, else fallback temp 4 MiB file.
    let hdd_sample = PathBuf::from(
        r"F:\Harmonia\music\1985 - Killing Is My Business... and Business Is Good! [restored]\01. Last RitesLoved to Deth.flac",
    );
    let sample_path = if hdd_sample.exists() {
        hdd_sample
    } else {
        let fallback = music_dir.join("bench_sample.flac");
        std::fs::write(&fallback, vec![0x5au8; 4 * 1024 * 1024]).unwrap();
        fallback
    };

    let config = Config::load(&root.join("config.toml")).unwrap();
    let pool = harmonia::database::connect_pool(&db_path).await.unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    let state = Arc::new(AppState::new(config, pool.clone()));

    let stream_path = sample_path.clone();
    let app = harmonia::api::router().with_state(state.clone()).route(
        "/bench/stream",
        axum::routing::get(move |headers: axum::http::HeaderMap| {
            let p = stream_path.clone();
            async move {
                harmonia::audio::streaming::stream_file_with_range(
                    &p,
                    headers
                        .get(axum::http::header::RANGE)
                        .and_then(|v| v.to_str().ok()),
                )
                .await
            }
        }),
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    // Helper: raw socket Range GET returning (ttfb_ms, total_ms, bytes_received)
    async fn fetch_range_timing(
        addr: std::net::SocketAddr,
        range: Option<&str>,
    ) -> (f64, f64, usize) {
        let mut sock = tokio::net::TcpStream::connect(addr).await.unwrap();
        let req = match range {
            Some(r) => format!(
                "GET /bench/stream HTTP/1.1\r\nHost: 127.0.0.1\r\nRange: {r}\r\nConnection: close\r\n\r\n"
            ),
            None => "GET /bench/stream HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
                .to_string(),
        };
        let t0 = Instant::now();
        sock.write_all(req.as_bytes()).await.unwrap();
        let mut buf = vec![0u8; 64 * 1024];
        let first = sock.read(&mut buf).await.unwrap();
        let ttfb_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let mut total = first;
        while let Ok(n) = sock.read(&mut buf).await {
            if n == 0 {
                break;
            }
            total += n;
        }
        (ttfb_ms, t0.elapsed().as_secs_f64() * 1000.0, total)
    }

    // Warm 1: 64 KiB header probe (single-hop inline path)
    let (probe_ttfb, probe_total, probe_bytes) =
        fetch_range_timing(addr, Some("bytes=0-65535")).await;
    // Warm 2: 2 MiB seek Range + 3 concurrent full streams + concurrent REST check
    let (seek_ttfb, seek_total, seek_bytes) =
        fetch_range_timing(addr, Some("bytes=1048576-3145727")).await;

    let mut handles = Vec::new();
    for _ in 0..3 {
        handles.push(tokio::spawn(fetch_range_timing(
            addr,
            Some("bytes=0-2097151"),
        )));
    }
    let mut rest_max_ms = 0.0f64;
    for _ in 0..8 {
        let t0 = Instant::now();
        let mut sock = tokio::net::TcpStream::connect(addr).await.unwrap();
        sock.write_all(
            b"GET /api/v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
        )
        .await
        .unwrap();
        let mut b = [0u8; 512];
        let _ = sock.read(&mut b).await.unwrap();
        rest_max_ms = rest_max_ms.max(t0.elapsed().as_secs_f64() * 1000.0);
    }
    let mut conc_max_ttfb = 0.0f64;
    for h in handles {
        let (ttfb, _tot, bytes) = h.await.unwrap();
        assert!(bytes > 2_000_000);
        conc_max_ttfb = conc_max_ttfb.max(ttfb);
    }

    println!(
        "SERVER_STREAM_BENCH probe_ttfb_ms={probe_ttfb:.2} probe_total_ms={probe_total:.2} probe_bytes={probe_bytes} seek2m_ttfb_ms={seek_ttfb:.2} seek2m_total_ms={seek_total:.2} seek_bytes={seek_bytes} conc3_max_ttfb_ms={conc_max_ttfb:.2} concurrent_rest_max_ms={rest_max_ms:.2}"
    );
    assert!(probe_bytes >= 65536);
    assert!(seek_bytes >= 2_097_152);
    assert!(
        rest_max_ms < 250.0,
        "REST remained responsive: {rest_max_ms}ms"
    );

    srv.abort();
    pool.close().await;
    let _ = std::fs::remove_dir_all(&root);
}
