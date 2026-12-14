use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use harmonia_android::i18n::{ConnectionState, Locale, PairingUiStatus};
use harmonia_android::{build_android_app, snapshot, AppConfig, HarmoniaMobileApp};
use slint::{ComponentHandle, LogicalSize, SharedString, WindowSize};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let verify_dir = arg_value(&args, "--verify-screenshots").map(PathBuf::from);
    let server_url =
        arg_value(&args, "--server-url").or_else(|| std::env::var("HARMONIA_SERVER_URL").ok());
    let token = arg_value(&args, "--token").or_else(|| std::env::var("HARMONIA_TOKEN").ok());
    let auto_connect = args.iter().any(|a| a == "--auto-connect");

    let run_id = std::process::id();
    let scratch_root = std::env::temp_dir().join(format!("harmonia_android_preview_{}", run_id));
    let _ = std::fs::remove_dir_all(&scratch_root);
    std::fs::create_dir_all(&scratch_root)?;

    let cfg = AppConfig {
        app_data_dir: scratch_root.join("data"),
        app_cache_dir: scratch_root.join("cache"),
        initial_locale: Some(Locale::Ru),
        server_url: if auto_connect || verify_dir.is_some() {
            server_url
        } else {
            None
        },
        token: if auto_connect || verify_dir.is_some() {
            token
        } else {
            None
        },
        enable_sync: auto_connect || verify_dir.is_some(),
    };

    let (ui, ctrl) = build_android_app(cfg)?;

    if let Some(out_dir) = verify_dir {
        let res = run_screenshot_suite(&ui, &ctrl, out_dir);
        let _ = std::fs::remove_dir_all(&scratch_root);
        res?;
        return Ok(());
    }

    ui.run()?;
    let _ = std::fs::remove_dir_all(&scratch_root);
    Ok(())
}

fn arg_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn save_snapshot(ui: &HarmoniaMobileApp, path: &PathBuf) {
    match ui.window().take_snapshot() {
        Ok(buf) => {
            if let Err(e) =
                snapshot::write_rgba_png(path, buf.width(), buf.height(), buf.as_bytes())
            {
                eprintln!("Failed to write screenshot {}: {}", path.display(), e);
            } else {
                println!(
                    "Saved screenshot {} ({}x{})",
                    path.display(),
                    buf.width(),
                    buf.height()
                );
            }
        }
        Err(e) => {
            eprintln!("take_snapshot failed for {}: {}", path.display(), e);
        }
    }
}

