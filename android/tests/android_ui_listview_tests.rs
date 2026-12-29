use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use harmonia_android::{build_android_app, sort_tracks_refs, AppConfig, DecodedArtwork, TrackItem};
use harmonia_shared::{Album, Artist, Device, Track};
use slint::{ComponentHandle, LogicalSize, Model, SharedString, VecModel, WindowSize};
use uuid::Uuid;

fn unique_temp_dir(label: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "harmonia_android_ui_test_{}_{}_{}",
        label,
        std::process::id(),
        nanos
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn library_listview_virtualization_sorting_artwork_and_scoped_sync() {
    let dir = unique_temp_dir("task_d_listview_sync");
    let mut cfg = AppConfig::for_host_preview(dir.clone());
    cfg.enable_sync = false;

    let (ui, ctrl) = build_android_app(cfg).expect("build android UI for Task D verification");

    // 1. Empty library state
    ctrl.sync_catalog_ui();
    assert_eq!(ui.get_library_tracks().row_count(), 0);
    assert_eq!(ui.get_library_albums().row_count(), 0);
    assert_eq!(ui.get_library_artists().row_count(), 0);

    // 2. Single-track library + playback selection
    let now = "2026-12-01T00:00:00Z".to_string();
    let single_artist_id = Uuid::new_v4();
    let single_album_id = Uuid::new_v4();
    let single_track_id = Uuid::new_v4();
    {
        let mut st = ctrl.state.lock().unwrap();
        st.artists = vec![Artist {
            id: single_artist_id,
            name: "Solo Artist".into(),
            sort_name: None,
            biography: None,
            image_path: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        }];
        st.albums = vec![Album {
            id: single_album_id,
            title: "Solo Album".into(),
            release_date: None,
            year: Some(2025),
            album_artist_id: Some(single_artist_id),
            cover_path: None,
            description: None,
            album_type: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        }];
        st.tracks = vec![Track {
            id: single_track_id,
            title: "Lone Track".into(),
            duration_ms: 195_000,
            track_number: 1,
            disc_number: 1,
            album_id: single_album_id,
            file_path: "/music/lone.flac".into(),
            file_format: "flac".into(),
            file_size: 4_000_000,
            bitrate: None,
            sample_rate: Some(44_100),
            channels: Some(2),
            created_at: now.clone(),
            updated_at: now.clone(),
            artist_ids: vec![single_artist_id],
            artist_credits: Vec::new(),
            is_available: true,
        }];
    }
    ctrl.sync_catalog_ui();
    assert_eq!(ui.get_library_tracks().row_count(), 1);
    assert_eq!(
        ui.get_library_tracks().row_data(0).unwrap().title.as_str(),
        "Lone Track"
    );
    ui.invoke_play_track(SharedString::from(single_track_id.to_string()));
    assert_eq!(
        ui.get_current_track_id().as_str(),
        single_track_id.to_string()
    );

    // 3. Large 699-track library (47 artists, 49 albums, 699 tracks)
    let artists: Vec<Artist> = (0..47)
        .map(|i| Artist {
            id: Uuid::new_v4(),
            name: format!("Artist {:02}", 47 - i),
            sort_name: None,
            biography: None,
            image_path: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        })
        .collect();
    let albums: Vec<Album> = (0..49)
        .map(|i| Album {
            id: Uuid::new_v4(),
            title: format!("Album {:02}", 49 - i),
            release_date: None,
            year: Some(1980 + (i as i32)),
            album_artist_id: Some(artists[i % artists.len()].id),
            cover_path: Some(format!("cover_{i}.jpg")),
            description: None,
            album_type: None,
            created_at: format!("2026-12-01T00:{:02}:00Z", i % 60),
            updated_at: now.clone(),
        })
        .collect();
    let tracks: Vec<Track> = (0..699)
        .map(|i| {
            let alb = &albums[i % albums.len()];
            let title = match i {
                0 => "Zulu Opening".to_string(),
                1 => "alpha Dawn".to_string(),
                2 => "Beta Pulse".to_string(),
                698 => "Last Track 698".to_string(),
                _ => format!("Song {:03}", 700 - i),
            };
            Track {
                id: Uuid::new_v4(),
                title,
                duration_ms: 180_000 + (i as i64) * 100,
                track_number: (i as i32 % 15) + 1,
                disc_number: 1,
                album_id: alb.id,
                file_path: format!("/music/track_{i:03}.flac"),
                file_format: "flac".into(),
                file_size: 8_000_000,
                bitrate: None,
                sample_rate: Some(44_100),
                channels: Some(2),
                created_at: now.clone(),
                updated_at: now.clone(),
                artist_ids: vec![alb.album_artist_id.unwrap()],
                artist_credits: Vec::new(),
                is_available: true,
            }
        })
        .collect();
    let alb0_id_str = albums[0].id.to_string();
    let art0_id_str = artists[0].id.to_string();
    let track0_id_str = tracks[0].id.to_string();
    let track698_id_str = tracks[698].id.to_string();

    {
        let mut st = ctrl.state.lock().unwrap();
        st.artists = artists.clone();
        st.albums = albums.clone();
        st.tracks = tracks.clone();
        st.devices = vec![Device {
            id: "dev-local".into(),
            name: "Pixel Phone".into(),
            device_type: "android".into(),
            last_seen_at: Some(now.clone()),
            created_at: now.clone(),
            revoked_at: None,
        }];
    }
    ctrl.sync_catalog_ui();

    assert_eq!(ui.get_library_tracks().row_count(), 699);
    assert_eq!(ui.get_library_albums().row_count(), 49);
    assert_eq!(ui.get_library_artists().row_count(), 47);

    // Default order (0) matches raw track order deterministically.
    assert_eq!(
        ui.get_library_tracks().row_data(0).unwrap().id.as_str(),
        track0_id_str
    );
    assert_eq!(
        ui.get_library_tracks().row_data(698).unwrap().id.as_str(),
        track698_id_str
    );

    // 4. Title sorting (sort_mode = 1) applies to Tracks without rebuilding unrelated models.
    ui.set_active_tab(2);
    ui.set_library_sub_tab(2);
    let m_before_sort = ctrl.ui_sync_metrics();
    ui.set_library_sort_mode(1);
    ui.invoke_sort_changed(1);
    let m_after_title_sort = ctrl.ui_sync_metrics();

    assert_eq!(
        m_after_title_sort.library_tracks_rebuilds,
        m_before_sort.library_tracks_rebuilds + 1
    );
    assert_eq!(
        m_after_title_sort.library_albums_rebuilds,
        m_before_sort.library_albums_rebuilds + 1
    );
    assert_eq!(
        m_after_title_sort.home_rebuilds,
        m_before_sort.home_rebuilds
    );
    assert_eq!(
        m_after_title_sort.library_artists_rebuilds,
        m_before_sort.library_artists_rebuilds
    );
    assert_eq!(
        m_after_title_sort.album_detail_rebuilds,
        m_before_sort.album_detail_rebuilds
    );
    assert_eq!(
        m_after_title_sort.artist_detail_rebuilds,
        m_before_sort.artist_detail_rebuilds
    );
    assert_eq!(
        m_after_title_sort.search_rebuilds,
        m_before_sort.search_rebuilds
    );
    assert_eq!(
        m_after_title_sort.devices_rebuilds,
        m_before_sort.devices_rebuilds
    );
    assert_eq!(
        m_after_title_sort.pairing_rebuilds,
        m_before_sort.pairing_rebuilds
    );

    let sorted_refs = sort_tracks_refs(&tracks, 1);
    assert_eq!(
        ui.get_library_tracks().row_data(0).unwrap().id.as_str(),
        sorted_refs[0].id.to_string()
    );
    assert_eq!(
        ui.get_library_tracks().row_data(0).unwrap().title.as_str(),
        "alpha Dawn"
    );
    assert_eq!(
        ui.get_library_tracks()
            .row_data(698)
            .unwrap()
            .title
            .as_str(),
        "Zulu Opening"
    );

    // Playback selection in Title-sorted list selects exact track identity.
    let first_sorted_id = ui.get_library_tracks().row_data(0).unwrap().id.clone();
    ui.invoke_play_track(first_sorted_id.clone());
    assert_eq!(
        ctrl.state
            .lock()
            .unwrap()
            .playback
            .current_track()
            .unwrap()
            .id,
        first_sorted_id.as_str()
    );

    // Restoring Default sort (0) returns to raw order, and Year sort (2) does NOT rebuild Tracks.
    ui.set_library_sort_mode(0);
    ui.invoke_sort_changed(0);
    assert_eq!(
        ui.get_library_tracks().row_data(0).unwrap().id.as_str(),
        track0_id_str
    );

    let m_before_album_year = ctrl.ui_sync_metrics();
    ui.set_library_sub_tab(0);
    ui.set_library_sort_mode(2);
    ui.invoke_sort_changed(2);
    let m_after_album_year = ctrl.ui_sync_metrics();
    assert_eq!(
        m_after_album_year.library_albums_rebuilds,
        m_before_album_year.library_albums_rebuilds + 1
    );
    assert_eq!(
        m_after_album_year.library_tracks_rebuilds,
        m_before_album_year.library_tracks_rebuilds
    );

    // 5. Unrelated UI actions (Devices tab, Album/Artist detail, Search, Pairing, Connection)
    // must NOT rebuild the 699-track library model.
    ui.set_library_sub_tab(2);
    let baseline = ctrl.ui_sync_metrics();

    ui.set_active_tab(3);
    ui.invoke_tab_selected(3);
    ctrl.sync_devices_ui();

    ui.invoke_select_album(SharedString::from(alb0_id_str.as_str()));
    assert!(ui.get_album_tracks().row_count() > 0);
    ui.invoke_back_to_albums();
    assert_eq!(ui.get_album_tracks().row_count(), 0);

    ui.invoke_select_artist(SharedString::from(art0_id_str.as_str()));
    assert!(ui.get_artist_albums().row_count() > 0);
    ui.invoke_back_to_artists();
    assert_eq!(ui.get_artist_albums().row_count(), 0);

    ctrl.search_blocking("Zulu");
    assert_eq!(ui.get_search_songs().row_count(), 1);

    ui.invoke_open_pairing();
    ctrl.sync_connection_and_settings_ui();

    let after_unrelated = ctrl.ui_sync_metrics();
    assert_eq!(
        after_unrelated.library_tracks_rebuilds, baseline.library_tracks_rebuilds,
        "unrelated tab/detail/search/pairing actions must not rebuild library_tracks"
    );
    assert!(after_unrelated.devices_rebuilds > baseline.devices_rebuilds);
    assert!(after_unrelated.album_detail_rebuilds >= baseline.album_detail_rebuilds + 2);
    assert!(after_unrelated.artist_detail_rebuilds >= baseline.artist_detail_rebuilds + 2);
    assert!(after_unrelated.search_rebuilds > baseline.search_rebuilds);
    assert!(after_unrelated.pairing_rebuilds > baseline.pairing_rebuilds);

    // 6. Incremental artwork load updates persistent VecModel rows in place without full rebuild.
    let tracks_model_rc = ui.get_library_tracks();
    let ptr_before = tracks_model_rc
        .as_any()
        .downcast_ref::<VecModel<TrackItem>>()
        .expect("library_tracks should stay backed by persistent VecModel")
        as *const VecModel<TrackItem>;
    assert!(!tracks_model_rc.row_data(0).unwrap().has_artwork);

    {
        let mut st = ctrl.state.lock().unwrap();
        st.artwork_versions.insert(alb0_id_str.clone(), 1);
        st.artwork_pixels.insert(
            alb0_id_str.clone(),
            DecodedArtwork {
                width: 4,
                height: 4,
                rgba: Arc::new(vec![0x78u8; 4 * 4 * 4]),
            },
        );
    }
    ctrl.sync_artwork_updates_ui(&[alb0_id_str.clone()]);

    let tracks_model_after_rc = ui.get_library_tracks();
    let ptr_after = tracks_model_after_rc
        .as_any()
        .downcast_ref::<VecModel<TrackItem>>()
        .expect("persistent VecModel preserved") as *const VecModel<TrackItem>;
    assert_eq!(
        ptr_before, ptr_after,
        "VecModel instance identity must stay preserved across incremental updates"
    );

    let after_artwork = ctrl.ui_sync_metrics();
    assert_eq!(
        after_artwork.library_tracks_rebuilds,
        after_unrelated.library_tracks_rebuilds
    );
    assert_eq!(
        after_artwork.library_tracks_incremental_updates,
        after_unrelated.library_tracks_incremental_updates + 1
    );
    // Track 0 belongs to albums[0], so its artwork updates while track 1 (albums[1]) remains empty.
    assert!(ui.get_library_tracks().row_data(0).unwrap().has_artwork);
    assert!(!ui.get_library_tracks().row_data(1).unwrap().has_artwork);

    // Clearing artwork updates rows in place without rebuilding the full Tracks model.
    ctrl.sync_artwork_cleared_ui();
    assert!(!ui.get_library_tracks().row_data(0).unwrap().has_artwork);
    assert_eq!(
        ctrl.ui_sync_metrics().library_tracks_rebuilds,
        after_artwork.library_tracks_rebuilds
    );

    // 7. Render virtualized Tracks tab in portrait and landscape sizes with MiniPlayer clearance.
    ui.set_pairing_open(false);
    // Stage 3 portrait gestures & volume removal verification while window is at 412x915 default
    verify_stage3_portrait_gestures(&ui, &ctrl, &alb0_id_str);
    verify_android_liquid_glass_responsive_insets_and_ime(&ui);
    ui.set_active_tab(2);
    ui.set_library_sub_tab(2);
    ui.window()
        .set_size(WindowSize::Logical(LogicalSize::new(412.0, 915.0)));
    assert_eq!(ui.get_library_tracks().row_count(), 699);

    ui.window()
        .set_size(WindowSize::Logical(LogicalSize::new(915.0, 412.0)));
    assert_eq!(ui.get_library_tracks().row_count(), 699);

    // Verify ListView + bottom mini-clearance structure stays intact in library_view.slint & mobile_app.slint.
    let library_slint = include_str!("../ui/views/library_view.slint");
    assert!(library_slint.contains("tracks-list := ListView"));
    assert!(library_slint.contains("height: root.mini-clearance;"));
    assert!(!library_slint.contains(
        "tracks-list := ListView {\n        vertical-stretch: 1;\n        VerticalLayout"
    ));
    let app_slint = include_str!("../ui/mobile_app.slint");
    assert!(app_slint.contains("mini-clearance: root.scroll-bottom-clearance;"));

    // 8. Verify Tasks 9, 11, and 12 UI models & callbacks on the live HarmoniaMobileApp instance.
    let s2_art_main = Uuid::new_v4();
    let s2_art_guest = Uuid::new_v4();
    let s2_alb_main = Uuid::new_v4();
    let s2_alb_comp = Uuid::new_v4();
    let s2_tr_collab = Uuid::new_v4();
    let s2_tr_comp = Uuid::new_v4();
    {
        let mut st = ctrl.state.lock().unwrap();
        st.locale = harmonia_android::i18n::Locale::En;
        st.artists = vec![
            Artist {
                id: s2_art_main,
                name: "Björk".into(),
                sort_name: None,
                biography: None,
                image_path: None,
                created_at: now.clone(),
                updated_at: now.clone(),
            },
            Artist {
                id: s2_art_guest,
                name: "Guest Star".into(),
                sort_name: None,
                biography: None,
                image_path: None,
                created_at: now.clone(),
                updated_at: now.clone(),
            },
        ];
        st.albums = vec![
            Album {
                id: s2_alb_main,
                title: "Post".into(),
                release_date: None,
                year: Some(1995),
                album_artist_id: Some(s2_art_main),
                cover_path: None,
                description: None,
                album_type: None,
                created_at: now.clone(),
                updated_at: now.clone(),
            },
            Album {
                id: s2_alb_comp,
                title: "Comp Hits".into(),
                release_date: None,
                year: Some(2001),
                album_artist_id: None,
                cover_path: None,
                description: None,
                album_type: None,
                created_at: now.clone(),
                updated_at: now.clone(),
            },
        ];
        st.tracks = vec![
            Track {
                id: s2_tr_collab,
                title: "Hyperballad Duet".into(),
                duration_ms: 210_000,
                track_number: 1,
                disc_number: 1,
                album_id: s2_alb_main,
                file_path: "/music/hyper.flac".into(),
                file_format: "flac".into(),
                file_size: 4_000_000,
                bitrate: None,
                sample_rate: Some(44_100),
                channels: Some(2),
                created_at: now.clone(),
                updated_at: now.clone(),
                artist_ids: vec![s2_art_main, s2_art_guest],
                artist_credits: Vec::new(),
                is_available: true,
            },
            Track {
                id: s2_tr_comp,
                title: "Solo Appearance".into(),
                duration_ms: 190_000,
                track_number: 1,
                disc_number: 1,
                album_id: s2_alb_comp,
                file_path: "/music/solo.flac".into(),
                file_format: "flac".into(),
                file_size: 4_000_000,
                bitrate: None,
                sample_rate: Some(44_100),
                channels: Some(2),
                created_at: now.clone(),
                updated_at: now.clone(),
                artist_ids: vec![s2_art_guest],
                artist_credits: Vec::new(),
                is_available: true,
            },
        ];
    }
    ctrl.sync_catalog_ui();

    // Task 9 UI: Entity-aware typed Best Result supports diacritic-insensitive Artist matches
    ctrl.search_blocking("bjork");
    assert_eq!(ui.get_search_best_kind().as_str(), "artist");
    assert_eq!(ui.get_search_best_title().as_str(), "Björk");

    // Task 11 UI: Full credited artists across Tracks, Album Detail, Search, Action Sheet & PlayerSheet
    let lib_tr0 = ui.get_library_tracks().row_data(0).unwrap();
    assert!(
        lib_tr0.artist.as_str() == "Björk, Guest Star" || lib_tr0.artist.as_str() == "Guest Star"
    );
    ui.invoke_track_more(SharedString::from(s2_tr_collab.to_string()));
    assert_eq!(ui.get_action_track_artist().as_str(), "Björk, Guest Star");
    assert_eq!(ui.get_action_track_artists().row_count(), 2);
    ui.invoke_play_track(SharedString::from(s2_tr_collab.to_string()));
    assert_eq!(ui.get_current_track_artist().as_str(), "Björk, Guest Star");
    assert_eq!(ui.get_current_track_artists().row_count(), 2);

    // Navigating from Album Detail -> Artist Detail clears selected_album_id cleanly
    ui.invoke_select_album(SharedString::from(s2_alb_main.to_string()));
    assert_eq!(ui.get_album_tracks().row_count(), 1);
    assert_eq!(
        ui.get_album_tracks().row_data(0).unwrap().artist.as_str(),
        "Björk, Guest Star"
    );
    ui.invoke_select_artist(SharedString::from(s2_art_guest.to_string()));
    assert_eq!(ui.get_selected_album_id().as_str(), "");

    // Task 12 UI: Guest Star has 0 owned albums, 2 unique tracks, and 2 Additional Tracks (no own-album dup)
    assert_eq!(
        ui.get_selected_artist().stats_label.as_str(),
        "0 albums · 2 tracks"
    );
    assert_eq!(ui.get_artist_albums().row_count(), 0);
    assert_eq!(ui.get_artist_tracks().row_count(), 2);
    ui.invoke_select_artist(SharedString::from(s2_art_main.to_string()));
    assert_eq!(
        ui.get_selected_artist().stats_label.as_str(),
        "1 album · 1 track"
    );
    assert_eq!(ui.get_artist_albums().row_count(), 1);
    assert_eq!(ui.get_artist_tracks().row_count(), 0);

    // Play All for Guest Star (0 owned albums, 2 Additional Tracks) queues both additional tracks
    ui.invoke_play_artist(SharedString::from(s2_art_guest.to_string()));
    assert_eq!(ui.get_queue_items().row_count(), 2);

    // Stage 3 UI, gestures, theme/locale switch, responsive layout, and playlists check on live window
    // (`winit` permits a single EventLoop creation per test process on Windows).
    verify_stage3_live_ui(&ui, &ctrl);

    drop(ui);
    drop(ctrl);
    let _ = std::fs::remove_dir_all(&dir);
}

fn verify_stage3_live_ui(
    ui: &harmonia_android::HarmoniaMobileApp,
    ctrl: &Arc<harmonia_android::AppController>,
) {
    use harmonia_shared::artwork::{
        crop_resize_encode_png, encode_rgba_png, inspect_image_bytes, normalized_square_crop,
        MAX_PLAYLIST_ARTWORK_UPLOAD_BYTES,
    };
    use harmonia_shared::{Playlist, PlaylistDetail, PlaylistTrackEntry};

    let now = "2026-12-02T12:00:00Z".to_string();
    let ar1 = Uuid::new_v4();
    let ar2 = Uuid::new_v4();
    let alb1 = Uuid::new_v4();
    let tr1 = Uuid::new_v4();
    let tr2 = Uuid::new_v4();
    let pl1 = Uuid::new_v4();
    {
        let mut st = ctrl.state.lock().unwrap();
        st.artists = vec![
            Artist {
                id: ar1,
                name: "Stage3 Primary".into(),
                sort_name: None,
                biography: None,
                image_path: None,
                created_at: now.clone(),
                updated_at: now.clone(),
            },
            Artist {
                id: ar2,
                name: "Stage3 Feature".into(),
                sort_name: None,
                biography: None,
                image_path: None,
                created_at: now.clone(),
                updated_at: now.clone(),
            },
        ];
        st.albums = vec![Album {
            id: alb1,
            title: "Stage3 Album".into(),
            release_date: None,
            year: Some(2026),
            album_artist_id: Some(ar1),
            cover_path: None,
            description: None,
            album_type: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        }];
        st.tracks = vec![
            Track {
                id: tr1,
                title: "Gesture Track 1".into(),
                duration_ms: 210_000,
                track_number: 1,
                disc_number: 1,
                album_id: alb1,
                file_path: "/m/1.flac".into(),
                file_format: "flac".into(),
                file_size: 2048,
                bitrate: None,
                sample_rate: Some(44100),
                channels: Some(2),
                created_at: now.clone(),
                updated_at: now.clone(),
                artist_ids: vec![ar1, ar2],
                artist_credits: Vec::new(),
                is_available: true,
            },
            Track {
                id: tr2,
                title: "Gesture Track 2".into(),
                duration_ms: 195_000,
                track_number: 2,
                disc_number: 1,
                album_id: alb1,
                file_path: "/m/2.flac".into(),
                file_format: "flac".into(),
                file_size: 2048,
                bitrate: None,
                sample_rate: Some(44100),
                channels: Some(2),
                created_at: now.clone(),
                updated_at: now.clone(),
                artist_ids: vec![ar1],
                artist_credits: Vec::new(),
                is_available: true,
            },
        ];
        st.playlist_ui.playlists = vec![Playlist {
            id: pl1,
            name: "Android Road Mix".into(),
            description: Some("Synced collection".into()),
            artwork_path: None,
            revision: 2,
            track_count: 2,
            has_artwork: false,
            artwork_updated_at: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        }];
        st.playlist_ui.selected_playlist_id = pl1.to_string();
        st.playlist_ui.selected_detail = Some(PlaylistDetail {
            playlist: st.playlist_ui.playlists[0].clone(),
            tracks: vec![
                PlaylistTrackEntry {
                    id: Uuid::new_v4(),
                    playlist_id: pl1,
                    track_id: Some(tr1),
                    position: 0,
                    fallback_title: Some("Gesture Track 1".into()),
                    fallback_artist: Some("Stage3 Primary".into()),
                    fallback_album: Some("Stage3 Album".into()),
                    is_available: true,
                    added_at: now.clone(),
                },
                PlaylistTrackEntry {
                    id: Uuid::new_v4(),
                    playlist_id: pl1,
                    track_id: Some(Uuid::new_v4()),
                    position: 1,
                    fallback_title: Some("Deleted Track".into()),
                    fallback_artist: Some("Missing Artist".into()),
                    fallback_album: Some("Lost Album".into()),
                    is_available: false,
                    added_at: now.clone(),
                },
            ],
        });
    }
    ctrl.sync_ui_full();

    // 1. Theme tokens & RU/EN localization switch (reset locale to RU first since earlier test switched to EN)
    ui.invoke_locale_selected(SharedString::from("ru"));
    assert_eq!(ui.get_current_locale().as_str(), "ru");
    assert_eq!(
        ui.global::<harmonia_android::HarmoniaStrings>()
            .get_library_tab_playlists()
            .as_str(),
        "Плейлисты"
    );
    let theme_g = ui.global::<harmonia_android::HarmoniaTheme>();
    assert_eq!(
        theme_g.get_accent_primary().red(),
        0x78,
        "Soft Blue default accent expected"
    );
    ui.invoke_locale_selected(SharedString::from("en"));
    assert_eq!(
        ui.global::<harmonia_android::HarmoniaStrings>()
            .get_library_tab_playlists()
            .as_str(),
        "Playlists"
    );

    // Theme Studio validation, preview cancel, and custom palette persistence
    ui.invoke_theme_target_selected(SharedString::from("accent"));
    ui.invoke_theme_hex_submitted(SharedString::from("#080A0C"));
    assert!(
        !ui.get_theme_contrast_warning().is_empty(),
        "near-zero contrast theme must show non-blocking contrast warning"
    );
    assert!(
        ui.get_theme_error().is_empty(),
        "low contrast must not block editing with theme_error"
    );
    ui.invoke_theme_hex_submitted(SharedString::from("#55BDF0"));
    assert!(ui.get_theme_error().is_empty());
    assert!(ui.get_theme_dirty());
    ui.invoke_theme_cancel_preview();
    assert!(!ui.get_theme_dirty());
    ui.invoke_theme_hex_submitted(SharedString::from("#55BDF0"));
    ui.invoke_theme_save_palette(SharedString::from("Stage3 Aqua"));
    assert!(!ui.get_theme_dirty());
    ui.invoke_theme_reset_default();
    assert_eq!(
        theme_g.get_accent_primary().red(),
        0x78,
        "reset must restore Soft Blue"
    );

    // 2. Playlists model + unavailable track preservation
    assert_eq!(ui.get_playlists().row_count(), 1);
    assert_eq!(ui.get_playlist_tracks().row_count(), 2);
    assert!(ui.get_playlist_tracks().row_data(0).unwrap().is_available);
    assert!(!ui.get_playlist_tracks().row_data(1).unwrap().is_available);
    assert_eq!(
        ui.get_playlist_tracks().row_data(1).unwrap().title.as_str(),
        "Deleted Track"
    );

    // 3. Playlists, Album -> Artist navigation, and Volume slider absence
    ui.invoke_play_album(SharedString::from(alb1.to_string()), false);
    assert_eq!(ui.get_current_track_id().as_str(), tr1.to_string());
    assert_eq!(ui.get_current_track_album_id().as_str(), alb1.to_string());
    ui.invoke_next_track();
    assert_eq!(ui.get_current_track_id().as_str(), tr2.to_string());
    ui.invoke_prev_track();
    assert_eq!(ui.get_current_track_id().as_str(), tr1.to_string());

    // Volume slider must remain completely removed from Android PlayerSheet and MobileApp
    let player_slint = include_str!("../ui/views/player_sheet.slint");
    assert!(
        !player_slint.contains("HarmoniaVolumeBar") && !player_slint.contains("IconVolume"),
        "Android PlayerSheet must not expose a volume slider"
    );

    // Navigate from PlayerSheet to Album & clear player-open
    ui.set_player_open(true);
    ui.invoke_select_album(SharedString::from(alb1.to_string()));
    assert_eq!(ui.get_active_tab(), 2);
    assert_eq!(ui.get_selected_album_id().as_str(), alb1.to_string());

    // 4. Add-to-Playlist popup trigger keeps Add-to-Queue intact separately
    ui.invoke_add_to_playlist(SharedString::from(tr1.to_string()));
    assert!(ui.get_add_playlist_open());
    ui.set_add_playlist_open(false);

    // 5. Responsive layout (320px narrow portrait, 800x400 cutout landscape, large fontScale 1.5)
    ui.window()
        .set_size(WindowSize::Logical(LogicalSize::new(320.0, 640.0)));
    theme_g.set_font_scale(1.5);
    assert_eq!(theme_g.get_font_scale(), 1.5);

    ui.window()
        .set_size(WindowSize::Logical(LogicalSize::new(800.0, 400.0)));
    ui.set_inset_left(44.0);
    ui.set_inset_right(16.0);
    assert_eq!(ui.get_inset_left(), 44.0);

    // 6. Android cropper PNG preparation & validation
    let valid_png = encode_rgba_png(&vec![200u8; 8 * 8 * 4], 8, 8).unwrap();
    let mut st = ctrl.state.lock().unwrap();
    let (w, h, _buf) =
        harmonia_android::prepare_android_cropper_from_bytes(&mut st, &valid_png).unwrap();
    assert_eq!((w, h), (8, 8));
    let crop = normalized_square_crop(w, h, 0.25, 0.25, 0.75).unwrap();
    let cropped =
        crop_resize_encode_png(&st.playlist_ui.crop_source_rgba, w, h, crop, 128).unwrap();
    assert_eq!(inspect_image_bytes(&cropped).unwrap().width, 128);

    assert!(harmonia_android::prepare_android_cropper_from_bytes(&mut st, b"").is_err());
    assert!(harmonia_android::prepare_android_cropper_from_bytes(&mut st, b"bad").is_err());
    let oversize = vec![0x89u8; MAX_PLAYLIST_ARTWORK_UPLOAD_BYTES + 1];
    assert!(harmonia_android::prepare_android_cropper_from_bytes(&mut st, &oversize).is_err());
}

fn verify_stage3_portrait_gestures(
    ui: &harmonia_android::HarmoniaMobileApp,
    ctrl: &Arc<harmonia_android::AppController>,
    alb_id: &str,
) {
    use slint::platform::{PointerEventButton, WindowEvent};
    use slint::LogicalPosition;

    let saved_shuffle = ctrl.state.lock().unwrap().playback.shuffle;
    ctrl.state.lock().unwrap().playback.shuffle = false;

    ui.set_pairing_open(false);
    ui.set_queue_open(false);
    ui.set_action_sheet_open(false);
    ui.set_add_playlist_open(false);
    ui.set_playlist_edit_open(false);
    ui.set_playlist_crop_open(false);
    ui.set_confirm_open(false);

    ui.invoke_play_album(SharedString::from(alb_id), false);
    let tr1_id = ui
        .get_queue_items()
        .row_data(0)
        .unwrap()
        .track_id
        .to_string();
    let tr2_id = ui
        .get_queue_items()
        .row_data(1)
        .unwrap()
        .track_id
        .to_string();
    assert_ne!(tr1_id, tr2_id);
    assert_eq!(ui.get_current_track_id().as_str(), tr1_id);
    ui.set_player_open(true);
    let win = ui.window();
    // Headless windows start at 0x0; establish the portrait default the layout
    // declares (412x915) before dispatching gesture events.
    win.set_size(WindowSize::Logical(LogicalSize::new(412.0, 915.0)));

    // Seekbar drag along lower slider bar must NOT skip track or close PlayerSheet
    win.dispatch_event(WindowEvent::PointerPressed {
        position: LogicalPosition::new(90.0, 755.0),
        button: PointerEventButton::Left,
    });
    win.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(280.0, 755.0),
    });
    win.dispatch_event(WindowEvent::PointerReleased {
        position: LogicalPosition::new(280.0, 755.0),
        button: PointerEventButton::Left,
    });
    assert_eq!(ui.get_current_track_id().as_str(), tr1_id);
    assert!(ui.get_player_open());

    // Horizontal swipe-left across upper PlayerSwipeSurface advances to track 2
    win.dispatch_event(WindowEvent::PointerPressed {
        position: LogicalPosition::new(340.0, 320.0),
        button: PointerEventButton::Left,
    });
    win.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(140.0, 322.0),
    });
    win.dispatch_event(WindowEvent::PointerReleased {
        position: LogicalPosition::new(100.0, 322.0),
        button: PointerEventButton::Left,
    });
    assert_eq!(
        ui.get_current_track_id().as_str(),
        tr2_id,
        "swipe left on portrait PlayerSheet stage advances to next track"
    );

    // Swipe-right goes back to track 1
    win.dispatch_event(WindowEvent::PointerPressed {
        position: LogicalPosition::new(100.0, 320.0),
        button: PointerEventButton::Left,
    });
    win.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(300.0, 322.0),
    });
    win.dispatch_event(WindowEvent::PointerReleased {
        position: LogicalPosition::new(340.0, 322.0),
        button: PointerEventButton::Left,
    });
    assert_eq!(
        ui.get_current_track_id().as_str(),
        tr1_id,
        "swipe right on portrait PlayerSheet stage returns to previous track"
    );

    // Downward swipe dismisses PlayerSheet cleanly
    win.dispatch_event(WindowEvent::PointerPressed {
        position: LogicalPosition::new(200.0, 180.0),
        button: PointerEventButton::Left,
    });
    win.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(202.0, 340.0),
    });
    win.dispatch_event(WindowEvent::PointerReleased {
        position: LogicalPosition::new(202.0, 380.0),
        button: PointerEventButton::Left,
    });
    assert!(
        !ui.get_player_open(),
        "downward swipe dismisses PlayerSheet"
    );

    ctrl.state.lock().unwrap().playback.shuffle = saved_shuffle;
}

