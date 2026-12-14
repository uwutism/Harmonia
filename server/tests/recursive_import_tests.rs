use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use harmonia::config::Config;
use harmonia::database;
use harmonia::metadata::extractor::{extract_with_options, ProbeOptions};
use harmonia::metadata::normalizer::{
    infer_metadata_from_path, normalize_display_text, normalize_lookup_key, parse_filename_metadata,
};
use harmonia::state::AppState;
use harmonia::storage::filesystem::walk_audio_files_under;
use harmonia::storage::scanner::{scan_directory_with_report, scan_paths_with_report};
use harmonia::storage::watcher::{wait_quiet_watch_batch, WatchSignal};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tower::ServiceExt;

fn esc(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

async fn setup_env() -> (Arc<AppState>, PathBuf, sqlx::SqlitePool) {
    let root = std::env::temp_dir().join(format!("harmonia-rec-test-{}", uuid::Uuid::new_v4()));
    for d in ["music", "data", "cache", "logs"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    let db = root.join("data").join("test.db");
    std::fs::write(
        root.join("config.toml"),
        format!(
            "[server]\nhost = \"127.0.0.1\"\nport = 8080\n\n\
             [paths]\nmusic_dir = \"{}\"\ndata_dir = \"{}\"\ncache_dir = \"{}\"\nlogs_dir = \"{}\"\n\n\
             [database]\npath = \"{}\"\n\n[sync]\nrevision_table = \"library_revision\"\n",
            esc(&root.join("music")),
            esc(&root.join("data")),
            esc(&root.join("cache")),
            esc(&root.join("logs")),
            esc(&db),
        ),
    )
    .unwrap();
    let cfg = Config::load(&root.join("config.toml")).unwrap();
    let pool = database::connect_pool(&db).await.unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    let state = Arc::new(AppState::new(cfg, pool.clone()));
    (state, root, pool)
}

fn make_wav(samples: u32) -> Vec<u8> {
    let data_len = samples * 2;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&8000u32.to_le_bytes());
    out.extend_from_slice(&16000u32.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.resize(out.len() + data_len as usize, 0);
    out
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
    payload.push(0x00);
    payload.extend_from_slice(b"image/jpeg\0");
    payload.push(0x03);
    payload.push(0x00);
    payload.extend_from_slice(jpeg);

    let mut f = Vec::with_capacity(10 + payload.len());
    f.extend_from_slice(b"APIC");
    f.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    f.extend_from_slice(&[0, 0]);
    f.extend_from_slice(&payload);
    f
}

fn make_tagged_mp3(
    title: Option<&str>,
    artist: Option<&str>,
    album: Option<&str>,
    album_artist: Option<&str>,
    track_no: Option<&str>,
    disc_no: Option<&str>,
    genre: Option<&str>,
    with_xing: bool,
    with_art: bool,
) -> Vec<u8> {
    let mut body = Vec::new();
    if let Some(t) = title {
        body.extend_from_slice(&id3_text(b"TIT2", t));
    }
    if let Some(a) = artist {
        body.extend_from_slice(&id3_text(b"TPE1", a));
    }
    if let Some(al) = album {
        body.extend_from_slice(&id3_text(b"TALB", al));
    }
    if let Some(aa) = album_artist {
        body.extend_from_slice(&id3_text(b"TPE2", aa));
    }
    if let Some(tr) = track_no {
        body.extend_from_slice(&id3_text(b"TRCK", tr));
    }
    if let Some(di) = disc_no {
        body.extend_from_slice(&id3_text(b"TPOS", di));
    }
    if let Some(g) = genre {
        body.extend_from_slice(&id3_text(b"TCON", g));
    }
    if with_art {
        body.extend_from_slice(&id3_apic(&[0xFF, 0xD8, 0xFF, 0xD9]));
    }

    let sz = body.len();
    let sync = [
        ((sz >> 21) & 0x7F) as u8,
        ((sz >> 14) & 0x7F) as u8,
        ((sz >> 7) & 0x7F) as u8,
        (sz & 0x7F) as u8,
    ];
    let mut out = Vec::new();
    out.extend_from_slice(b"ID3\x03\x00\x00");
    out.extend_from_slice(&sync);
    out.extend_from_slice(&body);

    let frames = 40usize;
    for i in 0..frames {
        let mut fr = vec![0u8; 1044];
        fr[0] = 0xFF;
        fr[1] = 0xFB;
        fr[2] = 0xE0;
        if with_xing && i == 0 {
            fr[36..40].copy_from_slice(b"Xing");
            fr[40..44].copy_from_slice(&3u32.to_be_bytes());
            fr[44..48].copy_from_slice(&(frames as u32).to_be_bytes());
            fr[48..52].copy_from_slice(&((frames * 1044) as u32).to_be_bytes());
        }
        out.extend_from_slice(&fr);
    }
    out
}

#[test]
fn normalizer_handles_unicode_nfc_whitespace_filenames_and_hierarchies() {
    // Unicode NFD -> NFC + whitespace collapsing
    assert_eq!(
        normalize_display_text("  Cafe\u{0301}   Band "),
        "Café Band"
    );
    assert_eq!(normalize_display_text("か\u{3099}き"), "がき");
    assert_eq!(normalize_display_text("И\u{0306}огурт"), "Йогурт");
    assert_eq!(
        normalize_lookup_key("Cafe\u{0301}"),
        normalize_lookup_key("café")
    );

    // Filename cleanup + track/disc extraction while protecting numeric song names
    let p1 = parse_filename_metadata("01 - Last Rites");
    assert_eq!(p1.title, "Last Rites");
    assert_eq!(p1.track_number, Some(1));

    let p2 = parse_filename_metadata("1 - 18. Ibara");
    assert_eq!(p2.title, "Ibara");
    assert_eq!(p2.disc_number, Some(1));
    assert_eq!(p2.track_number, Some(18));

    let p3 = parse_filename_metadata("16. 0");
    assert_eq!(p3.title, "0");
    assert_eq!(p3.track_number, Some(16));

    let p4 = parse_filename_metadata("1984");
    assert_eq!(p4.title, "1984");
    assert_eq!(p4.track_number, None);

    let p5 = parse_filename_metadata("21 Guns");
    assert_eq!(p5.title, "21 Guns");
    assert_eq!(p5.track_number, None);

    let root = Path::new("D:/Music");
    let h1 = infer_metadata_from_path(
        root,
        Path::new("D:/Music/Collection/Metal/Megadeth/Rust In Peace/01 - Holy Wars.flac"),
    );
    assert_eq!(h1.artist.as_deref(), Some("Megadeth"));
    assert_eq!(h1.album.as_deref(), Some("Rust In Peace"));

    let h2 = infer_metadata_from_path(
        root,
        Path::new("D:/Music/Uploads/Ado/1. Albums/[2022.01.26] Kyougen/Disc 2/05. 花火.flac"),
    );
    assert_eq!(h2.artist.as_deref(), Some("Ado"));
    assert_eq!(h2.album.as_deref(), Some("Kyougen"));
    assert_eq!(h2.year, Some(2022));
    assert_eq!(h2.disc_number, Some(2));
}

#[tokio::test]
async fn recursive_discovery_depth_hierarchy_fallback_and_multidisc_grouping() {
    let (state, root, pool) = setup_env().await;
    let music = root.join("music");

    // 1. Flat root file (tagged vs untagged)
    std::fs::write(music.join("flat_untagged.wav"), make_wav(4000)).unwrap();

    // 2. Artist/Album/track (tagless WAV -> folder & filename fallback)
    std::fs::create_dir_all(music.join("Artist One/Debut Album")).unwrap();
    std::fs::write(
        music.join("Artist One/Debut Album/01 - Opening Track.wav"),
        make_wav(4000),
    )
    .unwrap();

    // 3. Collection/Genre/Artist/Album/Disc 1 & Disc 2 (4-5 levels deep, tagless!)
    std::fs::create_dir_all(music.join("Collection/J-Pop/Ado/Zanmu/Disc 1")).unwrap();
    std::fs::create_dir_all(music.join("Collection/J-Pop/Ado/Zanmu/Disc 2")).unwrap();
    std::fs::write(
        music.join("Collection/J-Pop/Ado/Zanmu/Disc 1/01. Intro.wav"),
        make_wav(4000),
    )
    .unwrap();
    std::fs::write(
        music.join("Collection/J-Pop/Ado/Zanmu/Disc 2/03. Finale.wav"),
        make_wav(4000),
    )
    .unwrap();

    // 4. Albums/Standalone Album/track (single meaningful folder)
    std::fs::create_dir_all(music.join("Albums/Live Session")).unwrap();
    std::fs::write(
        music.join("Albums/Live Session/02. Encore.wav"),
        make_wav(4000),
    )
    .unwrap();

    // 5. Compilation / Multi-artist with TPE2 Various Artists
    std::fs::create_dir_all(music.join("Deep/Nested/V/Comp")).unwrap();
    let mp3_comp_1 = make_tagged_mp3(
        Some("Track A"),
        Some("Artist Alpha & Artist Beta"),
        Some("Soundtrack 2025"),
        Some("Various Artists"),
        Some("1"),
        Some("1"),
        Some("Soundtrack"),
        true,
        true,
    );
    let mp3_comp_2 = make_tagged_mp3(
        Some("Track B"),
        Some("Artist Gamma"),
        Some("Soundtrack 2025"),
        Some("Various Artists"),
        Some("2"),
        Some("1"),
        Some("Soundtrack"),
        true,
        true,
    );
    std::fs::write(music.join("Deep/Nested/V/Comp/01.mp3"), mp3_comp_1).unwrap();
    std::fs::write(music.join("Deep/Nested/V/Comp/02.mp3"), mp3_comp_2).unwrap();

    // 6. Ignored internal & non-audio files
    std::fs::create_dir_all(music.join("backups")).unwrap();
    std::fs::create_dir_all(music.join(".hidden_cache")).unwrap();
    std::fs::write(music.join("backups/should_skip.wav"), make_wav(4000)).unwrap();
    std::fs::write(music.join(".hidden_cache/should_skip.wav"), make_wav(4000)).unwrap();
    std::fs::write(music.join("Artist One/Debut Album/cover.png"), b"png").unwrap();
    std::fs::write(music.join("Artist One/Debut Album/notes.txt"), b"txt").unwrap();
    std::fs::write(music.join("Artist One/Debut Album/rip.part"), b"part").unwrap();

    let out = scan_directory_with_report(&state).await.unwrap();
    assert_eq!(out.result.tracks_added, 7);

    let tracks = database::list_tracks(&state.db).await.unwrap();
    let intro = tracks.iter().find(|t| t.title == "Intro").unwrap();
    assert_eq!(intro.disc_number, 1);
    assert_eq!(intro.track_number, 1);
    let finale = tracks.iter().find(|t| t.title == "Finale").unwrap();
    assert_eq!(finale.disc_number, 2);
    assert_eq!(finale.track_number, 3);
    assert_eq!(
        intro.album_id, finale.album_id,
        "multi-disc tracks share one album"
    );

    let comp_tracks: Vec<_> = tracks
        .iter()
        .filter(|t| t.title == "Track A" || t.title == "Track B")
        .collect();
    assert_eq!(comp_tracks[0].album_id, comp_tracks[1].album_id);

    // Second scan is a 1-query zero-change no-op
    let out2 = scan_directory_with_report(&state).await.unwrap();
    assert!(!out2.result.has_changes());
    assert_eq!(out2.files_skipped_unchanged, 7);
    assert_eq!(out2.db_transactions, 0);

    pool.close().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn unicode_nfd_and_nfc_variants_deduplicate_without_extra_entities() {
    let (state, root, pool) = setup_env().await;
    let music = root.join("music");

    let nfc_mp3 = make_tagged_mp3(
        Some("Café Song"),
        Some("Café   Orchestra"),
        Some("Été Album"),
        Some("Café Orchestra"),
        Some("1"),
        None,
        None,
        true,
        false,
    );
    let nfd_mp3 = make_tagged_mp3(
        Some("Cafe\u{0301} Song 2"),
        Some("Cafe\u{0301} Orchestra"),
        Some("E\u{0301}te\u{0301}   Album"),
        Some("  Cafe\u{0301} Orchestra "),
        Some("2"),
        None,
        None,
        true,
        false,
    );
    std::fs::write(music.join("01.mp3"), nfc_mp3).unwrap();
    std::fs::write(music.join("02.mp3"), nfd_mp3).unwrap();

    let out = scan_directory_with_report(&state).await.unwrap();
    assert_eq!(out.result.tracks_added, 2);
    assert_eq!(out.result.artists_added, 1);
    assert_eq!(out.result.albums_added, 1);

    pool.close().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn zero_byte_and_incomplete_files_deferred_then_healed_keeping_track_id() {
    let (state, root, pool) = setup_env().await;
    let music = root.join("music");
    let target = music.join("AlbumDir/01 - Delayed Track.mp3");
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();

    // 1. 0-byte placeholder simulating copy start -> deferred cleanly as unstable
    std::fs::write(&target, b"").unwrap();
    let out1 = scan_paths_with_report(&state, vec![target.clone()])
        .await
        .unwrap();
    assert_eq!(out1.result.tracks_added, 0);
    assert_eq!(out1.unstable_paths, vec![target.clone()]);

    // 2. Partial corrupt header arrives -> imported as fallback; later complete file heals preserving ID
    std::fs::write(&target, b"partial_incomplete").unwrap();
    let out2 = scan_paths_with_report(&state, vec![target.clone()])
        .await
        .unwrap();
    assert_eq!(out2.result.tracks_added, 1);
    let orig_id = database::list_tracks(&state.db).await.unwrap()[0].id;

    // 3. Real complete MP3 finishes copying -> incremental path scan updates preserving track UUID
    let full = make_tagged_mp3(
        Some("Delayed Track"),
        Some("Real Artist"),
        Some("Real Album"),
        Some("Real Artist"),
        Some("1"),
        None,
        Some("Metal"),
        true,
        true,
    );
    std::fs::write(&target, &full).unwrap();
    let out3 = scan_paths_with_report(&state, vec![target]).await.unwrap();
    assert_eq!(out3.result.tracks_updated, 1);
    let updated = database::get_track(&state.db, &orig_id.into())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(updated.id, orig_id);
    assert_eq!(updated.title, "Delayed Track");
    assert!(updated.duration_ms > 500);

    pool.close().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn extractor_respects_probe_options_for_artwork_skip_and_xing_mp3() {
    let dir = std::env::temp_dir().join(format!("harmonia-ext-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("xing_art.mp3");
    let bytes = make_tagged_mp3(
        Some("Xing Title"),
        Some("Artist"),
        Some("Album"),
        Some("Artist"),
        Some("3"),
        None,
        None,
        true,
        true,
    );
    std::fs::write(&p, bytes).unwrap();

    let with_art = extract_with_options(&p, ProbeOptions { read_artwork: true });
    assert!(with_art.artwork.is_some());
    assert!(with_art.duration_ms > 500);

    let no_art = extract_with_options(
        &p,
        ProbeOptions {
            read_artwork: false,
        },
    );
    assert!(no_art.artwork.is_none());
    assert_eq!(no_art.duration_ms, with_art.duration_ms);
    assert_eq!(no_art.title.as_deref(), Some("Xing Title"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn watcher_batch_coalesces_burst_and_ignores_non_audio_directories() {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<WatchSignal>();
    let _keep_open = tx.clone();
    tokio::spawn(async move {
        tx.send(WatchSignal::Paths(vec![PathBuf::from("a.mp3")]))
            .unwrap();
        tokio::time::sleep(Duration::from_millis(25)).await;
        tx.send(WatchSignal::Paths(vec![
            PathBuf::from("b.flac"),
            PathBuf::from("a.mp3"),
        ]))
        .unwrap();
    });

    let batch = wait_quiet_watch_batch(&mut rx, Duration::from_millis(70), None)
        .await
        .unwrap();
    assert!(!batch.full_scan);
    assert_eq!(batch.paths.len(), 2);

    // Timeout works cleanly for retry scheduling when channel stays idle
    let started = Instant::now();
    let idle = wait_quiet_watch_batch(
        &mut rx,
        Duration::from_millis(50),
        Some(Duration::from_millis(60)),
    )
    .await
    .unwrap();
    assert!(idle.paths.is_empty());
    assert!(started.elapsed() >= Duration::from_millis(50));
}

#[test]
fn walk_ignores_symlinks_internal_dirs_and_respects_root_boundaries() {
    let root = std::env::temp_dir().join(format!("harmonia-walk-{}", uuid::Uuid::new_v4()));
    let music = root.join("music");
    let data = root.join("data");
    std::fs::create_dir_all(music.join("Artist/Album")).unwrap();
    std::fs::create_dir_all(music.join("cache/ignored")).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(music.join("Artist/Album/track.wav"), make_wav(1000)).unwrap();
    std::fs::write(music.join("cache/ignored/nope.wav"), make_wav(1000)).unwrap();
    std::fs::write(data.join("outside.wav"), make_wav(1000)).unwrap();

    #[cfg(windows)]
    {
        // Directory symlink loop test if OS permissions allow creating symlinks
        let _ = std::os::windows::fs::symlink_dir(&music, music.join("Artist/loop_link"));
    }

    let found = walk_audio_files_under(&music, &[data]);
    assert_eq!(found.len(), 1);
    assert!(found[0].path.ends_with("track.wav"));

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn large_batch_scan_keeps_concurrent_api_and_streaming_nonblocking_with_single_ws_update() {
    let (state, root, pool) = setup_env().await;
    let music = root.join("music");
    let mut sub_rx = state.sync.subscribe();

    // Preload 1 streamable track first so /api/v1/stream can be tested concurrently during bulk scan
    std::fs::create_dir_all(music.join("Seed/Album")).unwrap();
    let wav = make_wav(4000);
    std::fs::write(music.join("Seed/Album/01.wav"), &wav).unwrap();
    scan_directory_with_report(&state).await.unwrap();
    let seed_id = database::list_tracks(&state.db).await.unwrap()[0].id;

    // Generate 250 nested tracks across artists/albums
    for a in 0..10 {
        for al in 0..5 {
            let dir = music
                .join(format!("Artist_{a}"))
                .join(format!("Album_{al}"));
            std::fs::create_dir_all(&dir).unwrap();
            for t in 1..=5 {
                let mp3 = make_tagged_mp3(
                    Some(&format!("Song {t}")),
                    Some(&format!("Artist {a}")),
                    Some(&format!("Album {a}-{al}")),
                    Some(&format!("Artist {a}")),
                    Some(&t.to_string()),
                    None,
                    Some("Metal"),
                    true,
                    false,
                );
                std::fs::write(dir.join(format!("{t:02}.mp3")), mp3).unwrap();
            }
        }
    }

    let router = harmonia::api::router().with_state(state.clone());
    let flag = Arc::new(AtomicBool::new(true));
    let f2 = flag.clone();
    let r2 = router.clone();

    let client_task = tokio::spawn(async move {
        let mut max_lat = Duration::ZERO;
        let mut ok_count = 0usize;
        while f2.load(Ordering::Relaxed) {
            let t0 = Instant::now();
            let req = Request::builder()
                .method("GET")
                .uri(&format!("/api/v1/stream/{seed_id}"))
                .header("range", "bytes=0-31")
                .body(Body::empty())
                .unwrap();
            let res = r2.clone().oneshot(req).await.unwrap();
            assert_eq!(res.status(), StatusCode::PARTIAL_CONTENT);
            let _ = to_bytes(res.into_body(), usize::MAX).await.unwrap();

            let req2 = Request::builder()
                .method("GET")
                .uri("/api/v1/tracks")
                .body(Body::empty())
                .unwrap();
            let res2 = r2.clone().oneshot(req2).await.unwrap();
            assert_eq!(res2.status(), StatusCode::OK);
            let _ = to_bytes(res2.into_body(), usize::MAX).await.unwrap();

            max_lat = max_lat.max(t0.elapsed());
            ok_count += 1;
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        (ok_count, max_lat)
    });

    // POST /api/v1/library/scan emits library.updated on change, and does NOT emit on 2nd 0-change scan
    let req_scan = Request::builder()
        .method("POST")
        .uri("/api/v1/library/scan")
        .body(Body::empty())
        .unwrap();
    let res_scan = router.clone().oneshot(req_scan).await.unwrap();
    assert_eq!(res_scan.status(), StatusCode::OK);

    flag.store(false, Ordering::Relaxed);
    let (ok_count, max_lat) = client_task.await.unwrap();
    assert!(ok_count > 0);
    assert!(
        max_lat < Duration::from_secs(2),
        "concurrent stream/tracks latency spiked: {max_lat:?}"
    );

    let ev = tokio::time::timeout(Duration::from_secs(1), sub_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ev.r#type, "library.updated");
    let rev_after_first = ev.revision;

    // 2nd unchanged scan must NOT emit duplicate library.updated or advance revision
    let req_scan2 = Request::builder()
        .method("POST")
        .uri("/api/v1/library/scan")
        .body(Body::empty())
        .unwrap();
    let res_scan2 = router.oneshot(req_scan2).await.unwrap();
    assert_eq!(res_scan2.status(), StatusCode::OK);
    let dup_ev = tokio::time::timeout(Duration::from_millis(150), sub_rx.recv()).await;
    assert!(
        dup_ev.is_err(),
        "unchanged scan must not spam WebSocket library.updated"
    );
    assert_eq!(
        database::get_revision(&state.db).await.unwrap(),
        rev_after_first
    );

    pool.close().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_watcher_defers_locked_incomplete_file_and_auto_imports_on_completion() {
    let root = std::env::temp_dir().join(format!("harmonia-live-watch-{}", uuid::Uuid::new_v4()));
    for d in ["music", "data", "cache", "logs"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    let db = root.join("data").join("test.db");
    std::fs::write(
        root.join("config.toml"),
        format!(
            "[server]\nhost = \"127.0.0.1\"\nport = 8080\n\n\
             [paths]\nmusic_dir = \"{}\"\ndata_dir = \"{}\"\ncache_dir = \"{}\"\nlogs_dir = \"{}\"\n\n\
             [database]\npath = \"{}\"\n\n[sync]\nrevision_table = \"library_revision\"\n\n\
             [scanner]\ndebounce_ms = 100\nretry_delay_ms = 250\n",
            esc(&root.join("music")),
            esc(&root.join("data")),
            esc(&root.join("cache")),
            esc(&root.join("logs")),
            esc(&db),
        ),
    )
    .unwrap();
    let cfg = Config::load(&root.join("config.toml")).unwrap();
    let pool = database::connect_pool(&db).await.unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    let state = Arc::new(AppState::new(cfg, pool.clone()));
    let mut rx = state.sync.subscribe();

    harmonia::storage::watcher::start(state.clone());
    tokio::time::sleep(Duration::from_millis(120)).await;

    let album_dir = root
        .join("music")
        .join("WatcherArtist")
        .join("WatcherAlbum");
    std::fs::create_dir_all(&album_dir).unwrap();
    let target = album_dir.join("01 - Live Copied.mp3");

    // 1. Write 0-byte placeholder and hold for 350ms (> debounce): must NOT be imported yet
    std::fs::write(&target, b"").unwrap();
    tokio::time::sleep(Duration::from_millis(350)).await;
    assert_eq!(
        database::list_tracks(&state.db).await.unwrap().len(),
        0,
        "incomplete 0-byte copy must stay deferred"
    );

    // 2. Finish writing complete tagged MP3 without manual restart or /scan; watcher retry auto-imports it
    let mp3 = make_tagged_mp3(
        Some("Live Copied"),
        Some("WatcherArtist"),
        Some("WatcherAlbum"),
        Some("WatcherArtist"),
        Some("1"),
        None,
        Some("Rock"),
        true,
        false,
    );
    std::fs::write(&target, mp3).unwrap();

    let ev = tokio::time::timeout(Duration::from_secs(4), rx.recv())
        .await
        .expect("watcher retry should emit library.updated without manual scan")
        .unwrap();
    assert_eq!(ev.r#type, "library.updated");

    let tracks = database::list_tracks(&state.db).await.unwrap();
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].title, "Live Copied");
    assert!(tracks[0].duration_ms > 500);

    pool.close().await;
    let _ = std::fs::remove_dir_all(&root);
}