fn run_screenshot_suite(
    ui: &HarmoniaMobileApp,
    ctrl: &Arc<harmonia_android::AppController>,
    out_dir: PathBuf,
) -> Result<(), Box<dyn std::error::Error>> {
    std::fs::create_dir_all(&out_dir)?;
    let _ = ctrl.refresh_library_blocking();

    ui.window()
        .set_size(WindowSize::Logical(LogicalSize::new(412.0, 915.0)));
    ui.show()?;

    let weak = ui.as_weak();
    let ctrl_c = ctrl.clone();
    let out = out_dir.clone();
    let step = Arc::new(Mutex::new(0usize));
    let timer = slint::Timer::default();

    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(260),
        move || {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let mut s = step.lock().unwrap();
            let cur = *s;
            *s += 1;
            drop(s);

            match cur {
                0 => {
                    // Seed active playback + queue from fetched tracks
                    let first_album = ctrl_c
                        .state
                        .lock()
                        .unwrap()
                        .albums
                        .first()
                        .map(|a| a.id.to_string());
                    if let Some(aid) = first_album {
                        ctrl_c.play_album_by_id(&aid, false);
                    }
                    {
                        let mut st = ctrl_c.state.lock().unwrap();
                        if st.playback.duration_ms > 0 {
                            st.playback.position_ms = st.playback.duration_ms / 3;
                        }
                    }
                    ctrl_c.sync_ui_full();
                    app.set_active_tab(0);
                    app.set_player_open(false);
                    app.set_queue_open(false);
                    app.set_pairing_open(false);
                }
                1 => {
                    save_snapshot(&app, &out.join("01_home_ru_portrait_412x915.png"));
                    app.set_active_tab(1);
                    let query_seed = ctrl_c
                        .state
                        .lock()
                        .unwrap()
                        .tracks
                        .first()
                        .map(|t| t.title.split_whitespace().next().unwrap_or("Test").to_string())
                        .unwrap_or_else(|| "a".to_string());
                    app.set_search_query(SharedString::from(query_seed.as_str()));
                    ctrl_c.search_blocking(&query_seed);
                }
                2 => {
                    save_snapshot(&app, &out.join("02_search_ru_portrait_412x915.png"));
                    app.set_active_tab(2);
                    app.set_library_sub_tab(0);
                    ctrl_c.state.lock().unwrap().selected_album_id.clear();
                    ctrl_c.state.lock().unwrap().selected_artist_id.clear();
                    ctrl_c.sync_ui_full();
                }
                3 => {
                    save_snapshot(&app, &out.join("03_library_albums_ru_portrait_412x915.png"));
                    let first_alb = ctrl_c
                        .state
                        .lock()
                        .unwrap()
                        .albums
                        .first()
                        .map(|a| a.id.to_string());
                    if let Some(aid) = first_alb {
                        app.invoke_select_album(SharedString::from(aid));
                    }
                }
                4 => {
                    save_snapshot(&app, &out.join("04_album_details_ru_portrait_412x915.png"));
                    app.invoke_back_to_albums();
                    app.set_library_sub_tab(1);
                }
                5 => {
                    save_snapshot(&app, &out.join("05_library_artists_ru_portrait_412x915.png"));
                    let first_art = ctrl_c
                        .state
                        .lock()
                        .unwrap()
                        .artists
                        .first()
                        .map(|a| a.id.to_string());
                    if let Some(arid) = first_art {
                        app.invoke_select_artist(SharedString::from(arid));
                    }
                }
                6 => {
                    save_snapshot(&app, &out.join("06_artist_details_ru_portrait_412x915.png"));
                    app.invoke_back_to_artists();
                    app.set_library_sub_tab(2);
                }
                7 => {
                    save_snapshot(&app, &out.join("07_library_tracks_ru_portrait_412x915.png"));
                    app.set_player_open(true);
                }
                8 => {
                    save_snapshot(&app, &out.join("08_player_expanded_ru_portrait_412x915.png"));
                    app.set_player_open(false);
                    app.set_queue_open(true);
                }
                9 => {
                    save_snapshot(&app, &out.join("09_queue_sheet_ru_portrait_412x915.png"));
                    app.set_queue_open(false);
                    app.set_active_tab(3);
                }
                10 => {
                    save_snapshot(&app, &out.join("10_devices_ru_portrait_412x915.png"));
                    app.set_pairing_open(true);
                    app.set_pairing_qr_json(SharedString::from(
                        r#"{"version":2,"server_url":"http://127.0.0.1:18083","pairing_id":"preview-sess","pairing_code":"482910","expires_at":"2099-01-01T00:00:00Z"}"#,
                    ));
                }
                11 => {
                    save_snapshot(&app, &out.join("11_pairing_scanner_ru_portrait_412x915.png"));
                    {
                        let mut st = ctrl_c.state.lock().unwrap();
                        st.pairing_status = PairingUiStatus::WaitingForApproval;
                        st.pairing_request_id = "req-91a4-7b2f".into();
                        st.pairing_error.clear();
                    }
                    ctrl_c.sync_ui_full();
                }
                12 => {
                    save_snapshot(&app, &out.join("12_pairing_waiting_ru_portrait_412x915.png"));
                    {
                        let mut st = ctrl_c.state.lock().unwrap();
                        st.pairing_status = PairingUiStatus::Idle;
                        st.pairing_request_id.clear();
                    }
                    app.set_pairing_open(false);
                    app.set_active_tab(4);
                    ctrl_c.sync_ui_full();
                }
                13 => {
                    save_snapshot(&app, &out.join("13_settings_ru_portrait_412x915.png"));
                    ctrl_c.set_locale_and_persist("en");
                }
                14 => {
                    save_snapshot(
                        &app,
                        &out.join("14_settings_en_live_switch_portrait_412x915.png"),
                    );
                    ctrl_c.set_locale_and_persist("ru");
                    {
                        let mut st = ctrl_c.state.lock().unwrap();
                        st.connection_state = ConnectionState::AuthError("401 Unauthorized".into());
                    }
                    ctrl_c.sync_ui_full();
                }
                15 => {
                    save_snapshot(&app, &out.join("15_auth_error_state_portrait_412x915.png"));
                    {
                        let mut st = ctrl_c.state.lock().unwrap();
                        st.connection_state = ConnectionState::Offline;
                        st.albums.clear();
                        st.tracks.clear();
                        st.artists.clear();
                        st.prefs.recent_track_ids.clear();
                        st.offline_cached = false;
                        st.playback.clear_queue();
                    }
                    app.set_active_tab(0);
                    ctrl_c.sync_ui_full();
                }
                16 => {
                    save_snapshot(&app, &out.join("16_empty_unpaired_home_portrait_412x915.png"));
                    // Re-load populated library for Landscape capture
                    let _ = ctrl_c.refresh_library_blocking();
                    let first_album = ctrl_c
                        .state
                        .lock()
                        .unwrap()
                        .albums
                        .first()
                        .map(|a| a.id.to_string());
                    if let Some(aid) = first_album {
                        ctrl_c.play_album_by_id(&aid, false);
                    }
                    {
                        let mut st = ctrl_c.state.lock().unwrap();
                        if st.playback.duration_ms > 0 {
                            st.playback.position_ms = (st.playback.duration_ms * 45) / 100;
                        }
                    }
                    ctrl_c.sync_ui_full();
                    app.window()
                        .set_size(WindowSize::Logical(LogicalSize::new(915.0, 412.0)));
                }
                17 => {
                    save_snapshot(&app, &out.join("17_home_landscape_915x412.png"));
                    app.set_player_open(true);
                }
                18 => {
                    save_snapshot(&app, &out.join("18_player_landscape_915x412.png"));
                    // Long title/artist + portrait inset check
                    app.window()
                        .set_size(WindowSize::Logical(LogicalSize::new(412.0, 915.0)));
                    app.set_inset_top(42.0);
                    app.set_inset_bottom(24.0);
                    app.set_current_track_title(SharedString::from(
                        "11 Ride The Lightning (Remastered Extended Anniversary Live Edition)",
                    ));
                    app.set_current_track_artist(SharedString::from(
                        "MEGADETH feat. Dave Mustaine & Symphony Guests",
                    ));
                    app.set_playback_progress(0.68);
                    app.set_elapsed_text(SharedString::from("4:12"));
                    app.set_duration_text(SharedString::from("6:11"));
                    app.set_playback_duration_ms(371_278);
                    app.set_is_playing(false);
                }
                19 => {
                    save_snapshot(&app, &out.join("19_player_long_title_paused_412x915.png"));
                    // Compact small phone portrait check (360x640)
                    app.window()
                        .set_size(WindowSize::Logical(LogicalSize::new(360.0, 640.0)));
                    app.set_inset_top(24.0);
                    app.set_inset_bottom(16.0);
                    app.set_playback_progress(0.22);
                    app.set_elapsed_text(SharedString::from("1:21"));
                    app.set_is_playing(true);
                }
                20 => {
                    save_snapshot(&app, &out.join("20_player_compact_360x640.png"));
                    app.set_player_open(false);
                    app.set_active_tab(2);
                    app.set_library_sub_tab(0);
                    app.window()
                        .set_size(WindowSize::Logical(LogicalSize::new(360.0, 800.0)));
                    app.set_inset_top(28.0);
                    app.set_inset_bottom(18.0);
                    app.set_inset_left(0.0);
                    app.set_inset_right(0.0);
                    app.set_ime_bottom(0.0);
                    app.global::<harmonia_android::HarmoniaTheme>()
                        .set_font_scale(1.0);
                }
                21 => {
                    save_snapshot(&app, &out.join("21_library_albums_360x800_portrait.png"));
                    app.set_library_sub_tab(1);
                    app.global::<harmonia_android::HarmoniaTheme>()
                        .set_font_scale(1.35);
                }
                22 => {
                    save_snapshot(
                        &app,
                        &out.join("22_library_artists_360x800_font135.png"),
                    );
                    app.global::<harmonia_android::HarmoniaTheme>()
                        .set_font_scale(1.0);
                    app.set_library_sub_tab(2);
                    app.window()
                        .set_size(WindowSize::Logical(LogicalSize::new(393.0, 873.0)));
                }
                23 => {
                    // Scroll virtualized ListView all the way to bottom to verify last row clears MiniPlayer
                    for _ in 0..8 {
                        app.window()
                            .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
                                position: slint::LogicalPosition::new(196.0, 460.0),
                                delta_x: 0.0,
                                delta_y: -4000.0,
                            });
                    }
                    save_snapshot(
                        &app,
                        &out.join("23_library_tracks_scrolled_393x873.png"),
                    );
                    app.set_active_tab(0);
                    app.window()
                        .set_size(WindowSize::Logical(LogicalSize::new(360.0, 780.0)));
                }
                24 => {
                    save_snapshot(&app, &out.join("24_home_360x780_portrait.png"));
                    app.set_active_tab(2);
                    app.set_library_sub_tab(3);
                    app.window()
                        .set_size(WindowSize::Logical(LogicalSize::new(432.0, 960.0)));
                }
                25 => {
                    save_snapshot(&app, &out.join("25_library_playlists_432x960.png"));
                    app.set_library_sub_tab(0);
                    app.window()
                        .set_size(WindowSize::Logical(LogicalSize::new(580.0, 1280.0)));
                }
                26 => {
                    save_snapshot(&app, &out.join("26_library_albums_580x1280_tablet.png"));
                    app.set_library_sub_tab(2);
                    app.window()
                        .set_size(WindowSize::Logical(LogicalSize::new(800.0, 400.0)));
                    app.set_inset_top(0.0);
                    app.set_inset_bottom(16.0);
                    app.set_inset_left(44.0);
                    app.set_inset_right(16.0);
                }
                27 => {
                    save_snapshot(
                        &app,
                        &out.join("27_library_tracks_cutout_landscape_800x400.png"),
                    );
                    app.window()
                        .set_size(WindowSize::Logical(LogicalSize::new(360.0, 800.0)));
                    app.set_inset_top(28.0);
                    app.set_inset_bottom(18.0);
                    app.set_inset_left(0.0);
                    app.set_inset_right(0.0);
                    app.set_active_tab(4);
                    app.set_theme_dirty(true);
                    app.set_ime_bottom(280.0);
                }
                28 => {
                    save_snapshot(&app, &out.join("28_settings_ime_360x800.png"));
                    app.set_ime_bottom(0.0);
                }
                29 => {
                    // Scroll down in Settings to show Theme Editor action buttons + Saved Palettes
                    for _ in 0..3 {
                        app.window()
                            .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
                                position: slint::LogicalPosition::new(180.0, 460.0),
                                delta_x: 0.0,
                                delta_y: -450.0,
                            });
                    }
                    save_snapshot(&app, &out.join("29_settings_theme_dirty_360x800.png"));
                    app.set_theme_dirty(false);
                    app.window()
                        .set_size(WindowSize::Logical(LogicalSize::new(393.0, 873.0)));
                    app.set_player_open(true);
                }
                30 => {
                    save_snapshot(&app, &out.join("30_player_393x873_portrait.png"));
                    app.set_player_open(false);
                    app.window()
                        .set_size(WindowSize::Logical(LogicalSize::new(360.0, 800.0)));
                    app.set_confirm_kind(SharedString::from("disconnect"));
                    app.set_confirm_title(
                        app.global::<harmonia_android::HarmoniaStrings>()
                            .get_settings_disconnect(),
                    );
                    app.set_confirm_body(SharedString::from(
                        "Токен авторизации будет удалён из Android Keystore.",
                    ));
                    app.set_confirm_label(SharedString::from("Подтвердить"));
                    app.set_confirm_open(true);
                }
                31 => {
                    save_snapshot(&app, &out.join("31_confirm_dialog_360x800.png"));
                    app.set_confirm_open(false);
                    app.set_ime_bottom(260.0);
                    app.set_add_playlist_open(true);
                    app.set_add_playlist_track_title(SharedString::from("Preview Track"));
                    app.set_add_playlist_track_artist(SharedString::from("Harmonia Artist"));
                }
                32 => {
                    save_snapshot(
                        &app,
                        &out.join("32_add_to_playlist_sheet_360x800_ime.png"),
                    );
                    app.set_add_playlist_open(false);
                    app.set_ime_bottom(0.0);
                    let _ = slint::quit_event_loop();
                }
                _ => {
                    let _ = slint::quit_event_loop();
                }
            }
        },
    );

    slint::run_event_loop()?;
    Ok(())
}