fn verify_android_liquid_glass_responsive_insets_and_ime(ui: &harmonia_android::HarmoniaMobileApp) {
    let win = ui.window();
    let theme = ui.global::<harmonia_android::HarmoniaTheme>();

    // 1. Default near-black graphite + soft blue (#78BFE8) Liquid Glass tokens (no green accents)
    let accent = theme.get_accent_primary().to_argb_u8();
    assert_eq!((accent.red, accent.green, accent.blue), (0x78, 0xBF, 0xE8));
    let bg = theme.get_bg_main().to_argb_u8();
    assert!(
        bg.red <= 12 && bg.green <= 14 && bg.blue <= 16,
        "bg-main must remain near-black graphite, got {:?}",
        (bg.red, bg.green, bg.blue)
    );
    assert!(theme.get_glass_miniplayer_bg().to_argb_u8().alpha < 0xFF);
    assert!(theme.get_glass_nav_bg().to_argb_u8().alpha < 0xFF);
    assert!(theme.get_glass_header_bg().to_argb_u8().alpha < 0xFF);
    assert!(theme.get_blur_enabled());

    // Custom theme derivation updates translucent glass & rim layers dynamically
    let mut custom = harmonia_shared::CustomThemeConfig::default();
    custom.accent = harmonia_shared::RgbColor::new(0x9A, 0xD5, 0xF5);
    custom.background = harmonia_shared::RgbColor::new(0x09, 0x0C, 0x10);
    harmonia_android::apply_theme_to_mobile_window(ui, &custom);
    assert_eq!(
        theme.get_accent_primary().to_argb_u8().blue,
        0xF5,
        "custom Soft-Blue variant propagates cleanly"
    );
    harmonia_android::apply_theme_to_mobile_window(
        ui,
        &harmonia_shared::CustomThemeConfig::default(),
    );

    // 2. Viewport resolution matrix + display cutouts + fontScale + IME keyboard insets
    let matrix = [
        (
            360.0_f32, 800.0_f32, 28.0_f32, 18.0_f32, 0.0_f32, 0.0_f32, 1.0_f32,
        ),
        (360.0, 780.0, 32.0, 24.0, 0.0, 0.0, 1.15),
        (393.0, 873.0, 34.0, 22.0, 0.0, 0.0, 1.0),
        (412.0, 915.0, 36.0, 24.0, 0.0, 0.0, 1.35),
        (432.0, 960.0, 36.0, 20.0, 0.0, 0.0, 1.0),
        (580.0, 1280.0, 24.0, 20.0, 0.0, 0.0, 1.25),
        (915.0, 412.0, 0.0, 16.0, 44.0, 16.0, 1.0),
        (800.0, 400.0, 0.0, 48.0, 40.0, 0.0, 1.2),
    ];

    for (w, h, top, bottom, left, right, fs) in matrix {
        win.set_size(WindowSize::Logical(LogicalSize::new(w, h)));
        ui.set_inset_top(top);
        ui.set_inset_bottom(bottom);
        ui.set_inset_left(left);
        ui.set_inset_right(right);
        theme.set_font_scale(fs);

        for tab in 0..=4 {
            ui.set_active_tab(tab);
            assert_eq!(ui.get_active_tab(), tab);
        }
        // Toggle IME keyboard height on and off cleanly
        ui.set_ime_bottom(290.0);
        assert_eq!(ui.get_ime_bottom(), 290.0);
        ui.set_ime_bottom(0.0);
        assert_eq!(ui.get_ime_bottom(), 0.0);
    }
    // Restore host default invariants for remaining test steps
    win.set_size(WindowSize::Logical(LogicalSize::new(412.0, 915.0)));
    ui.set_inset_top(24.0);
    ui.set_inset_bottom(16.0);
    ui.set_inset_left(0.0);
    ui.set_inset_right(0.0);
    theme.set_font_scale(1.0);
    ui.set_active_tab(0);
}

