#![cfg(feature = "lite")]

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use harmonia_android::bridge::{self, SafScanEvent};
use harmonia_android::lite_library::{
    build_catalog_from_saf, load_catalog, load_folder_state, load_recently_played,
    record_recently_played, save_catalog, save_folder_state, LiteFolderState, LitePlaylistStore,
    SafTrackInput,
};
use harmonia_android::playback::{
    lite_track_uri, register_lite_track_uris, resolve_platform_play_target, PlayableTrack,
};
use harmonia_android::{build_headless_controller, AppConfig};

fn temp_test_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("harmonia_lite_int_{}_{}", label, nanos));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn saf_catalog_building_and_kotlin_camelcase_json() {
    let dir = temp_test_dir("saf_cat");
    let kotlin_json = r#"[
        {
            "uri": "content://com.android.externalstorage.documents/tree/primary%3AMusic/document/10",
            "title": "Midnight City",
            "artist": "M83 feat. Guest Artist",
            "album": "Hurry Up, We're Dreaming",
            "albumArtist": "M83",
            "genre": "Electronic",
            "year": 2011,
            "trackNumber": 1,
            "discNumber": 1,
            "durationMs": 243000,
            "size": 31457280,
            "mimeType": "audio/flac",
            "artworkPath": null
        }
    ]"#;

    let inputs: Vec<SafTrackInput> = serde_json::from_str(kotlin_json).expect("parse kotlin json");
    let catalog = build_catalog_from_saf(
        "content://com.android.externalstorage.documents/tree/primary%3AMusic",
        "Music",
        inputs,
    );

    assert_eq!(catalog.artists.len(), 2);
    assert_eq!(catalog.albums.len(), 1);
    assert_eq!(catalog.tracks.len(), 1);
    assert_eq!(catalog.tracks[0].file_format, "flac");
    assert_eq!(
        catalog.tracks[0].file_path,
        "content://com.android.externalstorage.documents/tree/primary%3AMusic/document/10"
    );

    save_catalog(&dir, &catalog).unwrap();
    let reloaded = load_catalog(&dir).unwrap().unwrap();
    assert_eq!(reloaded, catalog);

    let folder = LiteFolderState {
        tree_uri: catalog.tree_uri.clone(),
        folder_name: catalog.folder_name.clone(),
        last_scanned_at: Some(catalog.scanned_at.clone()),
        track_count: catalog.tracks.len(),
    };
    save_folder_state(&dir, &folder).unwrap();
    assert_eq!(load_folder_state(&dir).unwrap().unwrap(), folder);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn saf_revoked_permission_error_preserves_existing_catalog_and_state() {
    let dir = temp_test_dir("revoked");
    let ctrl = build_headless_controller(AppConfig::for_host_preview(dir.clone()))
        .expect("build headless lite controller");

    // Seed an existing catalog first
    let existing = build_catalog_from_saf(
        "content://tree/music",
        "Music",
        vec![SafTrackInput {
            uri: "content://tree/music/doc/1".into(),
            display_name: "song.mp3".into(),
            title: Some("Saved Song".into()),
            artist: Some("Artist".into()),
            album: Some("Album".into()),
            album_artist: None,
            genre: None,
            year: Some(2023),
            track_number: Some(1),
            disc_number: Some(1),
            duration_ms: 120_000,
            file_size: 4096,
            file_format: Some("mp3".into()),
            artwork_cache_path: None,
        }],
    );
    save_catalog(&dir.join("data"), &existing).unwrap();
    {
        let mut st = ctrl.state.lock().unwrap();
        st.artists = existing.artists.clone();
        st.albums = existing.albums.clone();
        st.tracks = existing.tracks.clone();
    }

    // Deliver a revoked SAF permission error event
    ctrl.handle_saf_scan_event(SafScanEvent::Error(
        "Folder permission revoked by system".into(),
    ));

    // Existing catalog and persisted file remain intact
    let st = ctrl.state.lock().unwrap();
    assert_eq!(st.tracks.len(), 1);
    assert_eq!(st.tracks[0].title, "Saved Song");
    assert!(load_catalog(&dir.join("data")).unwrap().is_some());

    // Verify bridge event hub also forwards SafScanEvent::Error cleanly
    let received = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let rec_clone = received.clone();
    bridge::set_saf_scan_callback(Box::new(move |ev| {
        rec_clone.lock().unwrap().push(ev);
    }));
    bridge::dispatch_saf_scan_event(SafScanEvent::Error("Permission denied".into()));
    assert_eq!(
        *received.lock().unwrap(),
        vec![SafScanEvent::Error("Permission denied".into())]
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn playlist_and_recents_persistence_across_reload() {
    let dir = temp_test_dir("pl_recents");
    let catalog = build_catalog_from_saf(
        "content://tree/music",
        "Music",
        vec![SafTrackInput {
            uri: "content://tree/music/doc/1".into(),
            display_name: "01.flac".into(),
            title: Some("Track One".into()),
            artist: Some("Artist One".into()),
            album: Some("Album One".into()),
            album_artist: None,
            genre: None,
            year: None,
            track_number: Some(1),
            disc_number: Some(1),
            duration_ms: 180_000,
            file_size: 1000,
            file_format: Some("flac".into()),
            artwork_cache_path: None,
        }],
    );
    let track_id = catalog.tracks[0].id;

    let mut store = LitePlaylistStore::load_playlists(&dir).unwrap();
    let pl = store.create_playlist("Offline Mix", None).unwrap();
    store
        .add_track(pl.id, track_id, Some("Track One".into()), None, None)
        .unwrap();
    store.save_playlists(&dir).unwrap();

    let reloaded = LitePlaylistStore::load_playlists(&dir).unwrap();
    let detail = reloaded.resolve_playlist_detail(pl.id, &catalog).unwrap();
    assert_eq!(detail.playlist.name, "Offline Mix");
    assert_eq!(detail.tracks.len(), 1);
    assert_eq!(detail.tracks[0].track_id, Some(track_id));

    record_recently_played(&dir, track_id, 20).unwrap();
    assert_eq!(load_recently_played(&dir).unwrap(), vec![track_id]);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn lite_playback_dispatches_content_uri_without_server_token() {
    let track = PlayableTrack {
        id: "t-lite-1".into(),
        title: "Local Song".into(),
        artist: "Local Artist".into(),
        album: "Local Album".into(),
        album_id: "a-lite-1".into(),
        artist_id: "ar-lite-1".into(),
        duration_ms: 150_000,
        file_format: "flac".into(),
    };
    let content_uri =
        "content://com.android.externalstorage.documents/tree/primary%3AMusic/document/42";
    register_lite_track_uris(vec![(track.id.clone(), content_uri.to_string())]);
    assert_eq!(lite_track_uri(&track.id).as_deref(), Some(content_uri));

    let (stream_url, token, art_url) =
        resolve_platform_play_target("http://192.168.1.10:8080", "secret-token", &track, None);
    assert_eq!(stream_url, content_uri);
    assert!(token.is_empty());
    assert!(art_url.is_empty());
}

#[test]
fn lite_headless_controller_disables_sync_and_credentials() {
    let dir = temp_test_dir("headless_lite");
    let mut cfg = AppConfig::for_host_preview(dir.clone());
    cfg.server_url = Some("http://192.168.1.99:8080".into());
    cfg.token = Some("should-be-ignored".into());
    cfg.enable_sync = true;

    let ctrl = build_headless_controller(cfg).expect("build headless lite controller");
    let st = ctrl.state.lock().unwrap();
    assert!(st.server_url.is_empty());
    assert!(st.bearer_token.is_empty());
    assert!(!st.sync_active.load(std::sync::atomic::Ordering::Relaxed));

    let _ = fs::remove_dir_all(&dir);
}
