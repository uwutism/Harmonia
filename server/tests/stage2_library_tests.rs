use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use harmonia::config::Config;
use harmonia::database;
use harmonia::state::AppState;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tower::ServiceExt;

fn esc(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

async fn setup_env() -> (Arc<AppState>, PathBuf, sqlx::SqlitePool) {
    let root = std::env::temp_dir().join(format!("harmonia-stage2-{}", uuid::Uuid::new_v4()));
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

fn app(state: &Arc<AppState>) -> axum::Router {
    harmonia::api::router().with_state(state.clone())
}

async fn api_json(
    state: &Arc<AppState>,
    method: &str,
    uri: &str,
    body: Option<serde_json::Value>,
) -> (StatusCode, Vec<u8>) {
    let mut b = Request::builder().method(method).uri(uri);
    let payload = match body {
        Some(v) => {
            b = b.header("content-type", "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    let req = b.body(payload).unwrap();
    let res = app(state).oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = to_bytes(res.into_body(), 4 * 1024 * 1024).await.unwrap();
    (status, bytes.to_vec())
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

#[tokio::test]
async fn task5_library_folder_validation_persistence_and_non_destructive_switch() {
    let (state, root, pool) = setup_env().await;

    let initial_music = root.join("music");
    let album_a = initial_music.join("Artist A").join("Album A");
    std::fs::create_dir_all(&album_a).unwrap();
    std::fs::write(album_a.join("01 First.wav"), make_wav(8000)).unwrap();

    // 1. Scan initial folder
    let (st, _) = api_json(&state, "POST", "/api/v1/library/scan", None).await;
    assert_eq!(st, StatusCode::OK);
    let tracks_before = database::list_tracks(&pool).await.unwrap();
    assert_eq!(tracks_before.len(), 1);

    let (st, raw) = api_json(&state, "GET", "/api/v1/library/folder", None).await;
    assert_eq!(st, StatusCode::OK);
    let folder_info: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(folder_info["pending_scan"], false);
    assert!(folder_info["indexed_dir"]
        .as_str()
        .unwrap()
        .ends_with("music"));

    // 2. Reject invalid paths: empty, non-existent, regular file, Harmonia data dir
    let (st_empty, _) = api_json(
        &state,
        "PUT",
        "/api/v1/library/folder",
        Some(serde_json::json!({ "path": "   " })),
    )
    .await;
    assert_eq!(st_empty, StatusCode::BAD_REQUEST);

    let (st_missing, _) = api_json(
        &state,
        "PUT",
        "/api/v1/library/folder",
        Some(serde_json::json!({ "path": root.join("does_not_exist").to_string_lossy() })),
    )
    .await;
    assert_eq!(st_missing, StatusCode::BAD_REQUEST);

    let file_path = root.join("not_a_dir.txt");
    std::fs::write(&file_path, b"hello").unwrap();
    let (st_file, _) = api_json(
        &state,
        "PUT",
        "/api/v1/library/folder",
        Some(serde_json::json!({ "path": file_path.to_string_lossy() })),
    )
    .await;
    assert_eq!(st_file, StatusCode::BAD_REQUEST);

    let (st_data, _) = api_json(
        &state,
        "PUT",
        "/api/v1/library/folder",
        Some(serde_json::json!({ "path": root.join("data").to_string_lossy() })),
    )
    .await;
    assert_eq!(st_data, StatusCode::BAD_REQUEST);

    // 3. Switch to valid new folder — MUST stay non-destructive until explicit rescan!
    let alt_music = root.join("alt_music");
    let album_b = alt_music.join("Artist B").join("Album B");
    std::fs::create_dir_all(&album_b).unwrap();
    std::fs::write(album_b.join("01 Second.wav"), make_wav(8000)).unwrap();

    let (st_set, raw_set) = api_json(
        &state,
        "PUT",
        "/api/v1/library/folder",
        Some(serde_json::json!({ "path": alt_music.to_string_lossy() })),
    )
    .await;
    assert_eq!(st_set, StatusCode::OK);
    let set_info: serde_json::Value = serde_json::from_slice(&raw_set).unwrap();
    assert_eq!(set_info["pending_scan"], true);
    assert!(set_info["selected_dir"]
        .as_str()
        .unwrap()
        .ends_with("alt_music"));
    assert!(set_info["indexed_dir"].as_str().unwrap().ends_with("music"));

    // Catalog stays untouched until scan is triggered
    let tracks_still_there = database::list_tracks(&pool).await.unwrap();
    assert_eq!(tracks_still_there.len(), 1);
    assert_eq!(tracks_still_there[0].id, tracks_before[0].id);

    // 4. Persisted folder configuration survives simulated server restart via load_persisted_music_dir()
    let cfg_restarted = Config::load(&root.join("config.toml")).unwrap();
    let restarted_state = Arc::new(AppState::new(cfg_restarted, pool.clone()));
    restarted_state.load_persisted_music_dir().await;
    assert!(restarted_state
        .music_dir()
        .to_string_lossy()
        .ends_with("alt_music"));

    let _ = std::fs::remove_dir_all(&root);
}

fn build_tagged_mp3(title: &str, artist: &str, album: &str, year: Option<&str>) -> Vec<u8> {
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

    let mut body = Vec::new();
    body.extend_from_slice(&id3_text(b"TIT2", title));
    body.extend_from_slice(&id3_text(b"TPE1", artist));
    body.extend_from_slice(&id3_text(b"TALB", album));
    if let Some(y) = year {
        body.extend_from_slice(&id3_text(b"TDRC", y));
    }
    let tag_len = body.len() as u32;
    let ss = [
        ((tag_len >> 21) & 0x7f) as u8,
        ((tag_len >> 14) & 0x7f) as u8,
        ((tag_len >> 7) & 0x7f) as u8,
        (tag_len & 0x7f) as u8,
    ];
    let mut out = Vec::new();
    out.extend_from_slice(b"ID3\x04\x00\x00");
    out.extend_from_slice(&ss);
    out.extend_from_slice(&body);
    for _ in 0..8 {
        out.extend_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
        out.extend_from_slice(&[0u8; 413]);
    }
    out
}

#[tokio::test]
async fn task6_reconciles_moves_renames_deletions_metadata_and_preserves_playlists() {
    let (state, root, pool) = setup_env().await;
    let mut ws_rx = state.sync.subscribe();

    let music = root.join("music");
    let alb_a1 = music.join("Artist A").join("Vol. 1");
    let alb_a2 = music.join("Artist A").join("Album Two");
    let alb_b1 = music.join("Artist B").join("Solo Album");
    for d in [&alb_a1, &alb_a2, &alb_b1] {
        std::fs::create_dir_all(d).unwrap();
    }

    let t1_path = alb_a1.join("01 Dawn.mp3");
    let t2_path = alb_a1.join("02 Noon.wav");
    let t3_path = alb_a2.join("01 Dusk.wav");
    let t4_path = alb_b1.join("01 Solo.wav");
    std::fs::write(
        &t1_path,
        build_tagged_mp3("Dawn", "Artist A", "Vol. 1", Some("2020")),
    )
    .unwrap();
    std::fs::write(&t2_path, make_wav(8000)).unwrap();
    std::fs::write(&t3_path, make_wav(9000)).unwrap();
    std::fs::write(&t4_path, make_wav(10000)).unwrap();

    // 1. Initial scan imports all 4 tracks
    let res1 = harmonia::storage::scanner::scan_directory_with_report(&state)
        .await
        .unwrap();
    assert_eq!(res1.result.tracks_added, 4);

    // Create a user playlist referencing t1 (will be moved) and t4 (will be deleted)
    let tracks_init = database::list_tracks(&pool).await.unwrap();
    let t1_id = tracks_init
        .iter()
        .find(|t| t.file_path.ends_with("01 Dawn.mp3"))
        .unwrap()
        .id;
    let t4_id = tracks_init
        .iter()
        .find(|t| t.file_path.ends_with("01 Solo.wav"))
        .unwrap()
        .id;

    let pl = database::create_playlist(&pool, "Favorites", Some("Keep forever"))
        .await
        .unwrap();
    database::add_track_to_playlist(&pool, &pl.id.into_uuid(), &t1_id.into_uuid())
        .await
        .unwrap();
    database::add_track_to_playlist(&pool, &pl.id.into_uuid(), &t4_id.into_uuid())
        .await
        .unwrap();

    // 2. Move & rename file t1 (`Vol. 1/01 Dawn.mp3` -> `Vol. 1/Renamed Dawn.mp3`)
    //    AND rename entire directory `Vol. 1` (contains a dot!) -> `Vol. 1 Remastered`
    let moved_t1_in_v1 = alb_a1.join("01 Dawn Renamed.mp3");
    std::fs::rename(&t1_path, &moved_t1_in_v1).unwrap();
    let alb_a1_renamed = music.join("Artist A").join("Vol. 1 Remastered");
    std::fs::rename(&alb_a1, &alb_a1_renamed).unwrap();

    // Also delete t4 + its entire Artist B directory
    std::fs::remove_dir_all(music.join("Artist B")).unwrap();

    // Verify watcher classifier recognizes dot-containing folder rename/remove events!
    let ev_dot_dir = notify::Event::new(notify::EventKind::Modify(
        notify::event::ModifyKind::Name(notify::event::RenameMode::Both),
    ))
    .add_path(alb_a1.clone())
    .add_path(alb_a1_renamed.clone());
    assert!(
        matches!(
            harmonia::storage::watcher::classify_notify_event(&ev_dot_dir, &[]),
            Some(harmonia::storage::watcher::WatchSignal::FullRescan)
        ),
        "directory rename with dot in folder name must trigger reconciliation"
    );

    // Trigger watcher-style scan + WS event publish
    harmonia::storage::watcher::run_scan_once(&state).await;

    let ev = tokio::time::timeout(std::time::Duration::from_secs(2), ws_rx.recv())
        .await
        .expect("WS event expected after move+delete")
        .unwrap();
    assert_eq!(ev.r#type, "library.updated");
    assert_eq!(ev.data["tracks_removed"], 1);
    assert!(ev.data["tracks_updated"].as_u64().unwrap() >= 2);

    // Check catalog: t1 MUST keep its exact UUID and new path (zero duplicate row), t4 deleted,
    // Artist B + Solo Album pruned, Artist A preserved!
    let tracks_after = database::list_tracks(&pool).await.unwrap();
    assert_eq!(tracks_after.len(), 3);
    let t1_after = tracks_after
        .iter()
        .find(|t| t.id == t1_id)
        .expect("t1 UUID preserved");
    assert!(t1_after.file_path.contains("Vol. 1 Remastered"));
    assert!(t1_after.file_path.ends_with("01 Dawn Renamed.mp3"));
    assert!(tracks_after.iter().all(|t| t.id != t4_id));

    let artists_after = database::list_artists(&pool).await.unwrap();
    assert!(artists_after.iter().all(|a| a.name != "Artist B"));
    assert!(artists_after.iter().any(|a| a.name == "Artist A"));

    // Check playlist preservation:
    let playlists = database::list_playlists(&pool).await.unwrap();
    assert_eq!(playlists.len(), 1);
    let pl_entries = database::list_playlist_tracks(&pool, &pl.id.into_uuid())
        .await
        .unwrap();
    assert_eq!(pl_entries.len(), 2);
    let entry_moved = pl_entries
        .iter()
        .find(|e| e.track_id == Some(t1_id))
        .expect("moved track stays linked in playlist");
    assert!(entry_moved.is_available);
    let entry_deleted = pl_entries
        .iter()
        .find(|e| e.track_id.is_none())
        .expect("deleted track transitions safely to unavailable placeholder");
    assert!(!entry_deleted.is_available);
    assert_eq!(entry_deleted.fallback_title.as_deref(), Some("Solo"));

    // 3. Modify embedded ID3 metadata on moved t1 and scan again -> updates metadata keeping UUID
    let t1_cur_path = alb_a1_renamed.join("01 Dawn Renamed.mp3");
    let edited_bytes = build_tagged_mp3(
        "Dawn (2026 Edit)",
        "Artist A",
        "Vol. 1 Remastered",
        Some("2026"),
    );
    std::fs::write(&t1_cur_path, &edited_bytes).unwrap();
    harmonia::storage::watcher::run_scan_once(&state).await;

    let t1_edited = database::get_track(&pool, &t1_id.into_uuid())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(t1_edited.title, "Dawn (2026 Edit)");
    assert_eq!(t1_edited.id, t1_id);

    // 4. Delete an entire album directory (`Album Two`) while Artist A keeps `Vol. 1 Remastered`
    std::fs::remove_dir_all(&alb_a2).unwrap();
    harmonia::storage::watcher::run_scan_once(&state).await;
    let albums_after = database::list_albums(&pool).await.unwrap();
    assert!(albums_after.iter().all(|al| al.title != "Album Two"));
    assert!(database::list_artists(&pool)
        .await
        .unwrap()
        .iter()
        .any(|a| a.name == "Artist A"));

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn task6_root_inaccessible_or_empty_folder_and_burst_safety() {
    let (state, root, pool) = setup_env().await;
    let dir = root.join("music").join("BurstBand").join("LP");
    std::fs::create_dir_all(&dir).unwrap();
    for i in 1..=10 {
        std::fs::write(
            dir.join(format!("{:02} Track.wav", i)),
            make_wav(4000 + i * 10),
        )
        .unwrap();
    }
    harmonia::storage::scanner::scan_directory_with_report(&state)
        .await
        .unwrap();
    assert_eq!(database::list_tracks(&pool).await.unwrap().len(), 10);

    // Burst delete half of the files + add 2 new files -> reconciled accurately without duplicates
    for i in 1..=5 {
        std::fs::remove_file(dir.join(format!("{:02} Track.wav", i))).unwrap();
    }
    std::fs::write(dir.join("11 Extra.wav"), make_wav(5555)).unwrap();
    std::fs::write(dir.join("12 Bonus.wav"), make_wav(6666)).unwrap();

    let res_burst = harmonia::storage::scanner::scan_directory_with_report(&state)
        .await
        .unwrap();
    assert_eq!(res_burst.result.tracks_removed, 5);
    assert_eq!(res_burst.result.tracks_added, 2);
    assert_eq!(database::list_tracks(&pool).await.unwrap().len(), 7);

    // If music folder disappears unexpectedly at OS level, scan fails closed and MUST NOT wipe DB!
    let bogus_missing = root.join("unmounted_drive_music");
    state.set_music_dir(bogus_missing);
    let err_res = harmonia::storage::scanner::scan_directory_with_report(&state).await;
    assert!(err_res.is_err());
    assert_eq!(
        database::list_tracks(&pool).await.unwrap().len(),
        7,
        "missing/unreadable root must never falsely purge existing tracks"
    );

    // Switching to another valid folder and confirming scan reconciles cleanly while preserving playlists
    let next_music = root.join("next_music");
    let next_alb = next_music.join("New Artist").join("New Album");
    std::fs::create_dir_all(&next_alb).unwrap();
    std::fs::write(next_alb.join("01 Fresh.wav"), make_wav(4444)).unwrap();
    let pl = database::create_playlist(&pool, "KeepMe", None)
        .await
        .unwrap();
    let old_tid = database::list_tracks(&pool).await.unwrap()[0].id;
    database::add_track_to_playlist(&pool, &pl.id.into_uuid(), &old_tid.into_uuid())
        .await
        .unwrap();

    let (st_put, _) = api_json(
        &state,
        "PUT",
        "/api/v1/library/folder",
        Some(serde_json::json!({ "path": next_music.to_string_lossy() })),
    )
    .await;
    assert_eq!(st_put, StatusCode::OK);
    // Catalog NOT erased yet before user scans
    assert_eq!(database::list_tracks(&pool).await.unwrap().len(), 7);

    // Explicit rescan switches catalog cleanly and preserves playlist cleanly with unavailable marker
    let (st_scan, raw_scan) = api_json(&state, "POST", "/api/v1/library/scan", None).await;
    assert_eq!(st_scan, StatusCode::OK);
    let scan_val: serde_json::Value = serde_json::from_slice(&raw_scan).unwrap();
    assert_eq!(scan_val["tracks_removed"], 7);
    assert_eq!(scan_val["tracks_added"], 1);
    let tracks_new = database::list_tracks(&pool).await.unwrap();
    assert_eq!(tracks_new.len(), 1);
    assert!(tracks_new[0].file_path.ends_with("01 Fresh.wav"));

    let (st_pl, raw_pl) = api_json(
        &state,
        "GET",
        &format!("/api/v1/playlists/{}/tracks", pl.id),
        None,
    )
    .await;
    assert_eq!(st_pl, StatusCode::OK);
    let pl_rows: Vec<serde_json::Value> = serde_json::from_slice(&raw_pl).unwrap();
    assert_eq!(pl_rows.len(), 1);
    assert_eq!(pl_rows[0]["is_available"], false);

    let _ = std::fs::remove_dir_all(&root);
}

async fn wait_scan_idle(state: &Arc<AppState>) -> serde_json::Value {
    for _ in 0..80 {
        let (st, raw) = api_json(state, "GET", "/api/v1/library/scan/status", None).await;
        assert_eq!(st, StatusCode::OK);
        let v: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        if v["active"] == false {
            return v;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("background scan did not settle in time");
}

#[tokio::test]
async fn task7_background_scan_progress_dedup_cancel_error_and_api_responsiveness() {
    let (state, root, pool) = setup_env().await;

    // 1. Empty directory scan completes cleanly via /scan/start
    let (st_empty, _) = api_json(&state, "POST", "/api/v1/library/scan/start", None).await;
    assert!(st_empty == StatusCode::ACCEPTED || st_empty == StatusCode::OK);
    let done_empty = wait_scan_idle(&state).await;
    assert_eq!(done_empty["stage"], "completed");
    assert_eq!(done_empty["files_discovered"], 0);

    // 2. Populate 36 tracks across 3 albums -> start background scan, check concurrent scan rejection,
    //    check API health remains responsive, then cancel cooperatively & verify clean recovery
    let music = root.join("music");
    for alb_idx in 1..=3 {
        let dir = music.join("BigArtist").join(format!("Album {alb_idx}"));
        std::fs::create_dir_all(&dir).unwrap();
        for tr_idx in 1..=12 {
            let path = dir.join(format!("{tr_idx:02} Song {tr_idx}.wav"));
            std::fs::write(&path, make_wav(4000 + alb_idx * 100 + tr_idx)).unwrap();
        }
    }

    let (st_start, _) = api_json(&state, "POST", "/api/v1/library/scan/start", None).await;
    assert_eq!(st_start, StatusCode::ACCEPTED);

    // Immediate concurrent scan request must be gracefully rejected/deduplicated (`already_running: true`)
    let (st_dup, raw_dup) = api_json(&state, "POST", "/api/v1/library/scan/start", None).await;
    assert_eq!(st_dup, StatusCode::OK);
    let dup_json: serde_json::Value = serde_json::from_slice(&raw_dup).unwrap();
    assert_eq!(dup_json["already_running"], true);

    // API endpoints must remain immediately responsive while scan runs in background
    let (st_health, _) = api_json(&state, "GET", "/api/v1/health", None).await;
    assert_eq!(st_health, StatusCode::OK);

    // Request cooperative cancellation while scan runs
    let (st_cancel, _) = api_json(&state, "POST", "/api/v1/library/scan/cancel", None).await;
    assert_eq!(st_cancel, StatusCode::OK);
    let after_cancel = wait_scan_idle(&state).await;
    assert!(
        after_cancel["stage"] == "cancelled" || after_cancel["stage"] == "completed",
        "unexpected final stage: {}",
        after_cancel["stage"]
    );

    // Re-run clean scan after cancel -> imports any remaining tracks accurately and idempotently
    let _ = api_json(&state, "POST", "/api/v1/library/scan/start", None).await;
    let final_done = wait_scan_idle(&state).await;
    assert_eq!(final_done["stage"], "completed");
    assert_eq!(final_done["files_discovered"], 36);
    assert_eq!(final_done["files_processed"], 36);
    assert_eq!(database::list_tracks(&pool).await.unwrap().len(), 36);

    // 3. Repeated idempotent scan produces 0 added/updated/removed
    let _ = api_json(&state, "POST", "/api/v1/library/scan/start", None).await;
    let idem_done = wait_scan_idle(&state).await;
    assert_eq!(idem_done["stage"], "completed");
    assert_eq!(idem_done["tracks_added"], 0);
    assert_eq!(idem_done["tracks_updated"], 0);
    assert_eq!(idem_done["tracks_removed"], 0);

    // 4. Error during background scan preserves previous 36 indexed tracks and sets stage = error
    state.set_music_dir(root.join("vanished_dir"));
    let _ = api_json(&state, "POST", "/api/v1/library/scan/start", None).await;
    let err_done = wait_scan_idle(&state).await;
    assert_eq!(err_done["stage"], "error");
    assert!(!err_done["message"].as_str().unwrap_or("").is_empty());
    assert_eq!(database::list_tracks(&pool).await.unwrap().len(), 36);

    let _ = std::fs::remove_dir_all(&root);
}

fn build_tagged_mp3_with_art(title: &str, artist: &str, album: &str, year: &str) -> Vec<u8> {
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

    let jpeg_stub: &[u8] = &[
        0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, 0x4a, 0x46, 0x49, 0x46, 0xff, 0xd9,
    ];
    let mut apic_payload = Vec::with_capacity(14 + jpeg_stub.len());
    apic_payload.push(0x00);
    apic_payload.extend_from_slice(b"image/jpeg\0");
    apic_payload.push(0x03);
    apic_payload.push(0x00);
    apic_payload.extend_from_slice(jpeg_stub);
    let mut apic_frame = Vec::with_capacity(10 + apic_payload.len());
    apic_frame.extend_from_slice(b"APIC");
    apic_frame.extend_from_slice(&(apic_payload.len() as u32).to_be_bytes());
    apic_frame.extend_from_slice(&[0, 0]);
    apic_frame.extend_from_slice(&apic_payload);

    let mut body = Vec::new();
    body.extend_from_slice(&id3_text(b"TIT2", title));
    body.extend_from_slice(&id3_text(b"TPE1", artist));
    body.extend_from_slice(&id3_text(b"TALB", album));
    body.extend_from_slice(&id3_text(b"TDRC", year));
    body.extend_from_slice(&apic_frame);
    let tag_len = body.len() as u32;
    let ss = [
        ((tag_len >> 21) & 0x7f) as u8,
        ((tag_len >> 14) & 0x7f) as u8,
        ((tag_len >> 7) & 0x7f) as u8,
        (tag_len & 0x7f) as u8,
    ];
    let mut out = Vec::new();
    out.extend_from_slice(b"ID3\x04\x00\x00");
    out.extend_from_slice(&ss);
    out.extend_from_slice(&body);
    for _ in 0..8 {
        out.extend_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
        out.extend_from_slice(&[0u8; 413]);
    }
    out
}

#[tokio::test]
async fn task8_metadata_edit_separates_db_only_and_confirmed_atomic_file_tag_write() {
    let (state, root, pool) = setup_env().await;
    let mut ws_rx = state.sync.subscribe();

    let music = root.join("music").join("Кино").join("Группа крови");
    std::fs::create_dir_all(&music).unwrap();
    let mp3_path = music.join("01 Кровь.mp3");
    let orig_bytes = build_tagged_mp3_with_art("Группа крови", "Кино", "Группа крови", "1988");
    std::fs::write(&mp3_path, &orig_bytes).unwrap();

    harmonia::storage::scanner::scan_directory_with_report(&state)
        .await
        .unwrap();
    let tracks = database::list_tracks(&pool).await.unwrap();
    let track_id = tracks
        .iter()
        .find(|t| t.file_path.ends_with("01 Кровь.mp3"))
        .unwrap()
        .id;

    // 1. DB-only edit updates DB + WS without modifying source file bytes
    let (st_db, raw_db) = api_json(
        &state,
        "PUT",
        &format!("/api/v1/tracks/{track_id}/metadata"),
        Some(serde_json::json!({
            "title": "Группа крови (Remaster)",
            "artists": ["Кино", "Guest Featuring"],
            "album": "Группа крови (Deluxe)",
            "year": 1990,
            "genre": "Post-Punk",
            "write_source_file": false
        })),
    )
    .await;
    assert_eq!(st_db, StatusCode::OK);
    let res_db: serde_json::Value = serde_json::from_slice(&raw_db).unwrap();
    assert_eq!(res_db["db_updated"], true);
    assert_eq!(res_db["file_written"], false);
    assert!(res_db["backup_path"].is_null());
    assert_eq!(res_db["track"]["title"], "Группа крови (Remaster)");
    assert_eq!(res_db["track"]["artists"][0]["name"], "Кино");
    assert_eq!(res_db["track"]["artists"][1]["name"], "Guest Featuring");
    assert_eq!(res_db["track"]["genres"][0], "Post-Punk");
    assert_eq!(std::fs::read(&mp3_path).unwrap(), orig_bytes);

    let ws_ev = tokio::time::timeout(std::time::Duration::from_secs(2), ws_rx.recv())
        .await
        .expect("WS track.updated expected")
        .unwrap();
    assert_eq!(ws_ev.r#type, "track.updated");
    assert_eq!(ws_ev.data["file_written"], false);

    // 2. Confirmed source audio file tag write: saves backup under data/metadata_backups,
    //    writes tags atomically preserving APIC artwork, re-scan stays idempotent
    let (st_file, raw_file) = api_json(
        &state,
        "PUT",
        &format!("/api/v1/tracks/{track_id}/metadata"),
        Some(serde_json::json!({
            "title": "Звезда по имени Солнце",
            "artists": ["Кино", "Guest Two"],
            "album": "Звезда",
            "year": 1989,
            "genre": "Rock",
            "write_source_file": true
        })),
    )
    .await;
    assert_eq!(
        st_file,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&raw_file)
    );
    let res_file: serde_json::Value = serde_json::from_slice(&raw_file).unwrap();
    assert_eq!(res_file["db_updated"], true);
    assert_eq!(res_file["file_written"], true);
    let backup_path_str = res_file["backup_path"].as_str().unwrap();
    assert!(backup_path_str.contains("metadata_backups"));
    assert_eq!(std::fs::read(backup_path_str).unwrap(), orig_bytes);
    // Zero backup files in music directory
    assert!(!music.join("01 Кровь.mp3.bak").exists());

    let probed = harmonia::metadata::extractor::extract_with_options(
        &mp3_path,
        harmonia::metadata::extractor::ProbeOptions { read_artwork: true },
    );
    assert_eq!(probed.title.as_deref(), Some("Звезда по имени Солнце"));
    assert_eq!(probed.album.as_deref(), Some("Звезда"));
    assert_eq!(probed.artist.as_deref(), Some("Кино, Guest Two"));
    assert_eq!(probed.genre.as_deref(), Some("Rock"));
    assert!(
        probed.artwork.is_some(),
        "embedded cover artwork must be preserved"
    );

    // Re-scan after write stays completely idempotent with 0 extra changes or duplicates
    let rescan = harmonia::storage::scanner::scan_directory(&state)
        .await
        .unwrap();
    assert_eq!(rescan.tracks_added, 0);
    assert_eq!(rescan.tracks_updated, 0);

    // 3. Failure modes fail closed cleanly without modifying DB:
    //    (a) Corrupt file fails cleanly on write_source_file=true
    let corrupt_path = music.join("02 Broken.mp3");
    std::fs::write(&corrupt_path, b"not_a_real_mp3_header_bytes").unwrap();
    harmonia::storage::scanner::scan_directory(&state)
        .await
        .unwrap();
    let corrupt_id = database::list_tracks(&pool)
        .await
        .unwrap()
        .into_iter()
        .find(|t| t.file_path.ends_with("02 Broken.mp3"))
        .unwrap()
        .id;
    let (st_corrupt, _) = api_json(
        &state,
        "PUT",
        &format!("/api/v1/tracks/{corrupt_id}/metadata"),
        Some(serde_json::json!({
            "title": "Should Fail",
            "artists": ["Nobody"],
            "album": "None",
            "year": 2020,
            "genre": "Pop",
            "write_source_file": true
        })),
    )
    .await;
    assert_eq!(st_corrupt, StatusCode::UNPROCESSABLE_ENTITY);
    let corrupt_after = database::get_track(&pool, &corrupt_id.into_uuid())
        .await
        .unwrap()
        .unwrap();
    assert_ne!(corrupt_after.title, "Should Fail");

    //    (b) Read-only file fails cleanly without overwriting original or DB
    let mut perms = std::fs::metadata(&mp3_path).unwrap().permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&mp3_path, perms).unwrap();
    let (st_ro, _) = api_json(
        &state,
        "PUT",
        &format!("/api/v1/tracks/{track_id}/metadata"),
        Some(serde_json::json!({
            "title": "Blocked ReadOnly",
            "artists": ["Кино"],
            "album": "Звезда",
            "year": 1989,
            "write_source_file": true
        })),
    )
    .await;
    assert_eq!(st_ro, StatusCode::UNPROCESSABLE_ENTITY);
    let mut perms_rw = std::fs::metadata(&mp3_path).unwrap().permissions();
    perms_rw.set_readonly(false);
    std::fs::set_permissions(&mp3_path, perms_rw).unwrap();
    let track_still_ok = database::get_track(&pool, &track_id.into_uuid())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(track_still_ok.title, "Звезда по имени Солнце");

    //    (c) Invalid year returns 400 Bad Request
    let (st_bad_year, _) = api_json(
        &state,
        "PUT",
        &format!("/api/v1/tracks/{track_id}/metadata"),
        Some(serde_json::json!({
            "title": "Bad Year",
            "artists": ["Кино"],
            "album": "Звезда",
            "year": 1200,
            "write_source_file": false
        })),
    )
    .await;
    assert_eq!(st_bad_year, StatusCode::BAD_REQUEST);

    let _ = std::fs::remove_dir_all(&root);
}

fn pct_encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

#[tokio::test]
async fn task9_entity_aware_catalog_search_ranks_artists_albums_and_tracks() {
    let (state, root, pool) = setup_env().await;

    let kino_dir = root.join("music").join("Кино").join("Звезда");
    let collab_dir = root.join("music").join("Bjork").join("Post");
    let don_dir = root.join("music").join("AC_DC").join("Back In Black");
    std::fs::create_dir_all(&kino_dir).unwrap();
    std::fs::create_dir_all(&collab_dir).unwrap();
    std::fs::create_dir_all(&don_dir).unwrap();

    // Seed tracks via scanner, then enrich with multi-artist / diacritic / punctuation metadata
    std::fs::write(
        kino_dir.join("01 Zvezda.mp3"),
        build_tagged_mp3_with_art("Группа крови", "Кино", "Группа крови", "1988"),
    )
    .unwrap();
    std::fs::write(
        kino_dir.join("02 Elka.mp3"),
        build_tagged_mp3_with_art("Ёлка на горе", "Кино", "Группа крови", "1988"),
    )
    .unwrap();
    std::fs::write(
        collab_dir.join("01 Hyper.mp3"),
        build_tagged_mp3_with_art("Hyperballad", "Björk", "Post", "1995"),
    )
    .unwrap();
    std::fs::write(
        don_dir.join("01 Dont.mp3"),
        build_tagged_mp3_with_art("Don't Stop Believin'", "AC/DC", "Back In Black", "1980"),
    )
    .unwrap();

    harmonia::storage::scanner::scan_directory_with_report(&state)
        .await
        .unwrap();

    // Add a featured credit ("Guest Feat") onto Hyperballad without matching album title/artist
    let tracks = database::list_tracks(&pool).await.unwrap();
    let hyper_id = tracks.iter().find(|t| t.title == "Hyperballad").unwrap().id;
    let (st_meta, _) = api_json(
        &state,
        "PUT",
        &format!("/api/v1/tracks/{hyper_id}/metadata"),
        Some(serde_json::json!({
            "title": "Hyperballad",
            "artists": ["Björk", "Guest Feat"],
            "album": "Post",
            "year": 1995,
            "genre": "Electronic",
            "write_source_file": false
        })),
    )
    .await;
    assert_eq!(st_meta, StatusCode::OK);

    // 1. Exact/strong album query -> typed best result is Album ("Post")
    let (st, raw) = api_json(
        &state,
        "GET",
        &format!("/api/v1/search/catalog?q={}", pct_encode_query("Post")),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let r_post: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(r_post["best"]["kind"], "album");
    assert_eq!(r_post["best"]["item"]["title"], "Post");
    assert_eq!(r_post["albums"][0]["title"], "Post");

    // 2. Diacritic-insensitive artist query ("bjork") -> matches "Björk", typed best Artist
    let (st, raw) = api_json(
        &state,
        "GET",
        &format!("/api/v1/search/catalog?q={}", pct_encode_query("bjork")),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let r_bjork: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(r_bjork["best"]["kind"], "artist");
    assert_eq!(r_bjork["best"]["item"]["name"], "Björk");
    assert!(!r_bjork["albums"].as_array().unwrap().is_empty());
    assert!(!r_bjork["tracks"].as_array().unwrap().is_empty());

    // 3. Cyrillic ё/е equivalence + track best match ("елка")
    let (st, raw) = api_json(
        &state,
        "GET",
        &format!("/api/v1/search/catalog?q={}", pct_encode_query("елка")),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let r_elka: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(r_elka["best"]["kind"], "track");
    assert_eq!(r_elka["best"]["item"]["title"], "Ёлка на горе");

    // 4. Punctuation-insensitive search ("dont stop") finds "Don't Stop Believin'"
    let (st, raw) = api_json(
        &state,
        "GET",
        &format!("/api/v1/search/catalog?q={}", pct_encode_query("dont stop")),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let r_dont: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(r_dont["best"]["kind"], "track");
    assert_eq!(r_dont["tracks"][0]["title"], "Don't Stop Believin'");

    // 5. Featured credited artist search finds collaboration track + credited artist
    let (st, raw) = api_json(
        &state,
        "GET",
        &format!(
            "/api/v1/search/catalog?q={}",
            pct_encode_query("guest feat")
        ),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let r_guest: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(r_guest["best"]["kind"], "artist");
    assert_eq!(r_guest["tracks"][0]["title"], "Hyperballad");

    // 6. Empty/whitespace query returns empty results cleanly
    let (st, raw) = api_json(&state, "GET", "/api/v1/search/catalog?q=%20%20", None).await;
    assert_eq!(st, StatusCode::OK);
    let r_empty: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert!(r_empty["best"].is_null());
    assert!(r_empty["artists"].as_array().unwrap().is_empty());
    assert!(r_empty["albums"].as_array().unwrap().is_empty());
    assert!(r_empty["tracks"].as_array().unwrap().is_empty());

    let _ = std::fs::remove_dir_all(&root);
}