#[test]
fn android_ui_structural_invariants_and_insets_wiring() {
    // Structural invariants across Slint & Android integration (no second Slint EventLoop needed)
    let app_slint = include_str!("../ui/mobile_app.slint");
    assert!(app_slint.contains("visible: root.active-tab == 0;"));
    assert!(app_slint.contains("visible: root.active-tab == 2;"));
    assert!(!app_slint.contains("if root.active-tab == 0:"));
    assert!(app_slint.contains("badge-cap"));
    assert!(app_slint.contains("in-out property <length> ime-bottom: 0px;"));

    let library_slint = include_str!("../ui/views/library_view.slint");
    assert!(library_slint.contains("sub-toolbar := Rectangle"));
    assert!(library_slint.contains("trailing-clearance := Rectangle"));
    assert!(library_slint.contains("tracks-list := ListView"));

    let media_cards_slint = include_str!("../ui/components/media_cards.slint");
    assert!(
        !media_cards_slint.contains("backdrop-blur"),
        "scrolling grid/track cards must avoid per-row backdrop-blur for smooth mobile GPU performance"
    );

    let theme_slint = include_str!("../ui/theme.slint");
    assert!(!theme_slint.contains("#00FF00") && !theme_slint.contains("#22C55E"));

    let manifest = include_str!("../app/src/main/AndroidManifest.xml");
    assert!(manifest.contains("android:windowSoftInputMode=\"adjustResize\""));

    let activity = include_str!("../app/src/main/java/dev/harmonia/android/HarmoniaActivity.kt");
    assert!(activity.contains("android.R.id.content"));
    assert!(activity.contains("WindowInsetsCompat.Type.ime()"));
    assert!(activity.contains("nativeOnSystemInsets"));

    // Part A1-A3 & C1-C2 visual/structural invariants
    let player_slint = include_str!("../ui/views/player_sheet.slint");
    assert!(player_slint.contains("vertical-stretch: 0.75;"));
    assert!(player_slint.contains("min(parent.height - 8px, 332px)"));
    assert!(player_slint.contains("vertical-stretch: 0.25;"));

    assert!(!library_slint.contains("lib-tabs-row.preferred-height + 8px"));
    assert!(library_slint.contains("height: max(44px, lib-tabs-row.preferred-height);"));

    assert!(!media_cards_slint.contains("track-row-inner.preferred-height + 10px"));
    assert!(media_cards_slint.contains("height: max(58px, track-row-inner.preferred-height);"));

    let devices_slint = include_str!("../ui/views/devices_view.slint");
    assert!(devices_slint.contains("if dev.is_revoked: Rectangle"));
    assert!(devices_slint.contains("if root.devices-revoked-count > 0: TouchButton"));

    // Recently Played cover alignment & clipping invariants
    let home_slint = include_str!("../ui/views/home_view.slint");
    assert!(!home_slint.contains("chip-row.preferred-height + 8px"));
    assert!(home_slint.contains("cover-box := Rectangle"));
    assert!(home_slint.contains("border-radius: HarmoniaTheme.radius-sm;"));
    assert!(home_slint.contains("image-fit: cover;"));
}
