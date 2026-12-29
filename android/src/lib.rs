pub mod bridge;
pub mod cache;
pub mod crypto_v2;
#[cfg(not(feature = "lite"))]
pub mod downloads;
pub mod i18n;
#[cfg(feature = "lite")]
pub mod lite_library;
pub mod pairing;
pub mod playback;
pub mod snapshot;
pub mod storage;
#[cfg(not(feature = "lite"))]
pub mod stream_cache;
pub mod sync;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use harmonia_shared::artwork::{
    crop_and_resize_rgba, crop_resize_encode_png, inspect_image_bytes, normalized_square_crop,
    DEFAULT_PLAYLIST_ARTWORK_SIZE, MAX_PLAYLIST_ARTWORK_UPLOAD_BYTES,
};
use harmonia_shared::i18n::SUPPORTED_LANGUAGES;
use harmonia_shared::motion::MotionSpec;
#[cfg(not(feature = "lite"))]
use harmonia_shared::resolve_server_endpoint_for_network;
use harmonia_shared::theme::{
    derive_theme_tokens, hsv_to_rgb, mix_rgb, parse_hsl_channels, rgb_to_hsl, rgb_to_hsv,
    AppearanceMode, CustomThemeConfig, RgbColor, ThemeColorSlot, ThemeColorTarget,
    ThemeEditorState,
};
use harmonia_shared::{
    discover_lan_servers, merge_endpoints, normalize_http_server_url, resolve_server_endpoint,
    resolve_track_credit_pairs, search_catalog, AddPlaylistTrackRequest, Album, ApiClient, Artist,
    BestSearchResult, Device, DiscoveredServer, EndpointResolutionError, Playlist, PlaylistDetail,
    PlaylistTrackEntry, RenamePlaylistRequest, ReorderPlaylistTracksRequest, SearchResponse,
    ServerUrlError, SharedError, Track, Uuid, DISCOVERY_DEFAULT_PORT,
};
use slint::{
    ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel,
};

use crate::bridge::ImagePickEvent;
use crate::cache::{CachedLibrarySnapshot, LocalCache, MAX_THUMBNAIL_DIM};
#[cfg(not(feature = "lite"))]
use crate::downloads::{
    default_capabilities, is_network_unmetered_for_downloads, network_allows_download,
    BatchProgressSummary, DownloadCapabilities, DownloadManager, DownloadRecord, DownloadState,
    EnqueueOptions,
};
use crate::i18n::{
    default_prefs_path, format_artist_stats, format_artwork_error, format_bytes_human,
    format_connection_status, format_contrast_summary, format_contrast_warning, format_devices,
    format_library_summary, format_pairing_status, format_playlist_added,
    format_playlist_conflict_refreshed, format_playlist_duplicate, format_playlist_tracks_count,
    format_results, format_theme_slot_label, format_theme_validation_error, format_tracks,
    invalid_scheme_message, load_preferences, save_preferences, strings_for,
    unsupported_tls_message, AppPreferences, ConnectionState, LibraryCounts, Locale,
    PairingUiStatus,
};
#[cfg(not(feature = "lite"))]
use crate::i18n::{
    format_downloads_summary, format_eta_human, format_speed_human,
    format_storage_downloads_summary,
};
use crate::pairing::{PairingController, PairingError, PairingOutcome};
use crate::playback::{format_duration, PlayableTrack, PlaybackState, PlaybackStatus};
use crate::storage::SecureStore;
use crate::sync::{RevisionTracker, SyncMessage, WsSyncHandle};

slint::include_modules!();

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub app_data_dir: PathBuf,
    pub app_cache_dir: PathBuf,
    pub initial_locale: Option<Locale>,
    pub server_url: Option<String>,
    pub token: Option<String>,
    pub enable_sync: bool,
}

impl AppConfig {
    pub fn for_host_preview(root_dir: PathBuf) -> Self {
        Self {
            app_data_dir: root_dir.join("data"),
            app_cache_dir: root_dir.join("cache"),
            initial_locale: None,
            server_url: None,
            token: None,
            enable_sync: true,
        }
    }
}

#[derive(Debug, Default)]
pub struct UiSyncMetrics {
    pub full_sync_calls: AtomicU64,
    pub library_tracks_rebuilds: AtomicU64,
    pub library_tracks_incremental_updates: AtomicU64,
    pub library_albums_rebuilds: AtomicU64,
    pub library_artists_rebuilds: AtomicU64,
    pub home_rebuilds: AtomicU64,
    pub album_detail_rebuilds: AtomicU64,
    pub artist_detail_rebuilds: AtomicU64,
    pub search_rebuilds: AtomicU64,
    pub devices_rebuilds: AtomicU64,
    pub pairing_rebuilds: AtomicU64,
    pub connection_status_updates: AtomicU64,
    pub playback_rebuilds: AtomicU64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UiSyncMetricsSnapshot {
    pub full_sync_calls: u64,
    pub library_tracks_rebuilds: u64,
    pub library_tracks_incremental_updates: u64,
    pub library_albums_rebuilds: u64,
    pub library_artists_rebuilds: u64,
    pub home_rebuilds: u64,
    pub album_detail_rebuilds: u64,
    pub artist_detail_rebuilds: u64,
    pub search_rebuilds: u64,
    pub devices_rebuilds: u64,
    pub pairing_rebuilds: u64,
    pub connection_status_updates: u64,
    pub playback_rebuilds: u64,
}

pub struct AppController {
    pub runtime: Arc<tokio::runtime::Runtime>,
    pub store: Arc<dyn SecureStore>,
    pub cache: Arc<LocalCache>,
    pub app_data_dir: PathBuf,
    pub prefs_path: PathBuf,
    pub state: Arc<Mutex<RuntimeState>>,
    weak_app: slint::Weak<HarmoniaMobileApp>,
    pairing_poll_handle: Mutex<Option<tokio::task::JoinHandle<()>>>,
    ui_sync_metrics: Arc<UiSyncMetrics>,
    #[cfg(feature = "lite")]
    lite_playlists: Arc<Mutex<lite_library::LitePlaylistStore>>,
    #[cfg(feature = "lite")]
    lite_folder: Arc<Mutex<Option<lite_library::LiteFolderState>>>,
    #[cfg(not(feature = "lite"))]
    downloads: Arc<DownloadManager>,
}

#[derive(Debug, Clone, Default)]
pub struct ThemeUiState {
    pub editor: ThemeEditorState,
    pub error: String,
}

#[derive(Clone)]
pub struct DecodedArtwork {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<Vec<u8>>,
}

#[derive(Debug, Clone, Default)]
pub struct PlaylistUiState {
    pub playlists: Vec<Playlist>,
    pub selected_playlist_id: String,
    pub selected_detail: Option<PlaylistDetail>,
    pub editing_playlist_id: Option<String>,
    pub deleting_playlist_id: Option<String>,
    pub add_target_track_id: Option<String>,
    pub notice_text: String,
    pub artwork_stamps: HashMap<String, String>,
    pub crop_playlist_id: Option<String>,
    pub crop_source_rgba: Vec<u8>,
    pub crop_source_w: u32,
    pub crop_source_h: u32,
    pub crop_x: f32,
    pub crop_y: f32,
    pub crop_scale: f32,
}

pub struct RuntimeState {
    pub prefs: AppPreferences,
    pub locale: Locale,
    pub server_url: String,
    pub bearer_token: String,
    pub device_id: Option<String>,
    pub server_id: Option<String>,
    pub server_name: String,
    pub endpoint_urls: Vec<String>,
    pub discovered_servers: Vec<DiscoveredServer>,
    pub connection_state: ConnectionState,
    pub offline_cached: bool,
    pub artists: Vec<Artist>,
    pub albums: Vec<Album>,
    pub tracks: Vec<Track>,
    pub devices: Vec<Device>,
    pub search_tracks: Vec<Track>,
    pub search_albums: Vec<Album>,
    pub search_artists: Vec<Artist>,
    pub search_best: Option<BestSearchResult>,
    pub last_search_query: String,
    pub search_generation: u64,
    pub sort_mode: i32,
    pub selected_album_id: String,
    pub selected_artist_id: String,
    pub artwork_pixels: HashMap<String, DecodedArtwork>,
    pub artwork_versions: HashMap<String, u64>,
    pub refresh_generation: u64,
    pub playback: PlaybackState,
    pub pairing_status: PairingUiStatus,
    pub pairing_error: String,
    pub pairing_request_id: String,
    pub pairing_needs_manual_capability: bool,
    pub last_handled_qr: Option<String>,
    pub revision_tracker: RevisionTracker,
    pub ws_sync: WsSyncHandle,
    pub sync_active: Arc<AtomicBool>,
    pub sync_foreground: Arc<AtomicBool>,
    pub stream_error: String,
    pub pending_seek_guard: Option<(i64, Instant)>,
    pub theme_ui: ThemeUiState,
    pub os_prefers_dark: Option<bool>,
    pub os_reduced_motion: bool,
    pub playlist_ui: PlaylistUiState,
    pub deleting_device_id: Option<String>,
    pub devices_error: String,
    #[cfg(not(feature = "lite"))]
    pub download_capabilities: DownloadCapabilities,
    #[cfg(not(feature = "lite"))]
    pub active_network_kind: String,
    #[cfg(not(feature = "lite"))]
    pub active_stream_quality: String,
    #[cfg(not(feature = "lite"))]
    pub active_stream_format: String,
    #[cfg(not(feature = "lite"))]
    pub active_stream_server_url: String,
    #[cfg(not(feature = "lite"))]
    pub stream_quality_error: String,
    #[cfg(not(feature = "lite"))]
    pub stream_quality_note: String,
    #[cfg(not(feature = "lite"))]
    pub session_stream_override: Option<String>,
    #[cfg(not(feature = "lite"))]
    pub pending_session_stream_override: Option<Option<String>>,
    #[cfg(not(feature = "lite"))]
    pub selected_download_ids: HashSet<String>,
    pub storage_status_note: String,
    pub tailscale_status: bridge::AndroidTailscaleStatus,
}

const SEEK_SETTLE_WINDOW: Duration = Duration::from_millis(1200);
const SEEK_SETTLE_TOLERANCE_MS: i64 = 1500;

/// Updates playback position from async native `MediaPlayer` events unless a recent user seek
/// has not yet settled within `SEEK_SETTLE_WINDOW`.
fn apply_async_position(st: &mut RuntimeState, raw_pos_ms: i64) -> bool {
    let pos = raw_pos_ms.max(0);
    if let Some((target_ms, requested_at)) = st.pending_seek_guard {
        let near_target = (pos - target_ms).abs() <= SEEK_SETTLE_TOLERANCE_MS;
        let expired = requested_at.elapsed() >= SEEK_SETTLE_WINDOW;
        if near_target || expired {
            st.pending_seek_guard = None;
            st.playback.position_ms = pos;
            true
        } else {
            false
        }
    } else {
        st.playback.position_ms = pos;
        true
    }
}

pub fn validate_plain_http_url(raw: &str, locale: Locale) -> Result<String, String> {
    normalize_http_server_url(raw).map_err(|err| match err {
        ServerUrlError::UnsupportedTls => unsupported_tls_message(locale).into(),
        ServerUrlError::Empty
        | ServerUrlError::UnsupportedScheme(_)
        | ServerUrlError::Invalid(_) => invalid_scheme_message(locale).into(),
    })
}

impl RuntimeState {
    fn api_client(&self) -> Option<ApiClient> {
        let url = self.server_url.trim();
        if url.is_empty() {
            None
        } else {
            Some(ApiClient::new(url, self.bearer_token.trim()))
        }
    }

    fn track_credits_for_track(&self, track: &Track) -> Vec<(String, String)> {
        let album_artist_id = self
            .albums
            .iter()
            .find(|a| a.id == track.album_id)
            .and_then(|a| a.album_artist_id);
        resolve_track_credit_pairs(
            track,
            |aid| {
                self.artists
                    .iter()
                    .find(|ar| ar.id == *aid)
                    .map(|ar| ar.name.as_str())
            },
            album_artist_id,
        )
    }

    fn artist_name_for_track(&self, track: &Track) -> String {
        self.track_credits_for_track(track)
            .into_iter()
            .map(|(_, name)| name)
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn artist_id_for_track(&self, track: &Track) -> String {
        self.track_credits_for_track(track)
            .into_iter()
            .next()
            .map(|(id, _)| id)
            .unwrap_or_default()
    }

    fn album_title_for_track(&self, track: &Track) -> String {
        self.albums
            .iter()
            .find(|a| a.id == track.album_id)
            .map(|a| a.title.clone())
            .unwrap_or_default()
    }

    fn to_playable(&self, track: &Track) -> PlayableTrack {
        PlayableTrack {
            id: track.id.to_string(),
            title: track.title.clone(),
            artist: self.artist_name_for_track(track),
            album: self.album_title_for_track(track),
            album_id: track.album_id.to_string(),
            artist_id: self.artist_id_for_track(track),
            duration_ms: track.duration_ms,
            file_format: track.file_format.clone(),
        }
    }

    fn clear_search(&mut self) {
        self.search_tracks.clear();
        self.search_albums.clear();
        self.search_artists.clear();
        self.search_best = None;
    }

    fn apply_search_response(&mut self, resp: SearchResponse) {
        self.search_tracks = resp.tracks;
        self.search_albums = resp.albums;
        self.search_artists = resp.artists;
        self.search_best = resp.best;
    }

    fn record_recent_track_in_memory(&mut self, track_id: &str) -> AppPreferences {
        self.prefs.recent_track_ids.retain(|id| id != track_id);
        self.prefs.recent_track_ids.insert(0, track_id.to_string());
        self.prefs.recent_track_ids.truncate(20);
        self.prefs.clone()
    }
}

pub fn build_android_app(
    config: AppConfig,
) -> Result<(HarmoniaMobileApp, Arc<AppController>), String> {
    let ui = HarmoniaMobileApp::new().map_err(|e| format!("failed to create Slint UI: {}", e))?;
    let insets = bridge::current_safe_insets();
    ui.set_inset_top(insets.top);
    ui.set_inset_bottom(insets.bottom);
    ui.set_inset_left(insets.left);
    ui.set_inset_right(insets.right);
    ui.set_ime_bottom(insets.ime_bottom);
    ui.global::<HarmoniaTheme>()
        .set_font_scale(bridge::current_font_scale());

    let controller = build_controller_internal(config, Some(&ui))?;
    Ok((ui, controller))
}

/// Builds a headless [`AppController`] without initializing a Slint window,
/// allowing isolated multi-threaded integration tests on host platforms.
pub fn build_headless_controller(config: AppConfig) -> Result<Arc<AppController>, String> {
    build_controller_internal(config, None)
}

fn apply_initial_ui_state(
    ui: &HarmoniaMobileApp,
    locale: Locale,
    conn_state: &ConnectionState,
    server_url: &str,
    has_token: bool,
    library_loading: bool,
) {
    apply_locale_to_window(ui, locale);
    sync_languages_ui(ui);
    let default_theme_state = ThemeUiState::default();
    let sys_app = bridge::current_system_appearance();
    sync_theme_props_to_window(
        ui,
        &default_theme_state,
        locale,
        sys_app.reduced_motion,
        true,
        true,
    );
    let status_label = format_connection_status(locale, conn_state);
    ui.set_connected(false);
    ui.set_has_auth_error(false);
    ui.set_offline_cached(false);
    ui.set_library_loading(library_loading);
    ui.set_connection_badge(SharedString::from(status_label.as_str()));
    ui.set_server_url(SharedString::from(server_url));
    ui.set_settings_status_text(SharedString::from(status_label.as_str()));
    ui.set_settings_has_token(has_token);
    ui.set_cache_summary(SharedString::from("0 KiB"));
    let pairing_text = format_pairing_status(locale, &PairingUiStatus::Idle);
    ui.set_pairing_status_text(SharedString::from(pairing_text.as_str()));
    if cfg!(feature = "lite") {
        let s = strings_for(locale);
        ui.set_is_lite(true);
        ui.set_lite_folder_label(SharedString::from(s.lite_no_folder_selected));
        ui.set_lite_scan_status(SharedString::new());
        ui.set_lite_scanning(false);
    }
}

fn build_controller_internal(
    config: AppConfig,
    ui_opt: Option<&HarmoniaMobileApp>,
) -> Result<Arc<AppController>, String> {
    let store = storage::default_secure_store(&config.app_data_dir);
    let cache = Arc::new(LocalCache::open_deferred(&config.app_cache_dir));
    let prefs_path = default_prefs_path(&config.app_data_dir);

    let cfg_locale = config.initial_locale;
    let initial_locale = cfg_locale.unwrap_or_default();
    let enable_sync = if cfg!(feature = "lite") {
        false
    } else {
        config.enable_sync
    };
    let initial_url = if cfg!(feature = "lite") {
        String::new()
    } else {
        config.server_url.unwrap_or_default()
    };
    let initial_token = if cfg!(feature = "lite") {
        String::new()
    } else {
        config.token.unwrap_or_default()
    };
    let initial_conn_state = if initial_url.is_empty() || initial_token.is_empty() {
        ConnectionState::Offline
    } else {
        ConnectionState::Connecting
    };

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(4)
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {}", e))?,
    );

    let sync_active = Arc::new(AtomicBool::new(enable_sync));
    let sync_foreground = Arc::new(AtomicBool::new(true));
    let sys_app = bridge::current_system_appearance();

    let state = Arc::new(Mutex::new(RuntimeState {
        prefs: AppPreferences::default(),
        locale: initial_locale,
        server_url: initial_url.clone(),
        bearer_token: initial_token.clone(),
        device_id: None,
        server_id: None,
        server_name: String::new(),
        endpoint_urls: if initial_url.is_empty() {
            Vec::new()
        } else {
            vec![initial_url.clone()]
        },
        discovered_servers: Vec::new(),
        connection_state: initial_conn_state.clone(),
        offline_cached: false,
        artists: Vec::new(),
        albums: Vec::new(),
        tracks: Vec::new(),
        devices: Vec::new(),
        search_tracks: Vec::new(),
        search_albums: Vec::new(),
        search_artists: Vec::new(),
        search_best: None,
        last_search_query: String::new(),
        search_generation: 0,
        sort_mode: 0,
        selected_album_id: String::new(),
        selected_artist_id: String::new(),
        artwork_pixels: HashMap::new(),
        artwork_versions: HashMap::new(),
        refresh_generation: 0,
        playback: PlaybackState::default(),
        pairing_status: PairingUiStatus::Idle,
        pairing_error: String::new(),
        pairing_request_id: String::new(),
        pairing_needs_manual_capability: false,
        last_handled_qr: None,
        revision_tracker: RevisionTracker::new(),
        ws_sync: WsSyncHandle::default(),
        sync_active: sync_active.clone(),
        sync_foreground: sync_foreground.clone(),
        stream_error: String::new(),
        pending_seek_guard: None,
        theme_ui: ThemeUiState::default(),
        os_prefers_dark: Some(sys_app.is_dark),
        os_reduced_motion: sys_app.reduced_motion,
        playlist_ui: PlaylistUiState::default(),
        deleting_device_id: None,
        devices_error: String::new(),
        #[cfg(not(feature = "lite"))]
        download_capabilities: default_capabilities(),
        #[cfg(not(feature = "lite"))]
        active_network_kind: "other".to_string(),
        #[cfg(not(feature = "lite"))]
        active_stream_quality: "original".to_string(),
        #[cfg(not(feature = "lite"))]
        active_stream_format: String::new(),
        #[cfg(not(feature = "lite"))]
        active_stream_server_url: String::new(),
        #[cfg(not(feature = "lite"))]
        stream_quality_error: String::new(),
        #[cfg(not(feature = "lite"))]
        stream_quality_note: String::new(),
        #[cfg(not(feature = "lite"))]
        session_stream_override: None,
        #[cfg(not(feature = "lite"))]
        pending_session_stream_override: None,
        #[cfg(not(feature = "lite"))]
        selected_download_ids: HashSet::new(),
        storage_status_note: String::new(),
        tailscale_status: bridge::query_tailscale_status(),
    }));

    #[cfg(not(feature = "lite"))]
    let downloads = Arc::new(
        DownloadManager::open(&config.app_data_dir)
            .map_err(|e| format!("failed to open downloads manager: {}", e))?,
    );
    #[cfg(not(feature = "lite"))]
    let _ = crate::stream_cache::init_global_stream_cache(&config.app_cache_dir);

    let controller = Arc::new(AppController {
        runtime,
        store,
        cache,
        app_data_dir: config.app_data_dir.clone(),
        prefs_path,
        state: state.clone(),
        weak_app: ui_opt.map(|u| u.as_weak()).unwrap_or_default(),
        pairing_poll_handle: Mutex::new(None),
        ui_sync_metrics: Arc::new(UiSyncMetrics::default()),
        #[cfg(feature = "lite")]
        lite_playlists: Arc::new(Mutex::new(lite_library::LitePlaylistStore::default())),
        #[cfg(feature = "lite")]
        lite_folder: Arc::new(Mutex::new(None)),
        #[cfg(not(feature = "lite"))]
        downloads,
    });

    let has_ui = ui_opt.is_some();
    if let Some(ui) = ui_opt {
        let weak_insets = ui.as_weak();
        bridge::set_insets_callback(Box::new(move |insets| {
            let weak_cb = weak_insets.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak_cb.upgrade() {
                    ui.set_inset_top(insets.top);
                    ui.set_inset_bottom(insets.bottom);
                    ui.set_inset_left(insets.left);
                    ui.set_inset_right(insets.right);
                    ui.set_ime_bottom(insets.ime_bottom);
                }
            });
        }));

        let weak_font = ui.as_weak();
        bridge::set_font_scale_callback(Box::new(move |font_scale| {
            let weak_cb = weak_font.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak_cb.upgrade() {
                    ui.global::<HarmoniaTheme>().set_font_scale(font_scale);
                }
            });
        }));

        let ctrl_lc = controller.clone();
        bridge::set_lifecycle_callback(Box::new(move |foreground| {
            ctrl_lc.on_lifecycle_changed(foreground);
        }));

        let ctrl_sys = controller.clone();
        bridge::set_system_appearance_callback(Box::new(move |sys| {
            let c = ctrl_sys.clone();
            let _ = slint::invoke_from_event_loop(move || {
                c.set_system_appearance(sys.is_dark, sys.reduced_motion);
            });
        }));

        wire_callbacks(ui, &controller);
        apply_initial_ui_state(
            ui,
            initial_locale,
            &initial_conn_state,
            &initial_url,
            !initial_token.trim().is_empty(),
            enable_sync && !initial_url.is_empty() && !initial_token.is_empty(),
        );
    }

    // Offload Keystore decryption, preferences parsing, snapshot loading, and artwork cache
    // inspection to a Tokio background worker so `ui.run()` can paint the first frame immediately.
    let ctrl_boot = controller.clone();
    let app_data_dir = config.app_data_dir;
    #[cfg(feature = "lite")]
    controller.runtime.spawn(async move {
        let cache = ctrl_boot.cache.clone();
        let prefs_path = ctrl_boot.prefs_path.clone();
        let data_dir = app_data_dir.clone();

        let (disk_prefs, lite_cat, lite_pls, lite_recents, lite_folder) =
            tokio::task::spawn_blocking(move || {
                let _ = std::fs::create_dir_all(&data_dir);
                cache.ensure_dirs();
                let disk_prefs = load_preferences(Some(prefs_path.as_path()));
                let lite_cat = lite_library::load_catalog(&data_dir).ok().flatten();
                let lite_pls =
                    lite_library::LitePlaylistStore::load_playlists(&data_dir).unwrap_or_default();
                let lite_recents =
                    lite_library::load_recently_played(&data_dir).unwrap_or_default();
                let lite_folder = lite_library::load_folder_state(&data_dir).ok().flatten();
                let _ = cache.total_artwork_bytes();
                (disk_prefs, lite_cat, lite_pls, lite_recents, lite_folder)
            })
            .await
            .unwrap_or_else(|_| {
                (
                    AppPreferences::default(),
                    None,
                    lite_library::LitePlaylistStore::default(),
                    Vec::new(),
                    None,
                )
            });

        if let Some(ref cat) = lite_cat {
            playback::register_lite_track_uris(
                cat.tracks
                    .iter()
                    .map(|t| (t.id.to_string(), t.file_path.clone())),
            );
        }

        let playlists_list = lite_pls.list_playlists();
        *ctrl_boot.lite_playlists.lock().unwrap() = lite_pls;
        *ctrl_boot.lite_folder.lock().unwrap() = lite_folder.clone();

        let (has_albums, folder_label, loc_cur) = {
            let mut st = ctrl_boot.state.lock().unwrap();
            if cfg_locale.is_none() {
                if let Some(loc) = disk_prefs.locale.as_deref().and_then(Locale::from_code) {
                    st.locale = loc;
                }
            }
            if st.prefs.locale.is_none() {
                st.prefs.locale = disk_prefs.locale;
            }
            st.prefs.theme = disk_prefs.theme.clone();
            if !st.theme_ui.editor.dirty {
                let mut ed = ThemeEditorState::new(disk_prefs.theme);
                if ed.prefs.appearance_mode == AppearanceMode::System {
                    let resolved = ed.effective_theme(st.os_prefers_dark);
                    ed.prefs.active = resolved.clone();
                    ed.preview = resolved;
                }
                st.theme_ui.editor = ed;
            }
            if !lite_recents.is_empty() {
                st.prefs.recent_track_ids = lite_recents.iter().map(|id| id.to_string()).collect();
            } else if st.prefs.recent_track_ids.is_empty() {
                st.prefs.recent_track_ids = disk_prefs.recent_track_ids;
            }

            if let Some(cat) = lite_cat {
                if st.refresh_generation == 0 {
                    st.artists = cat.artists;
                    st.albums = cat.albums;
                    st.tracks = cat.tracks;
                }
            }
            if st.playlist_ui.playlists.is_empty() && !playlists_list.is_empty() {
                st.playlist_ui.playlists = playlists_list;
            }

            let folder_label = lite_folder
                .as_ref()
                .map(|f| f.folder_name.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| strings_for(st.locale).lite_no_folder_selected.to_string());
            (
                !st.albums.is_empty() || !st.playlist_ui.playlists.is_empty(),
                folder_label,
                st.locale,
            )
        };

        if has_ui {
            let c_ui = ctrl_boot.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = c_ui.weak_app.upgrade() {
                    ui.set_is_lite(true);
                    ui.set_lite_folder_label(SharedString::from(folder_label.as_str()));
                    let _ = loc_cur;
                }
                c_ui.sync_ui_full();
            });
        }

        if has_albums {
            ctrl_boot.preload_cached_artwork_async();
        }
        bridge::restore_saf_folder();
    });

    #[cfg(not(feature = "lite"))]
    controller.runtime.spawn(async move {
        let store = ctrl_boot.store.clone();
        let cache = ctrl_boot.cache.clone();
        let prefs_path = ctrl_boot.prefs_path.clone();

        let (disk_prefs, stored_creds, pending_rec, cached_snapshot, cached_playlists) =
            tokio::task::spawn_blocking(move || {
                let _ = std::fs::create_dir_all(&app_data_dir);
                cache.ensure_dirs();
                let disk_prefs = load_preferences(Some(prefs_path.as_path()));
                let stored_creds = store.load_credentials().ok().flatten();
                let pending_rec = PairingController::new(store).load_pending().ok().flatten();
                let cached_snapshot = cache.load_library_snapshot();
                let cached_playlists = cache.load_playlists_snapshot();
                let _ = cache.total_artwork_bytes();
                (
                    disk_prefs,
                    stored_creds,
                    pending_rec,
                    cached_snapshot,
                    cached_playlists,
                )
            })
            .await
            .unwrap_or_else(|_| (AppPreferences::default(), None, None, None, Vec::new()));

        let (start_pairing_poller, url_cur, sid_cur, eps_cur, tok_cur, loc_cur, has_albums) = {
            let mut st = ctrl_boot.state.lock().unwrap();
            if cfg_locale.is_none() {
                if let Some(loc) = disk_prefs.locale.as_deref().and_then(Locale::from_code) {
                    st.locale = loc;
                }
            }
            if st.prefs.locale.is_none() {
                st.prefs.locale = disk_prefs.locale;
            }
            if st.prefs.device_name.is_none() {
                st.prefs.device_name = disk_prefs.device_name;
            }
            if st.prefs.gapless_hint.is_none() {
                st.prefs.gapless_hint = disk_prefs.gapless_hint;
            }
            if st.prefs.download_quality.is_none() {
                st.prefs.download_quality = disk_prefs.download_quality;
            }
            if st.prefs.download_over_mobile_data.is_none() {
                st.prefs.download_over_mobile_data = disk_prefs.download_over_mobile_data;
            }
            if st.prefs.track_download_quality_overrides.is_empty() {
                st.prefs.track_download_quality_overrides =
                    disk_prefs.track_download_quality_overrides;
            } else {
                for (tid, q) in disk_prefs.track_download_quality_overrides {
                    st.prefs
                        .track_download_quality_overrides
                        .entry(tid)
                        .or_insert(q);
                }
            }
            if st.prefs.stream_auto_network.is_none() {
                st.prefs.stream_auto_network = disk_prefs.stream_auto_network;
            }
            if st.prefs.stream_quality_global.is_none() {
                st.prefs.stream_quality_global = disk_prefs.stream_quality_global;
            }
            if st.prefs.stream_quality_wifi.is_none() {
                st.prefs.stream_quality_wifi = disk_prefs.stream_quality_wifi;
            }
            if st.prefs.stream_quality_mobile.is_none() {
                st.prefs.stream_quality_mobile = disk_prefs.stream_quality_mobile;
            }
            if st.prefs.stream_cache_max_bytes.is_none() {
                st.prefs.stream_cache_max_bytes = disk_prefs.stream_cache_max_bytes;
            }
            if let Some(max_bytes) = st.prefs.stream_cache_max_bytes {
                if let Some(sc) = crate::stream_cache::global_stream_cache() {
                    sc.set_max_bytes(max_bytes);
                }
            }
            st.prefs.theme = disk_prefs.theme.clone();
            if !st.theme_ui.editor.dirty {
                let mut ed = ThemeEditorState::new(disk_prefs.theme);
                if ed.prefs.appearance_mode == AppearanceMode::System {
                    let resolved = ed.effective_theme(st.os_prefers_dark);
                    ed.prefs.active = resolved.clone();
                    ed.preview = resolved;
                }
                st.theme_ui.editor = ed;
            }
            if st.prefs.recent_track_ids.is_empty() {
                st.prefs.recent_track_ids = disk_prefs.recent_track_ids;
            } else {
                for id in disk_prefs.recent_track_ids {
                    if !st.prefs.recent_track_ids.contains(&id) {
                        st.prefs.recent_track_ids.push(id);
                    }
                }
                st.prefs.recent_track_ids.truncate(20);
            }

            if st.server_url.is_empty() {
                if let Some(url) = stored_creds
                    .as_ref()
                    .map(|c| c.server_url.clone())
                    .or(disk_prefs.server_url)
                {
                    st.server_url = url;
                }
            }
            if st.bearer_token.is_empty() {
                if let Some(tok) = stored_creds.as_ref().map(|c| c.bearer_token.clone()) {
                    st.bearer_token = tok;
                }
            }
            if st.device_id.is_none() {
                st.device_id = stored_creds.as_ref().and_then(|c| c.device_id.clone());
            }
            if st.server_id.is_none() {
                st.server_id = stored_creds
                    .as_ref()
                    .and_then(|c| c.server_id.clone())
                    .or(disk_prefs.server_id);
            }
            if st.server_name.is_empty() {
                if let Some(name) = stored_creds.as_ref().and_then(|c| c.server_name.clone()) {
                    st.server_name = name;
                }
            }

            let creds_eps = stored_creds
                .as_ref()
                .map(|c| c.endpoint_urls.as_slice())
                .unwrap_or(&[]);
            let existing_eps = st.endpoint_urls.clone();
            let merged_initial =
                merge_endpoints(&st.server_url, creds_eps, &disk_prefs.endpoint_urls);
            st.endpoint_urls = merge_endpoints(&st.server_url, &existing_eps, &merged_initial);
            st.prefs.server_url = (!st.server_url.is_empty()).then(|| st.server_url.clone());
            st.prefs.server_id = st.server_id.clone();
            st.prefs.endpoint_urls = st.endpoint_urls.clone();

            let mut poll = false;
            if let Some(p) = &pending_rec {
                if matches!(st.pairing_status, PairingUiStatus::Idle)
                    && st.pairing_request_id.is_empty()
                {
                    st.pairing_status = PairingUiStatus::WaitingForApproval;
                    st.pairing_request_id = p.pairing_request_id.clone();
                    poll = enable_sync;
                }
            }

            if let Some(snap) = cached_snapshot {
                if st.refresh_generation == 0
                    && st.artists.is_empty()
                    && st.albums.is_empty()
                    && st.tracks.is_empty()
                {
                    st.artists = snap.artists;
                    st.albums = snap.albums;
                    st.tracks = snap.tracks;
                    st.offline_cached = !st.server_url.is_empty();
                }
            }
            if st.refresh_generation == 0
                && st.playlist_ui.playlists.is_empty()
                && !cached_playlists.is_empty()
            {
                st.playlist_ui.playlists = cached_playlists;
            }

            if enable_sync
                && !st.server_url.is_empty()
                && !st.bearer_token.is_empty()
                && matches!(st.connection_state, ConnectionState::Offline)
            {
                st.connection_state = ConnectionState::Connecting;
            }

            (
                poll,
                st.server_url.clone(),
                st.server_id.clone(),
                st.endpoint_urls.clone(),
                st.bearer_token.clone(),
                st.locale,
                !st.albums.is_empty() || !st.playlist_ui.playlists.is_empty(),
            )
        };

        if has_ui {
            let c_ui = ctrl_boot.clone();
            let _ = slint::invoke_from_event_loop(move || c_ui.sync_ui_full());
        }

        if has_albums {
            ctrl_boot.preload_cached_artwork_async();
        }

        if start_pairing_poller {
            ctrl_boot.start_pairing_poll_loop();
        }

        if enable_sync && !url_cur.is_empty() && !tok_cur.is_empty() {
            match validate_plain_http_url(&url_cur, loc_cur) {
                Ok(_) => {
                    let http = reqwest::Client::builder()
                        .connect_timeout(Duration::from_secs(5))
                        .timeout(Duration::from_secs(6))
                        .build()
                        .unwrap_or_default();
                    let prefer_ts_or_wan = {
                        let net = ctrl_boot.state.lock().unwrap().active_network_kind.clone();
                        net == "cellular" || net == "mobile"
                    };
                    match resolve_server_endpoint_for_network(
                        &http,
                        sid_cur.as_deref(),
                        &url_cur,
                        &eps_cur,
                        prefer_ts_or_wan,
                        !prefer_ts_or_wan,
                        DISCOVERY_DEFAULT_PORT,
                    )
                    .await
                    {
                        Ok((resolved_url, health, merged_eps)) => {
                            let new_sid = (!health.server_id.trim().is_empty())
                                .then(|| health.server_id.clone())
                                .or(sid_cur);
                            let new_sname = if !health.server_name.trim().is_empty() {
                                health.server_name.clone()
                            } else {
                                ctrl_boot.state.lock().unwrap().server_name.clone()
                            };
                            let mut merged_eps = merged_eps;
                            if let Ok(net_info) = ApiClient::new(&resolved_url, &tok_cur)
                                .network_endpoints()
                                .await
                            {
                                let remote_urls: Vec<String> =
                                    net_info.endpoints.into_iter().map(|e| e.url).collect();
                                if !remote_urls.is_empty() {
                                    merged_eps =
                                        merge_endpoints(&resolved_url, &merged_eps, &remote_urls);
                                }
                            }
                            if let Ok(Some(mut creds)) = ctrl_boot.store.load_credentials() {
                                creds.server_url = resolved_url.clone();
                                creds.server_id = new_sid.clone();
                                if !new_sname.is_empty() {
                                    creds.server_name = Some(new_sname.clone());
                                }
                                creds.endpoint_urls = merged_eps.clone();
                                let _ = ctrl_boot.store.save_credentials(&creds);
                            }
                            {
                                let mut st = ctrl_boot.state.lock().unwrap();
                                st.server_url = resolved_url.clone();
                                st.server_id = new_sid.clone();
                                st.server_name = new_sname;
                                st.endpoint_urls = merged_eps.clone();
                                st.bearer_token = tok_cur;
                                st.prefs.server_url = Some(resolved_url);
                                st.prefs.server_id = new_sid;
                                st.prefs.endpoint_urls = merged_eps;
                                let _ = save_preferences(
                                    Some(ctrl_boot.prefs_path.as_path()),
                                    &st.prefs,
                                );
                            }
                            let _ = slint::invoke_from_event_loop({
                                let c = ctrl_boot.clone();
                                move || {
                                    c.sync_connection_and_settings_ui();
                                    c.refresh_all_async();
                                    c.start_ws_sync();
                                }
                            });
                        }
                        Err(EndpointResolutionError::ServerIdentityMismatch { .. }) => {
                            let msg = match loc_cur {
                                Locale::Ru => {
                                    "Обнаружен другой сервер (server_id не совпадает)".to_string()
                                }
                                Locale::En => {
                                    "Connected endpoint belongs to a different server".to_string()
                                }
                            };
                            let mut st = ctrl_boot.state.lock().unwrap();
                            st.connection_state = ConnectionState::AuthError(msg.clone());
                            st.stream_error = msg;
                            drop(st);
                            let c = ctrl_boot.clone();
                            let _ = slint::invoke_from_event_loop(move || {
                                c.sync_connection_and_settings_ui();
                            });
                        }
                        Err(_) => {
                            let c = ctrl_boot.clone();
                            let _ = slint::invoke_from_event_loop(move || {
                                c.refresh_all_async();
                                c.start_ws_sync();
                            });
                        }
                    }
                }
                Err(err) => {
                    let mut st = ctrl_boot.state.lock().unwrap();
                    st.connection_state = ConnectionState::ConnectionFailed(err.clone());
                    st.stream_error = err;
                    drop(st);
                    let c = ctrl_boot.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        c.sync_connection_and_settings_ui();
                    });
                }
            }
        }
    });

    Ok(controller)
}

impl AppController {
    fn persist_prefs_async(&self, prefs: AppPreferences) {
        let path = self.prefs_path.clone();
        #[cfg(feature = "lite")]
        let data_dir = self.app_data_dir.clone();
        #[cfg(feature = "lite")]
        let recent_ids: Vec<Uuid> = prefs
            .recent_track_ids
            .iter()
            .filter_map(|s| Uuid::parse_str(s.trim()).ok())
            .collect();
        self.runtime.spawn_blocking(move || {
            let _ = save_preferences(Some(path.as_path()), &prefs);
            #[cfg(feature = "lite")]
            let _ = lite_library::save_recently_played(&data_dir, &recent_ids);
        });
    }

    #[cfg(feature = "lite")]
    pub fn handle_saf_scan_event(&self, event: bridge::SafScanEvent) {
        match event {
            bridge::SafScanEvent::Complete {
                tree_uri,
                folder_name,
                tracks_json,
            } => {
                let ctrl = self.clone_handle();
                self.runtime.spawn(async move {
                    let data_dir = ctrl.app_data_dir.clone();
                    let cache = ctrl.cache.clone();
                    let tree_for_task = tree_uri.clone();
                    let folder_for_task = folder_name.clone();

                    let res = tokio::task::spawn_blocking(move || {
                        let inputs: Vec<lite_library::SafTrackInput> =
                            serde_json::from_str(&tracks_json)
                                .map_err(|e| format!("failed to parse SAF tracks: {}", e))?;
                        let catalog = lite_library::build_catalog_from_saf(
                            &tree_for_task,
                            &folder_for_task,
                            inputs,
                        );
                        let mut decoded_art: Vec<(String, DecodedArtwork)> = Vec::new();
                        for album in &catalog.albums {
                            let Some(ref art_path) = album.cover_path else {
                                continue;
                            };
                            let Ok(bytes) = std::fs::read(art_path) else {
                                continue;
                            };
                            if let Some(decoded) = decode_artwork(&bytes) {
                                let aid = album.id.to_string();
                                let _ = cache.write_thumbnail(
                                    &aid,
                                    decoded.width,
                                    decoded.height,
                                    &decoded.rgba,
                                );
                                decoded_art.push((aid, decoded));
                            }
                        }
                        lite_library::save_catalog(&data_dir, &catalog)?;
                        let folder_state = lite_library::LiteFolderState {
                            tree_uri: tree_for_task,
                            folder_name: folder_for_task,
                            last_scanned_at: Some(catalog.scanned_at.clone()),
                            track_count: catalog.tracks.len(),
                        };
                        lite_library::save_folder_state(&data_dir, &folder_state)?;
                        Ok::<_, String>((catalog, folder_state, decoded_art))
                    })
                    .await;

                    match res {
                        Ok(Ok((catalog, folder_state, decoded_art))) => {
                            playback::register_lite_track_uris(
                                catalog
                                    .tracks
                                    .iter()
                                    .map(|t| (t.id.to_string(), t.file_path.clone())),
                            );
                            *ctrl.lite_folder.lock().unwrap() = Some(folder_state);
                            ctrl.commit_decoded_artwork(decoded_art);
                            let track_count = catalog.tracks.len();
                            let locale = {
                                let mut st = ctrl.state.lock().unwrap();
                                st.artists = catalog.artists;
                                st.albums = catalog.albums;
                                st.tracks = catalog.tracks;
                                st.refresh_generation = st.refresh_generation.wrapping_add(1);
                                st.locale
                            };
                            let status_text = format_tracks(locale, track_count);
                            let c_ui = ctrl.clone_handle();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(ui) = c_ui.weak_app.upgrade() {
                                    ui.set_lite_scanning(false);
                                    ui.set_lite_folder_label(SharedString::from(
                                        folder_name.as_str(),
                                    ));
                                    ui.set_lite_scan_status(SharedString::from(
                                        status_text.as_str(),
                                    ));
                                }
                                c_ui.sync_catalog_ui();
                            });
                        }
                        Ok(Err(err)) => {
                            let c_ui = ctrl.clone_handle();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(ui) = c_ui.weak_app.upgrade() {
                                    ui.set_lite_scanning(false);
                                    ui.set_lite_scan_status(SharedString::from(err.as_str()));
                                }
                            });
                        }
                        Err(err) => {
                            let msg = err.to_string();
                            let c_ui = ctrl.clone_handle();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(ui) = c_ui.weak_app.upgrade() {
                                    ui.set_lite_scanning(false);
                                    ui.set_lite_scan_status(SharedString::from(msg.as_str()));
                                }
                            });
                        }
                    }
                });
            }
            bridge::SafScanEvent::Error(err) => {
                let c_ui = self.clone_handle();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = c_ui.weak_app.upgrade() {
                        ui.set_lite_scanning(false);
                        ui.set_lite_scan_status(SharedString::from(err.as_str()));
                    }
                });
            }
            bridge::SafScanEvent::Cancelled => {
                let c_ui = self.clone_handle();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = c_ui.weak_app.upgrade() {
                        ui.set_lite_scanning(false);
                    }
                });
            }
        }
    }

    fn commit_decoded_artwork(&self, decoded: Vec<(String, DecodedArtwork)>) {
        if decoded.is_empty() {
            return;
        }
        let mut st = self.state.lock().unwrap();
        for (id, art) in decoded {
            let ver = st
                .artwork_versions
                .get(&id)
                .copied()
                .unwrap_or(0)
                .wrapping_add(1);
            st.artwork_versions.insert(id.clone(), ver);
            st.artwork_pixels.insert(id, art);
        }
    }

    fn preload_cached_artwork_async(&self) {
        let album_ids: Vec<String> = {
            let st = self.state.lock().unwrap();
            st.albums
                .iter()
                .map(|a| a.id.to_string())
                .chain(
                    st.playlist_ui
                        .playlists
                        .iter()
                        .filter(|p| p.has_artwork)
                        .map(|p| playlist_art_cache_key(&p.id.to_string())),
                )
                .filter(|id| !st.artwork_pixels.contains_key(id))
                .collect()
        };
        if album_ids.is_empty() {
            return;
        }
        let ctrl = self.clone_handle();
        let cache = self.cache.clone();
        self.runtime.spawn(async move {
            let decoded = tokio::task::spawn_blocking(move || {
                let mut out = Vec::with_capacity(album_ids.len());
                for id in album_ids {
                    if let Some(img) = load_or_migrate_cached_thumbnail(&cache, &id) {
                        out.push((id, img));
                    }
                }
                out
            })
            .await
            .unwrap_or_default();

            if !decoded.is_empty() {
                let changed_ids: Vec<String> = decoded.iter().map(|(id, _)| id.clone()).collect();
                ctrl.commit_decoded_artwork(decoded);
                let ctrl_ui = ctrl.clone_handle();
                let _ = slint::invoke_from_event_loop(move || {
                    ctrl_ui.sync_artwork_updates_ui(&changed_ids);
                });
            }
        });
    }

    pub fn ui_sync_metrics(&self) -> UiSyncMetricsSnapshot {
        UiSyncMetricsSnapshot {
            full_sync_calls: self.ui_sync_metrics.full_sync_calls.load(Ordering::Relaxed),
            library_tracks_rebuilds: self
                .ui_sync_metrics
                .library_tracks_rebuilds
                .load(Ordering::Relaxed),
            library_tracks_incremental_updates: self
                .ui_sync_metrics
                .library_tracks_incremental_updates
                .load(Ordering::Relaxed),
            library_albums_rebuilds: self
                .ui_sync_metrics
                .library_albums_rebuilds
                .load(Ordering::Relaxed),
            library_artists_rebuilds: self
                .ui_sync_metrics
                .library_artists_rebuilds
                .load(Ordering::Relaxed),
            home_rebuilds: self.ui_sync_metrics.home_rebuilds.load(Ordering::Relaxed),
            album_detail_rebuilds: self
                .ui_sync_metrics
                .album_detail_rebuilds
                .load(Ordering::Relaxed),
            artist_detail_rebuilds: self
                .ui_sync_metrics
                .artist_detail_rebuilds
                .load(Ordering::Relaxed),
            search_rebuilds: self.ui_sync_metrics.search_rebuilds.load(Ordering::Relaxed),
            devices_rebuilds: self
                .ui_sync_metrics
                .devices_rebuilds
                .load(Ordering::Relaxed),
            pairing_rebuilds: self
                .ui_sync_metrics
                .pairing_rebuilds
                .load(Ordering::Relaxed),
            connection_status_updates: self
                .ui_sync_metrics
                .connection_status_updates
                .load(Ordering::Relaxed),
            playback_rebuilds: self
                .ui_sync_metrics
                .playback_rebuilds
                .load(Ordering::Relaxed),
        }
    }

    pub fn sync_connection_and_settings_ui(&self) {
        let Some(ui) = self.weak_app.upgrade() else {
            return;
        };
        let (
            locale,
            conn_state,
            offline_cached,
            server_url,
            server_identity,
            has_token,
            cache_kb,
            stream_err,
        ) = {
            let st = self.state.lock().unwrap();
            let cache_kb = self.cache.cached_artwork_bytes() / 1024;
            (
                st.locale,
                st.connection_state.clone(),
                st.offline_cached,
                st.server_url.clone(),
                format_server_identity(&st),
                !st.bearer_token.trim().is_empty(),
                cache_kb,
                st.stream_error.clone(),
            )
        };
        apply_connection_and_settings_props(
            &ui,
            locale,
            &conn_state,
            offline_cached,
            &server_url,
            &server_identity,
            has_token,
            cache_kb,
            &stream_err,
        );
        self.sync_tailscale_ui();
        self.ui_sync_metrics
            .connection_status_updates
            .fetch_add(1, Ordering::Relaxed);
    }

    pub fn sync_tailscale_ui(&self) {
        let Some(ui) = self.weak_app.upgrade() else {
            return;
        };
        let (locale, ts) = {
            let st = self.state.lock().unwrap();
            (st.locale, st.tailscale_status.clone())
        };
        let (status_text, action_label) = format_tailscale_ui_status(locale, &ts);
        ui.set_tailscale_status_text(SharedString::from(status_text));
        ui.set_tailscale_active(ts.vpn_active);
        ui.set_tailscale_installed(ts.installed);
        ui.set_tailscale_action_label(SharedString::from(action_label));
    }

    pub fn sync_pairing_ui(&self) {
        let Some(ui) = self.weak_app.upgrade() else {
            return;
        };
        let (locale, pairing_status, pairing_req_id, pairing_err, pairing_manual_cap) = {
            let st = self.state.lock().unwrap();
            (
                st.locale,
                st.pairing_status.clone(),
                st.pairing_request_id.clone(),
                st.pairing_error.clone(),
                st.pairing_needs_manual_capability,
            )
        };
        apply_pairing_props(
            &ui,
            locale,
            &pairing_status,
            &pairing_req_id,
            &pairing_err,
            pairing_manual_cap,
        );
        self.ui_sync_metrics
            .pairing_rebuilds
            .fetch_add(1, Ordering::Relaxed);
    }

    pub fn sync_devices_ui(&self) {
        let Some(ui) = self.weak_app.upgrade() else {
            return;
        };
        let (locale, device_id, devices, dev_err) = {
            let st = self.state.lock().unwrap();
            (
                st.locale,
                st.device_id.clone(),
                st.devices.clone(),
                st.devices_error.clone(),
            )
        };
        let revoked_count = devices.iter().filter(|d| d.revoked_at.is_some()).count() as i32;
        let (devs, devs_sub) = build_device_items(locale, device_id.as_deref(), &devices);
        update_or_set_vec_model(ui.get_devices(), devs, |m| ui.set_devices(m));
        ui.set_devices_subtitle(SharedString::from(devs_sub.as_str()));
        ui.set_devices_revoked_count(revoked_count);
        ui.set_devices_error(SharedString::from(dev_err.as_str()));
        self.ui_sync_metrics
            .devices_rebuilds
            .fetch_add(1, Ordering::Relaxed);
    }

    pub fn sync_album_detail_ui(&self) {
        let Some(ui) = self.weak_app.upgrade() else {
            return;
        };
        let sel_album_id = {
            let st = self.state.lock().unwrap();
            st.selected_album_id.clone()
        };
        if sel_album_id.is_empty() {
            ui.set_selected_album_id(SharedString::new());
            ui.set_selected_album(AlbumItem::default());
            update_or_set_vec_model(ui.get_album_tracks(), Vec::new(), |m| {
                ui.set_album_tracks(m)
            });
            self.ui_sync_metrics
                .album_detail_rebuilds
                .fetch_add(1, Ordering::Relaxed);
            return;
        }
        let (locale, alb_opt, rel_artists, album_tracks, art_pixels, art_versions) = {
            let st = self.state.lock().unwrap();
            let sel_uuid = uuid::Uuid::parse_str(&sel_album_id).ok();
            let alb = sel_uuid.and_then(|id| st.albums.iter().find(|a| a.id == id).cloned());
            let mut trs: Vec<Track> = sel_uuid
                .map(|aid| {
                    st.tracks
                        .iter()
                        .filter(|t| t.album_id == aid)
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            trs.sort_by_key(|t| (t.disc_number, t.track_number));
            let mut seen_art_ids = HashSet::new();
            if let Some(aid) = alb.as_ref().and_then(|a| a.album_artist_id) {
                seen_art_ids.insert(aid);
            }
            for tr in &trs {
                for c in &tr.artist_credits {
                    seen_art_ids.insert(c.id);
                }
                for aid in &tr.artist_ids {
                    seen_art_ids.insert(*aid);
                }
            }
            let rel_artists: Vec<Artist> = st
                .artists
                .iter()
                .filter(|ar| seen_art_ids.contains(&ar.id))
                .cloned()
                .collect();
            let mut px = HashMap::new();
            let mut vers = HashMap::new();
            if let Some(art) = st.artwork_pixels.get(&sel_album_id) {
                px.insert(sel_album_id.clone(), art.clone());
                vers.insert(
                    sel_album_id.clone(),
                    st.artwork_versions.get(&sel_album_id).copied().unwrap_or(0),
                );
            }
            (st.locale, alb, rel_artists, trs, px, vers)
        };
        let art_imgs = sync_slint_artwork_cache_map(&art_pixels, &art_versions);
        let albums_slice: &[Album] = alb_opt.as_slice();
        let lookup = CatalogLookup::from_slices(&rel_artists, albums_slice, &album_tracks);
        let sel_alb_item = alb_opt
            .as_ref()
            .map(|a| lookup.album_to_item(locale, a, &art_imgs))
            .unwrap_or_default();
        let alb_tr: Vec<TrackItem> = album_tracks
            .iter()
            .map(|t| lookup.track_to_item(locale, t, &art_imgs))
            .collect();

        ui.set_selected_album_id(SharedString::from(sel_album_id.as_str()));
        ui.set_selected_album(sel_alb_item);
        update_or_set_vec_model(ui.get_album_tracks(), alb_tr, |m| ui.set_album_tracks(m));
        self.ui_sync_metrics
            .album_detail_rebuilds
            .fetch_add(1, Ordering::Relaxed);
        self.sync_downloads_ui();
    }

    pub fn sync_artist_detail_ui(&self) {
        let Some(ui) = self.weak_app.upgrade() else {
            return;
        };
        let sel_artist_id = {
            let st = self.state.lock().unwrap();
            st.selected_artist_id.clone()
        };
        if sel_artist_id.is_empty() {
            ui.set_selected_artist_id(SharedString::new());
            ui.set_selected_artist(ArtistItem::default());
            update_or_set_vec_model(ui.get_artist_albums(), Vec::new(), |m| {
                ui.set_artist_albums(m)
            });
            update_or_set_vec_model(ui.get_artist_tracks(), Vec::new(), |m| {
                ui.set_artist_tracks(m)
            });
            self.ui_sync_metrics
                .artist_detail_rebuilds
                .fetch_add(1, Ordering::Relaxed);
            return;
        }
        let (
            locale,
            artist_opt,
            owned_albums,
            additional_tracks,
            all_rel_tracks,
            rel_albums,
            rel_artists,
            art_pixels,
            art_versions,
        ) = {
            let st = self.state.lock().unwrap();
            let sel_uuid = uuid::Uuid::parse_str(&sel_artist_id).ok();
            let artist = sel_uuid.and_then(|id| st.artists.iter().find(|a| a.id == id).cloned());
            let albums: Vec<Album> = sel_uuid
                .map(|aid| {
                    st.albums
                        .iter()
                        .filter(|a| a.album_artist_id == Some(aid))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            let alb_ids: HashSet<uuid::Uuid> = albums.iter().map(|a| a.id).collect();
            let owned_tracks: Vec<Track> = if alb_ids.is_empty() {
                Vec::new()
            } else {
                st.tracks
                    .iter()
                    .filter(|t| alb_ids.contains(&t.album_id))
                    .cloned()
                    .collect()
            };
            let add_tracks: Vec<Track> = sel_uuid
                .map(|aid| {
                    collect_artist_additional_tracks(aid, &alb_ids, &st.tracks)
                        .into_iter()
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();

            let mut all_seen_tracks = HashSet::new();
            let mut all_tracks = Vec::with_capacity(owned_tracks.len() + add_tracks.len());
            for tr in owned_tracks.into_iter().chain(add_tracks.iter().cloned()) {
                if all_seen_tracks.insert(tr.id) {
                    all_tracks.push(tr);
                }
            }

            let mut needed_alb_ids: HashSet<uuid::Uuid> = alb_ids.clone();
            for tr in &add_tracks {
                needed_alb_ids.insert(tr.album_id);
            }
            let rel_albums: Vec<Album> = st
                .albums
                .iter()
                .filter(|a| needed_alb_ids.contains(&a.id))
                .cloned()
                .collect();

            let mut needed_art_ids = HashSet::new();
            if let Some(id) = sel_uuid {
                needed_art_ids.insert(id);
            }
            for alb in &rel_albums {
                if let Some(owner) = alb.album_artist_id {
                    needed_art_ids.insert(owner);
                }
            }
            for tr in &all_tracks {
                for c in &tr.artist_credits {
                    needed_art_ids.insert(c.id);
                }
                for aid in &tr.artist_ids {
                    needed_art_ids.insert(*aid);
                }
            }
            let rel_artists: Vec<Artist> = st
                .artists
                .iter()
                .filter(|a| needed_art_ids.contains(&a.id))
                .cloned()
                .collect();

            let mut px = HashMap::new();
            let mut vers = HashMap::new();
            for alb in &rel_albums {
                let id_str = alb.id.to_string();
                if let Some(art) = st.artwork_pixels.get(&id_str) {
                    px.insert(id_str.clone(), art.clone());
                    vers.insert(
                        id_str.clone(),
                        st.artwork_versions.get(&id_str).copied().unwrap_or(0),
                    );
                }
            }
            (
                st.locale,
                artist,
                albums,
                add_tracks,
                all_tracks,
                rel_albums,
                rel_artists,
                px,
                vers,
            )
        };
        let art_imgs = sync_slint_artwork_cache_map(&art_pixels, &art_versions);
        let lookup = CatalogLookup::from_slices(&rel_artists, &rel_albums, &all_rel_tracks);
        let sel_art_item = artist_opt
            .as_ref()
            .map(|a| lookup.artist_to_item(locale, a, &art_imgs))
            .unwrap_or_default();
        let art_alb_items: Vec<AlbumItem> = owned_albums
            .iter()
            .map(|a| lookup.album_to_item(locale, a, &art_imgs))
            .collect();
        let art_tr_items: Vec<TrackItem> = additional_tracks
            .iter()
            .map(|t| lookup.track_to_item(locale, t, &art_imgs))
            .collect();

        ui.set_selected_artist_id(SharedString::from(sel_artist_id.as_str()));
        ui.set_selected_artist(sel_art_item);
        update_or_set_vec_model(ui.get_artist_albums(), art_alb_items, |m| {
            ui.set_artist_albums(m)
        });
        update_or_set_vec_model(ui.get_artist_tracks(), art_tr_items, |m| {
            ui.set_artist_tracks(m)
        });
        self.ui_sync_metrics
            .artist_detail_rebuilds
            .fetch_add(1, Ordering::Relaxed);
        self.sync_downloads_ui();
    }

    fn build_search_best_ui(
        locale: Locale,
        lookup: &CatalogLookup<'_>,
        best: Option<&BestSearchResult>,
        arts: &HashMap<String, Image>,
    ) -> (
        SharedString,
        SharedString,
        SharedString,
        SharedString,
        Image,
        bool,
    ) {
        let Some(best_item) = best else {
            return (
                SharedString::new(),
                SharedString::new(),
                SharedString::new(),
                SharedString::new(),
                Image::default(),
                false,
            );
        };
        let ui_strings = strings_for(locale);
        match best_item {
            BestSearchResult::Artist(ar) => {
                let item = lookup.artist_to_item(locale, ar, arts);
                (
                    SharedString::from("artist"),
                    item.id,
                    item.name,
                    item.stats_label,
                    item.artwork,
                    item.has_artwork,
                )
            }
            BestSearchResult::Album(al) => {
                let item = lookup.album_to_item(locale, al, arts);
                let mut parts: Vec<String> = Vec::new();
                if item.artist.trim().is_empty() {
                    parts.push(ui_strings.unknown_artist.to_string());
                } else {
                    parts.push(item.artist.to_string());
                }
                if !item.year_label.trim().is_empty() {
                    parts.push(item.year_label.to_string());
                }
                if !item.track_count_label.trim().is_empty() {
                    parts.push(item.track_count_label.to_string());
                }
                (
                    SharedString::from("album"),
                    item.id,
                    item.title,
                    SharedString::from(parts.join(" · ")),
                    item.artwork,
                    item.has_artwork,
                )
            }
            BestSearchResult::Track(tr) => {
                let item = lookup.track_to_item(locale, tr, arts);
                let artist_disp = if item.artist.trim().is_empty() {
                    ui_strings.unknown_artist.to_string()
                } else {
                    item.artist.to_string()
                };
                let subtitle = if item.album.trim().is_empty() {
                    artist_disp
                } else {
                    format!("{artist_disp} · {}", item.album)
                };
                (
                    SharedString::from("track"),
                    item.id,
                    item.title,
                    SharedString::from(subtitle),
                    item.artwork,
                    item.has_artwork,
                )
            }
        }
    }

    fn apply_search_ui_state(
        ui: &HarmoniaMobileApp,
        locale: Locale,
        lookup: &CatalogLookup<'_>,
        last_query: &str,
        best: Option<&BestSearchResult>,
        search_tracks: &[Track],
        search_albums: &[Album],
        search_artists: &[Artist],
        arts: &HashMap<String, Image>,
    ) {
        let (b_kind, b_id, b_title, b_sub, b_art, b_has_art) =
            Self::build_search_best_ui(locale, lookup, best, arts);
        ui.set_search_best_kind(b_kind);
        ui.set_search_best_id(b_id);
        ui.set_search_best_title(b_title);
        ui.set_search_best_subtitle(b_sub);
        ui.set_search_best_artwork(b_art);
        ui.set_search_best_has_artwork(b_has_art);

        let s_songs: Vec<TrackItem> = search_tracks
            .iter()
            .map(|t| lookup.track_to_item(locale, t, arts))
            .collect();
        let s_albs: Vec<AlbumItem> = search_albums
            .iter()
            .map(|a| lookup.album_to_item(locale, a, arts))
            .collect();
        let s_arts: Vec<ArtistItem> = search_artists
            .iter()
            .map(|a| lookup.artist_to_item(locale, a, arts))
            .collect();
        let s_total =
            (s_songs.len() + s_albs.len() + s_arts.len()).max(usize::from(best.is_some()));
        let s_sub = if last_query.trim().is_empty() {
            String::new()
        } else {
            format_results(locale, s_total)
        };

        update_or_set_vec_model(ui.get_search_songs(), s_songs, |m| ui.set_search_songs(m));
        update_or_set_vec_model(ui.get_search_albums(), s_albs, |m| ui.set_search_albums(m));
        update_or_set_vec_model(ui.get_search_artists(), s_arts, |m| {
            ui.set_search_artists(m)
        });
        ui.set_search_subtitle(SharedString::from(s_sub.as_str()));
    }

    pub fn sync_search_ui(&self) {
        let Some(ui) = self.weak_app.upgrade() else {
            return;
        };
        let (
            locale,
            last_query,
            search_best,
            search_tracks,
            search_albums,
            search_artists,
            all_artists,
            all_albums,
            all_tracks,
            art_pixels,
            art_versions,
        ) = {
            let st = self.state.lock().unwrap();
            let mut needed_albums = HashSet::new();
            if let Some(ref b) = st.search_best {
                match b {
                    BestSearchResult::Album(al) => {
                        needed_albums.insert(al.id.to_string());
                    }
                    BestSearchResult::Track(tr) => {
                        needed_albums.insert(tr.album_id.to_string());
                    }
                    BestSearchResult::Artist(ar) => {
                        for a in &st.albums {
                            if a.album_artist_id == Some(ar.id) {
                                needed_albums.insert(a.id.to_string());
                            }
                        }
                    }
                }
            }
            for a in &st.search_albums {
                needed_albums.insert(a.id.to_string());
            }
            for t in &st.search_tracks {
                needed_albums.insert(t.album_id.to_string());
            }
            for ar in &st.search_artists {
                for a in &st.albums {
                    if a.album_artist_id == Some(ar.id) {
                        needed_albums.insert(a.id.to_string());
                    }
                }
            }
            let mut px = HashMap::new();
            let mut vers = HashMap::new();
            for id in needed_albums {
                if let Some(art) = st.artwork_pixels.get(&id) {
                    px.insert(id.clone(), art.clone());
                    vers.insert(
                        id.clone(),
                        st.artwork_versions.get(&id).copied().unwrap_or(0),
                    );
                }
            }
            (
                st.locale,
                st.last_search_query.clone(),
                st.search_best.clone(),
                st.search_tracks.clone(),
                st.search_albums.clone(),
                st.search_artists.clone(),
                st.artists.clone(),
                st.albums.clone(),
                st.tracks.clone(),
                px,
                vers,
            )
        };

        let art_imgs = sync_slint_artwork_cache_map(&art_pixels, &art_versions);
        let lookup = CatalogLookup::from_slices(&all_artists, &all_albums, &all_tracks);
        Self::apply_search_ui_state(
            &ui,
            locale,
            &lookup,
            &last_query,
            search_best.as_ref(),
            &search_tracks,
            &search_albums,
            &search_artists,
            &art_imgs,
        );
        self.ui_sync_metrics
            .search_rebuilds
            .fetch_add(1, Ordering::Relaxed);
        self.sync_downloads_ui();
    }

    pub fn sync_library_sorted_ui(&self, include_tracks: bool) {
        let Some(ui) = self.weak_app.upgrade() else {
            return;
        };
        let ui_tracks_len = ui.get_library_tracks().row_count();
        let (locale, sort_mode, artists, albums, tracks_opt, art_pixels, art_versions) = {
            let st = self.state.lock().unwrap();
            let need_tracks = include_tracks || ui_tracks_len != st.tracks.len();
            (
                st.locale,
                st.sort_mode,
                st.artists.clone(),
                st.albums.clone(),
                if need_tracks {
                    Some(st.tracks.clone())
                } else {
                    None
                },
                st.artwork_pixels.clone(),
                st.artwork_versions.clone(),
            )
        };
        let art_imgs = sync_slint_artwork_cache_map(&art_pixels, &art_versions);
        let tracks_slice = tracks_opt.as_deref().unwrap_or(&[]);
        let lookup = CatalogLookup::from_slices(&artists, &albums, tracks_slice);
        let lib_albums: Vec<AlbumItem> = sort_albums_refs(&albums, sort_mode)
            .into_iter()
            .map(|a| lookup.album_to_item(locale, a, &art_imgs))
            .collect();
        update_or_set_vec_model(ui.get_library_albums(), lib_albums, |m| {
            ui.set_library_albums(m)
        });
        self.ui_sync_metrics
            .library_albums_rebuilds
            .fetch_add(1, Ordering::Relaxed);

        if let Some(ref tracks) = tracks_opt {
            let lib_tracks: Vec<TrackItem> = sort_tracks_refs(tracks, sort_mode)
                .into_iter()
                .map(|t| lookup.track_to_item(locale, t, &art_imgs))
                .collect();
            update_or_set_vec_model(ui.get_library_tracks(), lib_tracks, |m| {
                ui.set_library_tracks(m)
            });
            self.ui_sync_metrics
                .library_tracks_rebuilds
                .fetch_add(1, Ordering::Relaxed);
        }
        self.sync_downloads_ui();
    }

    pub fn sync_artwork_updates_ui(&self, changed_album_ids: &[String]) {
        if changed_album_ids.is_empty() {
            return;
        }
        let Some(ui) = self.weak_app.upgrade() else {
            return;
        };
        let (
            cache_kb,
            updated_entries,
            artist_album_lookup,
            sel_album_id,
            sel_artist_id,
            cur_track_album_id,
        ) = {
            let st = self.state.lock().unwrap();
            let changed_set: HashSet<&str> = changed_album_ids.iter().map(String::as_str).collect();
            let mut entries = Vec::with_capacity(changed_album_ids.len());
            for id in changed_album_ids {
                if let Some(art) = st.artwork_pixels.get(id) {
                    let ver = st.artwork_versions.get(id).copied().unwrap_or(0);
                    entries.push((id.clone(), ver, art.clone()));
                }
            }
            let mut affected_artists: HashMap<String, String> = HashMap::new();
            for alb in &st.albums {
                let alb_id_str = alb.id.to_string();
                if changed_set.contains(alb_id_str.as_str()) {
                    if let Some(aid) = alb.album_artist_id {
                        let aid_str = aid.to_string();
                        if !affected_artists.contains_key(&aid_str) {
                            if let Some(first_with_art) = st
                                .albums
                                .iter()
                                .filter(|cand| cand.album_artist_id == Some(aid))
                                .find_map(|cand| {
                                    let cid = cand.id.to_string();
                                    st.artwork_pixels.contains_key(&cid).then_some(cid)
                                })
                            {
                                affected_artists.insert(aid_str, first_with_art);
                            }
                        }
                    }
                }
            }
            (
                self.cache.cached_artwork_bytes() / 1024,
                entries,
                affected_artists,
                st.selected_album_id.clone(),
                st.selected_artist_id.clone(),
                st.playback
                    .current_track()
                    .map(|t| t.album_id.clone())
                    .unwrap_or_default(),
            )
        };

        if updated_entries.is_empty() {
            return;
        }

        let updated_imgs = sync_slint_artwork_cache_subset(&updated_entries);
        ui.set_cache_summary(SharedString::from(format!("{} KiB", cache_kb).as_str()));

        let lib_tracks_patched = patch_track_model_artwork(ui.get_library_tracks(), &updated_imgs);
        if lib_tracks_patched > 0 {
            self.ui_sync_metrics
                .library_tracks_incremental_updates
                .fetch_add(1, Ordering::Relaxed);
        }
        patch_track_model_artwork(ui.get_recent_tracks(), &updated_imgs);
        patch_track_model_artwork(ui.get_added_tracks(), &updated_imgs);
        patch_track_model_artwork(ui.get_album_tracks(), &updated_imgs);
        patch_track_model_artwork(ui.get_artist_tracks(), &updated_imgs);
        patch_track_model_artwork(ui.get_search_songs(), &updated_imgs);

        patch_album_model_artwork(ui.get_library_albums(), &updated_imgs);
        patch_album_model_artwork(ui.get_recent_albums(), &updated_imgs);
        patch_album_model_artwork(ui.get_artist_albums(), &updated_imgs);
        patch_album_model_artwork(ui.get_search_albums(), &updated_imgs);

        let artist_imgs: HashMap<String, Image> = artist_album_lookup
            .into_iter()
            .filter_map(|(aid, alb_id)| updated_imgs.get(&alb_id).map(|img| (aid, img.clone())))
            .collect();
        if !artist_imgs.is_empty() {
            patch_artist_model_artwork(ui.get_library_artists(), &artist_imgs);
            patch_artist_model_artwork(ui.get_home_artists(), &artist_imgs);
            patch_artist_model_artwork(ui.get_search_artists(), &artist_imgs);
            if !sel_artist_id.is_empty() {
                if let Some(img) = artist_imgs.get(&sel_artist_id) {
                    let mut item = ui.get_selected_artist();
                    item.artwork = img.clone();
                    item.has_artwork = true;
                    ui.set_selected_artist(item);
                }
            }
        }

        if !sel_album_id.is_empty() {
            if let Some(img) = updated_imgs.get(&sel_album_id) {
                let mut item = ui.get_selected_album();
                item.artwork = img.clone();
                item.has_artwork = true;
                ui.set_selected_album(item);
            }
        }
        if !cur_track_album_id.is_empty() {
            if let Some(img) = updated_imgs.get(&cur_track_album_id) {
                ui.set_current_artwork(img.clone());
                ui.set_has_current_artwork(true);
            }
        }
        if changed_album_ids.iter().any(|id| id.starts_with("pl_")) {
            self.sync_playlists_ui();
        }
    }

    pub fn sync_artwork_cleared_ui(&self) {
        let Some(ui) = self.weak_app.upgrade() else {
            return;
        };
        ANDROID_ART_CACHE.with(|cell| cell.borrow_mut().clear());
        ui.set_cache_summary(SharedString::from("0 KiB"));
        clear_track_model_artwork(ui.get_library_tracks());
        clear_track_model_artwork(ui.get_recent_tracks());
        clear_track_model_artwork(ui.get_added_tracks());
        clear_track_model_artwork(ui.get_album_tracks());
        clear_track_model_artwork(ui.get_artist_tracks());
        clear_track_model_artwork(ui.get_search_songs());

        clear_album_model_artwork(ui.get_library_albums());
        clear_album_model_artwork(ui.get_recent_albums());
        clear_album_model_artwork(ui.get_artist_albums());
        clear_album_model_artwork(ui.get_search_albums());

        clear_artist_model_artwork(ui.get_library_artists());
        clear_artist_model_artwork(ui.get_home_artists());
        clear_artist_model_artwork(ui.get_search_artists());

        let mut sel_alb = ui.get_selected_album();
        if sel_alb.has_artwork {
            sel_alb.artwork = Image::default();
            sel_alb.has_artwork = false;
            ui.set_selected_album(sel_alb);
        }
        let mut sel_art = ui.get_selected_artist();
        if sel_art.has_artwork {
            sel_art.artwork = Image::default();
            sel_art.has_artwork = false;
            ui.set_selected_artist(sel_art);
        }
        ui.set_current_artwork(Image::default());
        self.sync_storage_ui();
        ui.set_has_current_artwork(false);
        self.sync_playlists_ui();
    }

    pub fn sync_catalog_ui(&self) {
        let Some(ui) = self.weak_app.upgrade() else {
            return;
        };
        let (
            locale,
            conn_state,
            offline_cached,
            server_url,
            server_identity,
            has_token,
            cache_kb,
            stream_err,
            sort_mode,
            recent_ids,
            artists,
            albums,
            tracks,
            devices,
            device_id,
            sel_album_id,
            sel_artist_id,
            art_pixels,
            art_versions,
        ) = {
            let st = self.state.lock().unwrap();
            (
                st.locale,
                st.connection_state.clone(),
                st.offline_cached,
                st.server_url.clone(),
                format_server_identity(&st),
                !st.bearer_token.trim().is_empty(),
                self.cache.cached_artwork_bytes() / 1024,
                st.stream_error.clone(),
                st.sort_mode,
                st.prefs.recent_track_ids.clone(),
                st.artists.clone(),
                st.albums.clone(),
                st.tracks.clone(),
                st.devices.clone(),
                st.device_id.clone(),
                st.selected_album_id.clone(),
                st.selected_artist_id.clone(),
                st.artwork_pixels.clone(),
                st.artwork_versions.clone(),
            )
        };

        let art_imgs = sync_slint_artwork_cache_map(&art_pixels, &art_versions);
        let lookup = CatalogLookup::from_slices(&artists, &albums, &tracks);

        let (recent_t, added_t, recent_alb, home_art) = build_home_models(
            locale,
            &lookup,
            &recent_ids,
            &tracks,
            &albums,
            &artists,
            &art_imgs,
        );
        let (lib_alb, lib_art, lib_tr) = build_library_models(
            locale, sort_mode, &lookup, &albums, &artists, &tracks, &art_imgs,
        );
        let (sel_alb_item, alb_tr) =
            build_album_detail_models(locale, &lookup, &sel_album_id, &tracks, &art_imgs);
        let (sel_art_item, art_alb, art_tr) = build_artist_detail_models(
            locale,
            &lookup,
            &sel_artist_id,
            &artists,
            &tracks,
            &art_imgs,
        );
        let (devs, devs_sub) = build_device_items(locale, device_id.as_deref(), &devices);
        let lib_sum = format_catalog_summary(locale, &albums, &tracks, &artists);

        apply_connection_and_settings_props(
            &ui,
            locale,
            &conn_state,
            offline_cached,
            &server_url,
            &server_identity,
            has_token,
            cache_kb,
            &stream_err,
        );
        ui.set_library_summary(SharedString::from(lib_sum.as_str()));

        update_or_set_vec_model(ui.get_recent_tracks(), recent_t, |m| {
            ui.set_recent_tracks(m)
        });
        update_or_set_vec_model(ui.get_added_tracks(), added_t, |m| ui.set_added_tracks(m));
        update_or_set_vec_model(ui.get_recent_albums(), recent_alb, |m| {
            ui.set_recent_albums(m)
        });
        update_or_set_vec_model(ui.get_home_artists(), home_art, |m| ui.set_home_artists(m));
        update_or_set_vec_model(ui.get_library_albums(), lib_alb, |m| {
            ui.set_library_albums(m)
        });
        update_or_set_vec_model(ui.get_library_artists(), lib_art, |m| {
            ui.set_library_artists(m)
        });
        update_or_set_vec_model(ui.get_library_tracks(), lib_tr, |m| {
            ui.set_library_tracks(m)
        });

        ui.set_selected_album_id(SharedString::from(sel_album_id.as_str()));
        ui.set_selected_album(sel_alb_item);
        update_or_set_vec_model(ui.get_album_tracks(), alb_tr, |m| ui.set_album_tracks(m));
        ui.set_selected_artist_id(SharedString::from(sel_artist_id.as_str()));
        ui.set_selected_artist(sel_art_item);
        update_or_set_vec_model(ui.get_artist_albums(), art_alb, |m| ui.set_artist_albums(m));
        update_or_set_vec_model(ui.get_artist_tracks(), art_tr, |m| ui.set_artist_tracks(m));

        let revoked_count = devices.iter().filter(|d| d.revoked_at.is_some()).count() as i32;
        update_or_set_vec_model(ui.get_devices(), devs, |m| ui.set_devices(m));
        ui.set_devices_subtitle(SharedString::from(devs_sub.as_str()));
        ui.set_devices_revoked_count(revoked_count);

        self.ui_sync_metrics
            .connection_status_updates
            .fetch_add(1, Ordering::Relaxed);
        self.ui_sync_metrics
            .home_rebuilds
            .fetch_add(1, Ordering::Relaxed);
        self.ui_sync_metrics
            .library_albums_rebuilds
            .fetch_add(1, Ordering::Relaxed);
        self.ui_sync_metrics
            .library_artists_rebuilds
            .fetch_add(1, Ordering::Relaxed);
        self.ui_sync_metrics
            .library_tracks_rebuilds
            .fetch_add(1, Ordering::Relaxed);
        self.ui_sync_metrics
            .devices_rebuilds
            .fetch_add(1, Ordering::Relaxed);
        if !sel_album_id.is_empty() {
            self.ui_sync_metrics
                .album_detail_rebuilds
                .fetch_add(1, Ordering::Relaxed);
        }
        if !sel_artist_id.is_empty() {
            self.ui_sync_metrics
                .artist_detail_rebuilds
                .fetch_add(1, Ordering::Relaxed);
        }
        self.sync_playlists_ui();
    }

    pub fn sync_ui_full(&self) {
        let Some(ui) = self.weak_app.upgrade() else {
            return;
        };
        let (
            locale,
            conn_state,
            offline_cached,
            server_url,
            server_identity,
            has_token,
            cache_kb,
            sort_mode,
            recent_ids,
            artists,
            albums,
            tracks,
            sel_album_id,
            sel_artist_id,
            search_best,
            search_tracks,
            search_albums,
            search_artists,
            last_search_query,
            devices,
            device_id,
            pairing_status,
            pairing_req_id,
            pairing_err,
            pairing_manual_cap,
            playback_snap_raw,
            cur_credits,
            q_items,
            stream_err,
            art_pixels,
            art_versions,
            theme_ui_state,
            os_reduced_motion,
        ) = {
            let st = self.state.lock().unwrap();
            let (snap_raw, cur_credits, q_items) = extract_playback_snapshot_no_art(&st);
            (
                st.locale,
                st.connection_state.clone(),
                st.offline_cached,
                st.server_url.clone(),
                format_server_identity(&st),
                !st.bearer_token.trim().is_empty(),
                self.cache.cached_artwork_bytes() / 1024,
                st.sort_mode,
                st.prefs.recent_track_ids.clone(),
                st.artists.clone(),
                st.albums.clone(),
                st.tracks.clone(),
                st.selected_album_id.clone(),
                st.selected_artist_id.clone(),
                st.search_best.clone(),
                st.search_tracks.clone(),
                st.search_albums.clone(),
                st.search_artists.clone(),
                st.last_search_query.clone(),
                st.devices.clone(),
                st.device_id.clone(),
                st.pairing_status.clone(),
                st.pairing_request_id.clone(),
                st.pairing_error.clone(),
                st.pairing_needs_manual_capability,
                snap_raw,
                cur_credits,
                q_items,
                st.stream_error.clone(),
                st.artwork_pixels.clone(),
                st.artwork_versions.clone(),
                st.theme_ui.clone(),
                st.os_reduced_motion,
            )
        };

        let art_imgs = sync_slint_artwork_cache_map(&art_pixels, &art_versions);
        let lookup = CatalogLookup::from_slices(&artists, &albums, &tracks);

        let (recent_tracks, added_tracks, recent_albums, home_artists) = build_home_models(
            locale,
            &lookup,
            &recent_ids,
            &tracks,
            &albums,
            &artists,
            &art_imgs,
        );
        let (lib_albums, lib_artists, lib_tracks) = build_library_models(
            locale, sort_mode, &lookup, &albums, &artists, &tracks, &art_imgs,
        );
        let (sel_album, alb_tracks) =
            build_album_detail_models(locale, &lookup, &sel_album_id, &tracks, &art_imgs);
        let (sel_artist, art_albums, art_tracks) = build_artist_detail_models(
            locale,
            &lookup,
            &sel_artist_id,
            &artists,
            &tracks,
            &art_imgs,
        );

        let (devices_items, devices_subtitle) =
            build_device_items(locale, device_id.as_deref(), &devices);
        let library_summary = format_catalog_summary(locale, &albums, &tracks, &artists);
        let cur_art = playback_snap_raw
            .0
            .as_ref()
            .and_then(|t| art_imgs.get(&t.album_id).cloned());
        let mut playback_snap = playback_snap_raw;
        playback_snap.1 = cur_art;

        apply_locale_to_window(&ui, locale);
        sync_languages_ui(&ui);
        let sync_theme_inputs = !theme_ui_state.editor.dirty;
        sync_theme_props_to_window(
            &ui,
            &theme_ui_state,
            locale,
            os_reduced_motion,
            sync_theme_inputs,
            sync_theme_inputs,
        );
        apply_connection_and_settings_props(
            &ui,
            locale,
            &conn_state,
            offline_cached,
            &server_url,
            &server_identity,
            has_token,
            cache_kb,
            &stream_err,
        );
        ui.set_library_summary(SharedString::from(library_summary.as_str()));

        update_or_set_vec_model(ui.get_recent_tracks(), recent_tracks, |m| {
            ui.set_recent_tracks(m)
        });
        update_or_set_vec_model(ui.get_added_tracks(), added_tracks, |m| {
            ui.set_added_tracks(m)
        });
        update_or_set_vec_model(ui.get_recent_albums(), recent_albums, |m| {
            ui.set_recent_albums(m)
        });
        update_or_set_vec_model(ui.get_home_artists(), home_artists, |m| {
            ui.set_home_artists(m)
        });
        update_or_set_vec_model(ui.get_library_albums(), lib_albums, |m| {
            ui.set_library_albums(m)
        });
        update_or_set_vec_model(ui.get_library_artists(), lib_artists, |m| {
            ui.set_library_artists(m)
        });
        update_or_set_vec_model(ui.get_library_tracks(), lib_tracks, |m| {
            ui.set_library_tracks(m)
        });

        ui.set_selected_album_id(SharedString::from(sel_album_id.as_str()));
        ui.set_selected_album(sel_album);
        update_or_set_vec_model(ui.get_album_tracks(), alb_tracks, |m| {
            ui.set_album_tracks(m)
        });
        ui.set_selected_artist_id(SharedString::from(sel_artist_id.as_str()));
        ui.set_selected_artist(sel_artist);
        update_or_set_vec_model(ui.get_artist_albums(), art_albums, |m| {
            ui.set_artist_albums(m)
        });
        update_or_set_vec_model(ui.get_artist_tracks(), art_tracks, |m| {
            ui.set_artist_tracks(m)
        });

        Self::apply_search_ui_state(
            &ui,
            locale,
            &lookup,
            &last_search_query,
            search_best.as_ref(),
            &search_tracks,
            &search_albums,
            &search_artists,
            &art_imgs,
        );

        let revoked_count = devices.iter().filter(|d| d.revoked_at.is_some()).count() as i32;
        update_or_set_vec_model(ui.get_devices(), devices_items, |m| ui.set_devices(m));
        ui.set_devices_subtitle(SharedString::from(devices_subtitle.as_str()));
        ui.set_devices_revoked_count(revoked_count);

        apply_pairing_props(
            &ui,
            locale,
            &pairing_status,
            &pairing_req_id,
            &pairing_err,
            pairing_manual_cap,
        );

        apply_playback_to_ui(&ui, playback_snap, cur_credits, q_items, &stream_err);

        self.ui_sync_metrics
            .full_sync_calls
            .fetch_add(1, Ordering::Relaxed);
        self.ui_sync_metrics
            .connection_status_updates
            .fetch_add(1, Ordering::Relaxed);
        self.ui_sync_metrics
            .home_rebuilds
            .fetch_add(1, Ordering::Relaxed);
        self.ui_sync_metrics
            .library_albums_rebuilds
            .fetch_add(1, Ordering::Relaxed);
        self.ui_sync_metrics
            .library_artists_rebuilds
            .fetch_add(1, Ordering::Relaxed);
        self.ui_sync_metrics
            .library_tracks_rebuilds
            .fetch_add(1, Ordering::Relaxed);
        self.ui_sync_metrics
            .album_detail_rebuilds
            .fetch_add(1, Ordering::Relaxed);
        self.ui_sync_metrics
            .artist_detail_rebuilds
            .fetch_add(1, Ordering::Relaxed);
        self.ui_sync_metrics
            .search_rebuilds
            .fetch_add(1, Ordering::Relaxed);
        self.ui_sync_metrics
            .devices_rebuilds
            .fetch_add(1, Ordering::Relaxed);
        self.ui_sync_metrics
            .pairing_rebuilds
            .fetch_add(1, Ordering::Relaxed);
        self.ui_sync_metrics
            .playback_rebuilds
            .fetch_add(1, Ordering::Relaxed);
        self.sync_playlists_ui();
        self.sync_downloads_ui();
    }

    #[cfg(feature = "lite")]
    pub fn sync_downloads_ui(&self) {
        self.sync_storage_ui();
    }

    #[cfg(not(feature = "lite"))]
    fn download_change_notifier(&self) -> Arc<dyn Fn() + Send + Sync> {
        let c_ui = self.clone_handle();
        Arc::new(move || {
            let c = c_ui.clone_handle();
            let _ = slint::invoke_from_event_loop(move || c.sync_downloads_ui());
        })
    }

    #[cfg(not(feature = "lite"))]
    fn enqueue_single_track_download(
        &self,
        track_id: &str,
        quality_override: Option<String>,
        allow_downgrade: bool,
    ) {
        let (base_url, token, chosen_q, is_unmetered, allow_mobile) = {
            let st = self.state.lock().unwrap();
            let persisted_ov = st
                .prefs
                .track_download_quality_overrides
                .get(track_id)
                .filter(|v| !v.trim().is_empty())
                .cloned();
            let default_q = st
                .prefs
                .download_quality
                .clone()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| "original".to_string());
            let q = quality_override
                .filter(|v| !v.trim().is_empty())
                .or(persisted_ov)
                .unwrap_or(default_q);
            (
                st.server_url.clone(),
                st.bearer_token.clone(),
                q,
                is_network_unmetered_for_downloads(&st.active_network_kind),
                st.prefs.download_over_mobile_data.unwrap_or(false),
            )
        };
        if base_url.trim().is_empty() || token.trim().is_empty() {
            return;
        }
        let on_change = self.download_change_notifier();
        let tid = track_id.to_string();
        let is_failed = self
            .downloads
            .get_record(&tid)
            .map(|r| r.state == DownloadState::Failed)
            .unwrap_or(false);
        let res = if is_failed && !allow_downgrade {
            self.downloads.retry_download_with_policy(
                self.runtime.handle(),
                base_url,
                token,
                tid,
                Some(chosen_q),
                is_unmetered,
                allow_mobile,
                on_change,
            )
        } else {
            self.downloads.enqueue_download_with_options(
                self.runtime.handle(),
                base_url,
                token,
                tid,
                EnqueueOptions {
                    quality_id: chosen_q,
                    allow_downgrade,
                    is_wifi_or_unmetered: is_unmetered,
                    allow_mobile_data: allow_mobile,
                },
                on_change,
            )
        };
        if res.is_ok() {
            self.sync_downloads_ui();
        }
    }

    #[cfg(not(feature = "lite"))]
    pub fn sync_downloads_ui(&self) {
        let Some(ui) = self.weak_app.upgrade() else {
            return;
        };
        let records = self.downloads.all_records();
        let transfer_stats = self.downloads.all_transfer_stats();
        let (locale, default_quality, allow_mobile_dl, caps) = {
            let st = self.state.lock().unwrap();
            let q = st
                .prefs
                .download_quality
                .clone()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| "original".to_string());
            (
                st.locale,
                q,
                st.prefs.download_over_mobile_data.unwrap_or(false),
                st.download_capabilities.clone(),
            )
        };

        let resolved_default = if caps.profiles.iter().any(|p| p.id == default_quality) {
            default_quality
        } else {
            "original".to_string()
        };

        let opts: Vec<DownloadQualityOption> = caps
            .profiles
            .iter()
            .map(|p| DownloadQualityOption {
                id: SharedString::from(p.id.as_str()),
                label: SharedString::from(p.label.as_str()),
            })
            .collect();
        ui.set_download_quality(SharedString::from(resolved_default.as_str()));
        ui.set_download_over_mobile_data(allow_mobile_dl);
        update_or_set_vec_model(ui.get_download_quality_options(), opts.clone(), |m| {
            ui.set_download_quality_options(m)
        });

        let mut downloaded_count = 0usize;
        let mut total_bytes = 0u64;
        for rec in records.values() {
            if rec.state == DownloadState::Downloaded {
                downloaded_count += 1;
                total_bytes = total_bytes.saturating_add(rec.file_size);
            }
        }
        ui.set_downloads_summary(SharedString::from(format_downloads_summary(
            locale,
            downloaded_count,
            total_bytes,
        )));

        let (
            auto_net,
            q_global,
            q_wifi,
            q_mobile,
            net_kind,
            active_q,
            active_fmt,
            sq_err,
            sq_note,
            eff_q,
        ) = {
            let st = self.state.lock().unwrap();
            let auto_net = st.prefs.stream_auto_network.unwrap_or(true);
            let q_global = st
                .prefs
                .stream_quality_global
                .clone()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| "original".to_string());
            let q_wifi = st
                .prefs
                .stream_quality_wifi
                .clone()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| "original".to_string());
            let q_mobile = st
                .prefs
                .stream_quality_mobile
                .clone()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| "original".to_string());
            let eff = effective_stream_quality_for(&st);
            (
                auto_net,
                q_global,
                q_wifi,
                q_mobile,
                st.active_network_kind.clone(),
                st.active_stream_quality.clone(),
                st.active_stream_format.clone(),
                st.stream_quality_error.clone(),
                st.stream_quality_note.clone(),
                eff,
            )
        };
        ui.set_stream_auto_network(auto_net);
        ui.set_stream_quality_global(SharedString::from(q_global.as_str()));
        ui.set_stream_quality_wifi(SharedString::from(q_wifi.as_str()));
        ui.set_stream_quality_mobile(SharedString::from(q_mobile.as_str()));
        ui.set_effective_stream_quality(SharedString::from(eff_q.as_str()));
        ui.set_stream_quality_error(SharedString::from(sq_err.as_str()));
        ui.set_stream_quality_note(SharedString::from(sq_note.as_str()));
        update_or_set_vec_model(ui.get_stream_quality_options(), opts.clone(), |m| {
            ui.set_stream_quality_options(m)
        });
        let s = strings_for(locale);
        let active_label = caps
            .profiles
            .iter()
            .find(|p| p.id == active_q)
            .map(|p| p.label.as_str())
            .unwrap_or(active_q.as_str());
        let badge = if active_fmt.is_empty() {
            active_label.to_string()
        } else {
            format!("{} · {}", active_label, active_fmt.to_ascii_uppercase())
        };
        ui.set_stream_active_badge(SharedString::from(badge.as_str()));
        ui.set_stream_active_summary(SharedString::from(format!(
            "{}: {} · {}: {}",
            s.stream_active_network_label, net_kind, s.stream_active_quality_label, badge
        )));

        sync_track_model_downloads(&ui.get_recent_tracks(), &records);
        sync_track_model_downloads(&ui.get_added_tracks(), &records);
        sync_track_model_downloads(&ui.get_library_tracks(), &records);
        sync_track_model_downloads(&ui.get_album_tracks(), &records);
        sync_track_model_downloads(&ui.get_artist_tracks(), &records);
        sync_track_model_downloads(&ui.get_search_songs(), &records);
        sync_playlist_track_model_downloads(&ui.get_playlist_tracks(), &records);

        // Populate dedicated Downloads screen sections (Active, Queued, Failed, Completed)
        // and aggregate Album / Playlist download progress.
        let (
            active_items,
            queued_items,
            failed_items,
            completed_items,
            any_waiting_wifi,
            screen_summary,
            alb_prog,
            pl_prog,
        ) = {
            let st = self.state.lock().unwrap();
            let active_id = if st.playback.status == PlaybackStatus::Stopped {
                None
            } else {
                st.playback.current_track().map(|t| t.id.as_str())
            };
            let mut active_list: Vec<(u64, DownloadQueueItem)> = Vec::new();
            let mut queued_list: Vec<(u64, DownloadQueueItem)> = Vec::new();
            let mut failed_list: Vec<(u64, DownloadQueueItem)> = Vec::new();
            let mut completed_list: Vec<DownloadQueueItem> = Vec::new();
            let mut waiting_wifi = false;

            for rec in records.values() {
                if rec.state == DownloadState::Cancelled {
                    continue;
                }
                if rec.state == DownloadState::Queued && rec.paused_for_wifi {
                    waiting_wifi = true;
                }
                let meta = st
                    .tracks
                    .iter()
                    .find(|t| t.id.to_string() == rec.track_id)
                    .map(|t| st.to_playable(t));
                let title = meta
                    .as_ref()
                    .map(|t| t.title.clone())
                    .unwrap_or_else(|| rec.track_id.clone());
                let artist = meta
                    .as_ref()
                    .map(|t| t.artist.clone())
                    .filter(|a| !a.is_empty())
                    .unwrap_or_else(|| s.unknown_artist.to_string());
                let album = meta.as_ref().map(|t| t.album.clone()).unwrap_or_default();
                let quality_label = caps
                    .profiles
                    .iter()
                    .find(|p| p.id == rec.quality_id)
                    .map(|p| p.label.clone())
                    .unwrap_or_else(|| rec.quality_id.clone());
                let size_label = match rec.state {
                    DownloadState::Downloaded => format_bytes_human(rec.file_size),
                    DownloadState::Downloading | DownloadState::Queued => match rec.expected_size {
                        Some(exp) if exp > 0 => format!(
                            "{} / {}",
                            format_bytes_human(rec.downloaded_bytes),
                            format_bytes_human(exp)
                        ),
                        _ if rec.downloaded_bytes > 0 => format_bytes_human(rec.downloaded_bytes),
                        _ => String::new(),
                    },
                    DownloadState::Failed => {
                        if rec.downloaded_bytes > 0 {
                            format_bytes_human(rec.downloaded_bytes)
                        } else {
                            String::new()
                        }
                    }
                    DownloadState::Cancelled => String::new(),
                };
                let (speed_label, eta_label) = if rec.state == DownloadState::Downloading {
                    if let Some(stats) = transfer_stats.get(&rec.track_id) {
                        (
                            format_speed_human(stats.bytes_per_sec),
                            stats.eta_secs.map(format_eta_human).unwrap_or_default(),
                        )
                    } else {
                        (String::new(), String::new())
                    }
                } else {
                    (String::new(), String::new())
                };
                let item = DownloadQueueItem {
                    id: SharedString::from(rec.track_id.as_str()),
                    title: SharedString::from(title.as_str()),
                    artist: SharedString::from(artist.as_str()),
                    album: SharedString::from(album.as_str()),
                    state: SharedString::from(rec.state.as_str()),
                    paused_for_wifi: rec.paused_for_wifi,
                    progress: rec.progress(),
                    size_label: SharedString::from(size_label.as_str()),
                    speed_label: SharedString::from(speed_label.as_str()),
                    eta_label: SharedString::from(eta_label.as_str()),
                    quality_label: SharedString::from(quality_label.as_str()),
                    error_text: SharedString::from(rec.error_message.as_deref().unwrap_or("")),
                    is_playing: active_id == Some(rec.track_id.as_str()),
                };
                match rec.state {
                    DownloadState::Downloading => active_list.push((rec.queued_at_ms, item)),
                    DownloadState::Queued => queued_list.push((rec.queued_at_ms, item)),
                    DownloadState::Failed => failed_list.push((rec.queued_at_ms, item)),
                    DownloadState::Downloaded => completed_list.push(item),
                    DownloadState::Cancelled => {}
                }
            }
            active_list.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.title.cmp(&b.1.title)));
            queued_list.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.title.cmp(&b.1.title)));
            failed_list.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.title.cmp(&b.1.title)));
            completed_list.sort_by(|a, b| a.title.cmp(&b.title).then_with(|| a.id.cmp(&b.id)));

            let album_ids: Vec<String> = if st.selected_album_id.is_empty() {
                Vec::new()
            } else {
                st.tracks
                    .iter()
                    .filter(|t| t.album_id.to_string() == st.selected_album_id)
                    .map(|t| t.id.to_string())
                    .collect()
            };
            let pl_ids: Vec<String> = st
                .playlist_ui
                .selected_detail
                .as_ref()
                .filter(|d| d.playlist.id.to_string() == st.playlist_ui.selected_playlist_id)
                .map(|d| {
                    d.tracks
                        .iter()
                        .filter(|e| e.is_available)
                        .filter_map(|e| e.track_id.map(|u| u.to_string()))
                        .collect()
                })
                .unwrap_or_default();

            let dl_break = self.downloads.storage_breakdown();
            let screen_sum = format_storage_downloads_summary(
                locale,
                dl_break.total_bytes,
                dl_break.completed_count,
                dl_break.active_count + dl_break.queued_count,
                dl_break.failed_count,
            );
            (
                active_list.into_iter().map(|(_, i)| i).collect::<Vec<_>>(),
                queued_list.into_iter().map(|(_, i)| i).collect::<Vec<_>>(),
                failed_list.into_iter().map(|(_, i)| i).collect::<Vec<_>>(),
                completed_list,
                waiting_wifi,
                screen_sum,
                self.downloads.batch_progress(&album_ids),
                self.downloads.batch_progress(&pl_ids),
            )
        };
        update_or_set_vec_model(ui.get_downloads_active_list(), active_items, |m| {
            ui.set_downloads_active_list(m)
        });
        update_or_set_vec_model(ui.get_downloads_queued_list(), queued_items, |m| {
            ui.set_downloads_queued_list(m)
        });
        update_or_set_vec_model(ui.get_downloads_failed_list(), failed_items, |m| {
            ui.set_downloads_failed_list(m)
        });
        update_or_set_vec_model(ui.get_downloads_completed_list(), completed_items, |m| {
            ui.set_downloads_completed_list(m)
        });
        ui.set_downloads_waiting_for_wifi(any_waiting_wifi);
        ui.set_downloads_screen_summary(SharedString::from(screen_summary.as_str()));

        let (alb_active, alb_summary) = format_batch_progress_ui(locale, &alb_prog);
        ui.set_album_download_active(alb_active);
        ui.set_album_download_progress(alb_prog.progress);
        ui.set_album_download_summary(SharedString::from(alb_summary.as_str()));

        let (pl_active, pl_summary) = format_batch_progress_ui(locale, &pl_prog);
        ui.set_playlist_download_active(pl_active);
        ui.set_playlist_download_progress(pl_prog.progress);
        ui.set_playlist_download_summary(SharedString::from(pl_summary.as_str()));

        if ui.get_action_sheet_open() {
            let tid = ui.get_action_track_id().to_string();
            if !tid.is_empty() {
                if let Some(rec) = records.get(&tid) {
                    ui.set_action_track_download_state(SharedString::from(rec.state.as_str()));
                    ui.set_action_track_download_progress(rec.progress());
                    ui.set_action_track_download_error(SharedString::from(
                        rec.error_message.as_deref().unwrap_or(""),
                    ));
                    let label = caps
                        .profiles
                        .iter()
                        .find(|p| p.id == rec.quality_id)
                        .map(|p| p.label.clone())
                        .unwrap_or_else(|| rec.quality_id.clone());
                    ui.set_action_track_download_quality_label(SharedString::from(label));
                } else {
                    ui.set_action_track_download_state(SharedString::default());
                    ui.set_action_track_download_progress(0.0);
                    ui.set_action_track_download_error(SharedString::default());
                    ui.set_action_track_download_quality_label(SharedString::default());
                }
            }
        }
        self.sync_storage_ui();
    }

    pub fn active_playing_track_id(&self) -> Option<String> {
        let st = self.state.lock().unwrap();
        if st.playback.status == PlaybackStatus::Stopped {
            None
        } else {
            st.playback.current_track().map(|t| t.id.clone())
        }
    }

    #[cfg(feature = "lite")]
    pub fn sync_storage_ui(&self) {
        let Some(ui) = self.weak_app.upgrade() else {
            return;
        };
        let (art_bytes, art_count) = self.cache.artwork_stats_cached();
        let note = self.state.lock().unwrap().storage_status_note.clone();
        let art_human = format_bytes_human(art_bytes);
        ui.set_cache_summary(SharedString::from(art_human.as_str()));
        ui.set_storage_artwork_cache_summary(SharedString::from(format!(
            "{} ({})",
            art_human, art_count
        )));
        ui.set_storage_status_note(SharedString::from(note.as_str()));
    }

    #[cfg(not(feature = "lite"))]
    pub fn sync_storage_ui(&self) {
        let Some(ui) = self.weak_app.upgrade() else {
            return;
        };
        let dl = self.downloads.storage_breakdown();
        let records = self.downloads.all_records();
        let (art_bytes, art_count) = self.cache.artwork_stats_cached();
        let (sc_bytes, sc_limit_mb) = match crate::stream_cache::global_stream_cache() {
            Some(sc) => {
                let stats = sc.stats();
                let mb = (sc.max_bytes() / (1024 * 1024)).max(32) as i32;
                (stats.total_bytes, mb)
            }
            None => (0u64, 256i32),
        };
        let total_managed = dl
            .total_bytes
            .saturating_add(sc_bytes)
            .saturating_add(art_bytes);

        let art_human = format_bytes_human(art_bytes);
        let locale_for_storage = self.state.lock().unwrap().locale;
        ui.set_cache_summary(SharedString::from(art_human.as_str()));
        ui.set_storage_total_summary(SharedString::from(format_bytes_human(total_managed)));
        ui.set_storage_downloads_summary(SharedString::from(format_storage_downloads_summary(
            locale_for_storage,
            dl.total_bytes,
            dl.completed_count,
            dl.active_count + dl.queued_count,
            dl.failed_count,
        )));
        ui.set_storage_stream_cache_summary(SharedString::from(format!(
            "{} / {} MB",
            format_bytes_human(sc_bytes),
            sc_limit_mb
        )));
        ui.set_storage_artwork_cache_summary(SharedString::from(format!(
            "{} ({})",
            art_human, art_count
        )));
        ui.set_stream_cache_limit_mb(sc_limit_mb);

        if ui.get_stream_cache_limit_options().row_count() != 5 {
            let limit_opts: Vec<StreamCacheLimitOption> = [64, 128, 256, 512, 1024]
                .into_iter()
                .map(|mb| StreamCacheLimitOption {
                    limit_mb: mb,
                    label: SharedString::from(format!("{} MB", mb)),
                })
                .collect();
            update_or_set_vec_model(ui.get_stream_cache_limit_options(), limit_opts, |m| {
                ui.set_stream_cache_limit_options(m)
            });
        }

        let (items, selected_count, note) = {
            let mut st = self.state.lock().unwrap();
            st.selected_download_ids
                .retain(|id| records.contains_key(id));
            let s = strings_for(st.locale);
            let active_id = if st.playback.status == PlaybackStatus::Stopped {
                None
            } else {
                st.playback.current_track().map(|t| t.id.as_str())
            };
            let track_index: HashMap<Uuid, usize> = if records.is_empty() {
                HashMap::new()
            } else {
                st.tracks
                    .iter()
                    .enumerate()
                    .map(|(idx, t)| (t.id, idx))
                    .collect()
            };
            let mut list: Vec<DownloadedTrackItem> = records
                .values()
                .map(|rec| {
                    let meta = Uuid::parse_str(&rec.track_id)
                        .ok()
                        .and_then(|uid| track_index.get(&uid).copied())
                        .map(|idx| st.to_playable(&st.tracks[idx]));
                    let title = meta
                        .as_ref()
                        .map(|t| t.title.clone())
                        .unwrap_or_else(|| rec.track_id.clone());
                    let artist = meta
                        .as_ref()
                        .map(|t| t.artist.clone())
                        .filter(|a| !a.is_empty())
                        .unwrap_or_else(|| s.unknown_artist.to_string());
                    let album = meta.as_ref().map(|t| t.album.clone()).unwrap_or_default();
                    let size_bytes = if rec.file_size > 0 {
                        rec.file_size
                    } else {
                        rec.downloaded_bytes
                    };
                    let quality_label = st
                        .download_capabilities
                        .profiles
                        .iter()
                        .find(|p| p.id == rec.quality_id)
                        .map(|p| p.label.clone())
                        .unwrap_or_else(|| rec.quality_id.clone());
                    let status_label = match rec.state {
                        DownloadState::Downloaded => s.download_state_downloaded,
                        DownloadState::Downloading => s.download_state_downloading,
                        DownloadState::Queued => s.download_state_queued,
                        DownloadState::Failed => s.download_state_failed,
                        DownloadState::Cancelled => s.download_cancel,
                    };
                    let selected = st.selected_download_ids.contains(&rec.track_id);
                    let is_playing = active_id == Some(rec.track_id.as_str());
                    DownloadedTrackItem {
                        id: SharedString::from(rec.track_id.as_str()),
                        title: SharedString::from(title.as_str()),
                        artist: SharedString::from(artist.as_str()),
                        album: SharedString::from(album.as_str()),
                        size_label: SharedString::from(format_bytes_human(size_bytes)),
                        quality_label: SharedString::from(quality_label.as_str()),
                        status_label: SharedString::from(status_label),
                        selected,
                        is_playing,
                    }
                })
                .collect();
            list.sort_by(|a, b| a.title.cmp(&b.title).then_with(|| a.id.cmp(&b.id)));
            let sel_count = st.selected_download_ids.len() as i32;
            (list, sel_count, st.storage_status_note.clone())
        };
        update_or_set_vec_model(ui.get_downloaded_tracks(), items, |m| {
            ui.set_downloaded_tracks(m)
        });
        ui.set_downloaded_selected_count(selected_count);
        ui.set_storage_status_note(SharedString::from(note.as_str()));
    }

    /// Fast UI refresh for playback/queue actions: never rebuilds catalog/album/artist/track lists
    /// or clones full-library artwork models while holding `state.lock()`.
    pub fn sync_playback_ui(&self, include_recent: bool) {
        let Some(ui) = self.weak_app.upgrade() else {
            return;
        };
        let (playback_snap_raw, cur_credits, queue_items, stream_err, cur_art_raw, recent_snapshot) = {
            let st = self.state.lock().unwrap();
            let cur_art_raw = st.playback.current_track().and_then(|t| {
                st.artwork_pixels.get(&t.album_id).map(|art| {
                    (
                        t.album_id.clone(),
                        st.artwork_versions.get(&t.album_id).copied().unwrap_or(0),
                        art.clone(),
                    )
                })
            });
            let (snap_raw, cur_credits, q_items) = extract_playback_snapshot_no_art(&st);
            let recent_snapshot = if include_recent {
                let mut recent_tracks = Vec::new();
                let mut art_entries = Vec::new();
                let mut seen_art = HashSet::new();
                let mut albums = Vec::new();
                let mut seen_alb = HashSet::new();
                let mut artists = Vec::new();
                let mut seen_art_id = HashSet::new();
                for rid in &st.prefs.recent_track_ids {
                    if let Some(tr) = st.tracks.iter().find(|t| t.id.to_string() == *rid) {
                        recent_tracks.push(tr.clone());
                        for c in &tr.artist_credits {
                            if seen_art_id.insert(c.id) {
                                if let Some(ar) = st.artists.iter().find(|x| x.id == c.id) {
                                    artists.push(ar.clone());
                                }
                            }
                        }
                        for &aid in &tr.artist_ids {
                            if seen_art_id.insert(aid) {
                                if let Some(ar) = st.artists.iter().find(|x| x.id == aid) {
                                    artists.push(ar.clone());
                                }
                            }
                        }
                        let alb_id = tr.album_id.to_string();
                        if seen_art.insert(alb_id.clone()) {
                            if let Some(art) = st.artwork_pixels.get(&alb_id) {
                                let ver = st.artwork_versions.get(&alb_id).copied().unwrap_or(0);
                                art_entries.push((alb_id, ver, art.clone()));
                            }
                        }
                        if seen_alb.insert(tr.album_id) {
                            if let Some(alb) = st.albums.iter().find(|a| a.id == tr.album_id) {
                                if let Some(aid) = alb.album_artist_id {
                                    if seen_art_id.insert(aid) {
                                        if let Some(ar) = st.artists.iter().find(|x| x.id == aid) {
                                            artists.push(ar.clone());
                                        }
                                    }
                                }
                                albums.push(alb.clone());
                            }
                        }
                        if recent_tracks.len() >= 4 {
                            break;
                        }
                    }
                }
                Some((st.locale, recent_tracks, albums, artists, art_entries))
            } else {
                None
            };
            (
                snap_raw,
                cur_credits,
                q_items,
                st.stream_error.clone(),
                cur_art_raw,
                recent_snapshot,
            )
        };

        let cur_art = cur_art_raw.and_then(|(id, ver, art)| {
            sync_slint_artwork_cache_subset(&[(id.clone(), ver, art)]).remove(&id)
        });
        let mut playback_snap = playback_snap_raw;
        playback_snap.1 = cur_art;

        if let Some((loc, r_tracks, r_albums, r_artists, r_art_entries)) = recent_snapshot {
            let r_arts = sync_slint_artwork_cache_subset(&r_art_entries);
            let lookup = CatalogLookup::from_slices(&r_artists, &r_albums, &r_tracks);
            let items: Vec<TrackItem> = r_tracks
                .iter()
                .map(|t| lookup.track_to_item(loc, t, &r_arts))
                .collect();
            update_or_set_vec_model(ui.get_recent_tracks(), items, |m| ui.set_recent_tracks(m));
        }
        apply_playback_to_ui(&ui, playback_snap, cur_credits, queue_items, &stream_err);
        self.ui_sync_metrics
            .playback_rebuilds
            .fetch_add(1, Ordering::Relaxed);
        self.sync_storage_ui();
    }

    pub fn refresh_all_async(&self) {
        let (client_opt, my_gen, selected_pid) = {
            let mut st = self.state.lock().unwrap();
            st.refresh_generation = st.refresh_generation.wrapping_add(1);
            let pid = Uuid::parse_str(st.playlist_ui.selected_playlist_id.trim()).ok();
            (st.api_client(), st.refresh_generation, pid)
        };
        let Some(client) = client_opt else {
            return;
        };
        if let Some(ui) = self.weak_app.upgrade() {
            ui.set_library_loading(true);
        }

        let ctrl = self.clone_handle();
        let rt = self.runtime.clone();
        rt.spawn(async move {
            let (artists_res, albums_res, tracks_res, devices_res, rev_res, playlists_res) = tokio::join!(
                client.artists(),
                client.albums(),
                client.tracks(),
                client.devices(),
                client.revision(),
                client.playlists()
            );
            let selected_pl_detail = if let Some(pid) = selected_pid {
                client.playlist_detail(pid).await.ok()
            } else {
                None
            };
            #[cfg(not(feature = "lite"))]
            let dl_caps_opt = ctrl
                .downloads
                .fetch_capabilities(&client.base_url, &client.token)
                .await
                .ok();

            match (artists_res, albums_res, tracks_res) {
                (Ok(artists), Ok(albums), Ok(tracks)) => {
                    let rev = rev_res.map(|r| r.revision).unwrap_or(0);
                    let playlists = playlists_res.unwrap_or_default();
                    let snap = CachedLibrarySnapshot {
                        revision: rev,
                        saved_at_epoch: std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_secs())
                            .unwrap_or(0),
                        artists: artists.clone(),
                        albums: albums.clone(),
                        tracks: tracks.clone(),
                    };
                    let playlists_for_snap = playlists.clone();
                    let cache_for_snap = ctrl.cache.clone();
                    tokio::task::spawn_blocking(move || {
                        let _ = cache_for_snap.save_library_snapshot(&snap);
                        let _ = cache_for_snap.save_playlists_snapshot(&playlists_for_snap);
                    });

                    let mut all_cover_ids: Vec<String> = albums
                        .iter()
                        .filter(|alb| alb.cover_path.is_some())
                        .map(|alb| alb.id.to_string())
                        .collect();
                    let pl_stamps: Vec<(String, String)> = playlists
                        .iter()
                        .filter(|pl| pl.has_artwork)
                        .map(|pl| {
                            let pid = pl.id.to_string();
                            let stamp = pl
                                .artwork_updated_at
                                .clone()
                                .unwrap_or_else(|| pl.revision.to_string());
                            all_cover_ids.push(playlist_art_cache_key(&pid));
                            (pid, stamp)
                        })
                        .collect();

                    let stale_refresh = {
                        let mut st = ctrl.state.lock().unwrap();
                        if st.refresh_generation != my_gen {
                            true
                        } else {
                            st.artists = artists;
                            st.albums = albums;
                            st.tracks = tracks;
                            invalidate_stale_playlist_artwork_cache(
                                &mut st,
                                &ctrl.cache,
                                &playlists,
                            );
                            st.playlist_ui.playlists = playlists.clone();
                            for (pid, stamp) in pl_stamps {
                                st.playlist_ui.artwork_stamps.insert(pid, stamp);
                            }
                            if let Some(d) = selected_pl_detail {
                                apply_playlist_detail_update(&mut st, d);
                            } else if !st.playlist_ui.selected_playlist_id.is_empty()
                                && !playlists
                                    .iter()
                                    .any(|p| p.id.to_string() == st.playlist_ui.selected_playlist_id)
                            {
                                st.playlist_ui.selected_playlist_id.clear();
                                st.playlist_ui.selected_detail = None;
                            }
                            if let Ok(devs) = devices_res {
                                st.devices = devs;
                            }
                            #[cfg(not(feature = "lite"))]
                            if let Some(caps) = dl_caps_opt {
                                st.download_capabilities = caps;
                            }
                            st.connection_state = ConnectionState::Connected;
                            st.offline_cached = false;
                            st.revision_tracker.set_revision(rev);
                            false
                        }
                    };
                    if stale_refresh {
                        return;
                    }

                    // Render catalog UI immediately after lightweight metadata APIs complete.
                    let ctrl_ui = ctrl.clone_handle();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ctrl_ui.weak_app.upgrade() {
                            ui.set_library_loading(false);
                        }
                        ctrl_ui.sync_catalog_ui();
                    });

                    // Phase 2: decode already-cached artwork off the UI thread, then download missing
                    // covers with bounded concurrency without delaying catalog availability.
                    let needed_ids: Vec<String> = {
                        let st = ctrl.state.lock().unwrap();
                        if st.refresh_generation != my_gen {
                            return;
                        }
                        all_cover_ids
                            .into_iter()
                            .filter(|id| !st.artwork_pixels.contains_key(id))
                            .collect()
                    };
                    if needed_ids.is_empty() {
                        return;
                    }

                    let cache_for_disk = ctrl.cache.clone();
                    let (cached_decoded, missing_ids) = tokio::task::spawn_blocking(move || {
                        let mut decoded = Vec::new();
                        let mut missing = Vec::new();
                        for id in needed_ids {
                            if let Some(img) =
                                load_or_migrate_cached_thumbnail(&cache_for_disk, &id)
                            {
                                decoded.push((id, img));
                                continue;
                            }
                            missing.push(id);
                        }
                        (decoded, missing)
                    })
                    .await
                    .unwrap_or_default();

                    if !cached_decoded.is_empty() {
                        if ctrl.state.lock().unwrap().refresh_generation != my_gen {
                            return;
                        }
                        let changed_ids: Vec<String> =
                            cached_decoded.iter().map(|(id, _)| id.clone()).collect();
                        ctrl.commit_decoded_artwork(cached_decoded);
                        let ctrl_ui = ctrl.clone_handle();
                        let _ = slint::invoke_from_event_loop(move || {
                            ctrl_ui.sync_artwork_updates_ui(&changed_ids);
                        });
                    }

                    if missing_ids.is_empty() {
                        return;
                    }

                    use futures_util::stream::{self, StreamExt};
                    let downloaded_decoded: Vec<(String, DecodedArtwork)> =
                        stream::iter(missing_ids)
                            .map(|id| {
                                download_artwork_thumbnail_for_id(
                                    client.client.clone(),
                                    client.base_url.clone(),
                                    client.token.clone(),
                                    ctrl.cache.clone(),
                                    id,
                                )
                            })
                            .buffer_unordered(4)
                            .filter_map(|x| async move { x })
                            .collect()
                            .await;

                    if !downloaded_decoded.is_empty() {
                        if ctrl.state.lock().unwrap().refresh_generation != my_gen {
                            return;
                        }
                        let changed_ids: Vec<String> =
                            downloaded_decoded.iter().map(|(id, _)| id.clone()).collect();
                        ctrl.commit_decoded_artwork(downloaded_decoded);
                        let ctrl_ui = ctrl.clone_handle();
                        let _ = slint::invoke_from_event_loop(move || {
                            ctrl_ui.sync_artwork_updates_ui(&changed_ids);
                        });
                    }
                }
                (Err(SharedError::Unauthorized), _, _)
                | (_, Err(SharedError::Unauthorized), _)
                | (_, _, Err(SharedError::Unauthorized)) => {
                    ctrl.stop_ws_sync();
                    {
                        let mut st = ctrl.state.lock().unwrap();
                        st.connection_state = ConnectionState::AuthError("401 Unauthorized".into());
                    }
                    let ctrl_ui = ctrl.clone_handle();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ctrl_ui.weak_app.upgrade() {
                            ui.set_library_loading(false);
                        }
                        ctrl_ui.sync_connection_and_settings_ui();
                    });
                }
                (e1, e2, e3) => {
                    let msg = e1
                        .err()
                        .or_else(|| e2.err())
                        .or_else(|| e3.err())
                        .map(|e| e.to_string())
                        .unwrap_or_else(|| "network error".into());
                    let fallback = ctrl.cache.load_library_snapshot();
                    let catalog_loaded = {
                        let mut st = ctrl.state.lock().unwrap();
                        st.connection_state = ConnectionState::ConnectionFailed(msg);
                        if let Some(snap) = fallback {
                            let was_empty = st.tracks.is_empty() && st.albums.is_empty();
                            st.artists = snap.artists;
                            st.albums = snap.albums;
                            st.tracks = snap.tracks;
                            st.offline_cached = true;
                            was_empty
                        } else {
                            false
                        }
                    };
                    let ctrl_ui = ctrl.clone_handle();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ctrl_ui.weak_app.upgrade() {
                            ui.set_library_loading(false);
                        }
                        if catalog_loaded {
                            ctrl_ui.sync_catalog_ui();
                        } else {
                            ctrl_ui.sync_connection_and_settings_ui();
                        }
                    });
                }
            }
        });
    }

    pub fn refresh_library_blocking(&self) -> Result<(), String> {
        let client_opt = self.state.lock().unwrap().api_client();
        let Some(client) = client_opt else {
            return Err("server_url is empty".into());
        };
        let rt = self.runtime.clone();
        let (artists, albums, tracks, devices, rev, decoded_art) = rt.block_on(async {
            let (artists_res, albums_res, tracks_res, devices_res, rev_res) = tokio::join!(
                client.artists(),
                client.albums(),
                client.tracks(),
                client.devices(),
                client.revision()
            );
            let artists = artists_res.map_err(|e| e.to_string())?;
            let albums = albums_res.map_err(|e| e.to_string())?;
            let tracks = tracks_res.map_err(|e| e.to_string())?;
            let devices = devices_res.unwrap_or_default();
            let rev = rev_res.map(|r| r.revision).unwrap_or(0);
            use futures_util::stream::{self, StreamExt};
            let cover_ids: Vec<String> = albums
                .iter()
                .filter(|alb| alb.cover_path.is_some())
                .map(|alb| alb.id.to_string())
                .collect();
            let art: Vec<(String, DecodedArtwork)> = stream::iter(cover_ids)
                .map(|id| {
                    let cache = self.cache.clone();
                    let http = client.client.clone();
                    let base = client.base_url.clone();
                    let token = client.token.clone();
                    async move {
                        let cache_r = cache.clone();
                        let id_r = id.clone();
                        if let Ok(Some(art)) = tokio::task::spawn_blocking(move || {
                            load_or_migrate_cached_thumbnail(&cache_r, &id_r)
                        })
                        .await
                        {
                            return Some((id, art));
                        }
                        let url = format!("{}/api/v1/artwork/{}", base, id);
                        let resp = http.get(&url).bearer_auth(&token).send().await.ok()?;
                        if !resp.status().is_success() {
                            return None;
                        }
                        let bytes = resp.bytes().await.ok()?;
                        tokio::task::spawn_blocking(move || {
                            decode_and_cache_thumbnail(&cache, &id, &bytes).map(|img| (id, img))
                        })
                        .await
                        .ok()
                        .flatten()
                    }
                })
                .buffer_unordered(4)
                .filter_map(|x| async move { x })
                .collect()
                .await;
            Ok::<_, String>((artists, albums, tracks, devices, rev, art))
        })?;

        let snap = CachedLibrarySnapshot {
            revision: rev,
            saved_at_epoch: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
            artists: artists.clone(),
            albums: albums.clone(),
            tracks: tracks.clone(),
        };
        let _ = self.cache.save_library_snapshot(&snap);

        {
            let mut st = self.state.lock().unwrap();
            st.artists = artists;
            st.albums = albums;
            st.tracks = tracks;
            st.devices = devices;
            st.connection_state = ConnectionState::Connected;
            st.offline_cached = false;
            st.revision_tracker.set_revision(rev);
        }
        self.commit_decoded_artwork(decoded_art);
        self.sync_catalog_ui();
        Ok(())
    }

    pub fn search_blocking(&self, query: &str) {
        let trimmed = query.trim().to_string();
        let (gen, client_opt, all_albums, all_artists, all_tracks) = {
            let mut st = self.state.lock().unwrap();
            st.search_generation = st.search_generation.saturating_add(1);
            st.last_search_query = trimmed.clone();
            if trimmed.is_empty() {
                st.clear_search();
            }
            (
                st.search_generation,
                st.api_client(),
                st.albums.clone(),
                st.artists.clone(),
                st.tracks.clone(),
            )
        };
        if trimmed.is_empty() {
            if let Some(ui) = self.weak_app.upgrade() {
                ui.set_search_loading(false);
                ui.set_search_error(SharedString::new());
            }
            self.sync_search_ui();
            return;
        }
        let offline_resp = search_catalog(&all_artists, &all_albums, &all_tracks, &trimmed);
        if let Some(client) = client_opt {
            let res = self.runtime.block_on(client.search_catalog(&trimmed));
            let mut st = self.state.lock().unwrap();
            if st.search_generation != gen {
                return;
            }
            match res {
                Ok(resp) => {
                    st.apply_search_response(resp);
                    if let Some(ui) = self.weak_app.upgrade() {
                        ui.set_search_loading(false);
                        ui.set_search_error(SharedString::new());
                    }
                }
                Err(e) => {
                    st.apply_search_response(offline_resp);
                    if let Some(ui) = self.weak_app.upgrade() {
                        ui.set_search_loading(false);
                        ui.set_search_error(SharedString::from(e.to_string()));
                    }
                }
            }
        } else {
            let mut st = self.state.lock().unwrap();
            if st.search_generation == gen {
                st.apply_search_response(offline_resp);
            }
            if let Some(ui) = self.weak_app.upgrade() {
                ui.set_search_loading(false);
            }
        }
        self.sync_search_ui();
    }

    fn execute_search_now(&self, query: String) {
        let trimmed = query.trim().to_string();
        let (gen, client_opt, all_albums, all_artists, all_tracks) = {
            let mut st = self.state.lock().unwrap();
            st.search_generation = st.search_generation.saturating_add(1);
            st.last_search_query = trimmed.clone();
            if trimmed.is_empty() {
                st.clear_search();
            }
            (
                st.search_generation,
                st.api_client(),
                st.albums.clone(),
                st.artists.clone(),
                st.tracks.clone(),
            )
        };

        if trimmed.is_empty() {
            if let Some(ui) = self.weak_app.upgrade() {
                ui.set_search_loading(false);
                ui.set_search_error(SharedString::new());
            }
            self.sync_search_ui();
            return;
        }

        // Apply instant local catalog matches immediately while remote search runs
        let offline_resp = search_catalog(&all_artists, &all_albums, &all_tracks, &trimmed);
        {
            let mut st = self.state.lock().unwrap();
            if st.search_generation == gen {
                st.apply_search_response(offline_resp.clone());
            }
        }
        self.sync_search_ui();

        if let Some(client) = client_opt {
            if let Some(ui) = self.weak_app.upgrade() {
                ui.set_search_loading(true);
                ui.set_search_error(SharedString::new());
            }
            let c_bg = self.clone_handle();
            self.runtime.spawn(async move {
                let res = client.search_catalog(&trimmed).await;
                let mut err_text = None::<String>;
                let stale = {
                    let mut st = c_bg.state.lock().unwrap();
                    if st.search_generation != gen {
                        true
                    } else {
                        match res {
                            Ok(resp) => {
                                st.apply_search_response(resp);
                            }
                            Err(e) => {
                                st.apply_search_response(offline_resp);
                                err_text = Some(e.to_string());
                            }
                        }
                        false
                    }
                };
                if !stale {
                    let c_ui = c_bg.clone_handle();
                    let _ = slint::invoke_from_event_loop(move || {
                        let still_current = c_ui.state.lock().unwrap().search_generation == gen;
                        if !still_current {
                            return;
                        }
                        if let Some(ui) = c_ui.weak_app.upgrade() {
                            ui.set_search_loading(false);
                            ui.set_search_error(
                                err_text.map(SharedString::from).unwrap_or_default(),
                            );
                        }
                        c_ui.sync_search_ui();
                    });
                }
            });
        } else if let Some(ui) = self.weak_app.upgrade() {
            ui.set_search_loading(false);
        }
    }

    pub fn set_locale_and_persist(&self, raw_code: &str) {
        let Some(locale) = Locale::from_code(raw_code) else {
            return;
        };
        let prefs = {
            let mut st = self.state.lock().unwrap();
            st.locale = locale;
            st.theme_ui.error.clear();
            st.prefs.locale = Some(locale.code().into());
            st.prefs.clone()
        };
        self.persist_prefs_async(prefs);
        self.sync_ui_full();
    }

    pub fn sync_theme_ui(&self, sync_hex: bool, sync_rgb: bool) {
        let Some(ui) = self.weak_app.upgrade() else {
            return;
        };
        let (theme_state, locale, os_reduced_motion) = {
            let st = self.state.lock().unwrap();
            (st.theme_ui.clone(), st.locale, st.os_reduced_motion)
        };
        sync_theme_props_to_window(
            &ui,
            &theme_state,
            locale,
            os_reduced_motion,
            sync_hex,
            sync_rgb,
        );
    }

    pub fn set_appearance_mode(&self, raw_mode: &str) {
        let mode = AppearanceMode::from_str_lossy(raw_mode);
        let prefs = {
            let mut st = self.state.lock().unwrap();
            st.theme_ui.error.clear();
            let os_dark = st.os_prefers_dark;
            let tp = st.theme_ui.editor.set_appearance_mode(mode, os_dark);
            st.prefs.theme = tp;
            st.prefs.clone()
        };
        self.persist_prefs_async(prefs);
        self.sync_theme_ui(true, true);
    }

    pub fn set_reduced_motion_mode(&self, raw_mode: &str) {
        let ov = parse_reduced_motion_mode(raw_mode);
        let prefs = {
            let mut st = self.state.lock().unwrap();
            let tp = st.theme_ui.editor.set_reduced_motion_override(ov);
            st.prefs.theme = tp;
            st.prefs.clone()
        };
        self.persist_prefs_async(prefs);
        self.sync_theme_ui(false, false);
    }

    pub fn set_system_appearance(&self, is_dark: bool, reduced_motion: bool) {
        {
            let mut st = self.state.lock().unwrap();
            st.os_prefers_dark = Some(is_dark);
            st.os_reduced_motion = reduced_motion;
            if !st.theme_ui.editor.dirty
                && st.theme_ui.editor.prefs.appearance_mode == AppearanceMode::System
            {
                let resolved = st.theme_ui.editor.effective_theme(st.os_prefers_dark);
                st.theme_ui.editor.prefs.active = resolved.clone();
                st.theme_ui.editor.preview = resolved;
            }
        }
        self.sync_theme_ui(true, true);
    }

    pub fn start_ws_sync(&self) {
        let (locale, url, tok, active, fg) = {
            let st = self.state.lock().unwrap();
            (
                st.locale,
                st.server_url.clone(),
                st.bearer_token.clone(),
                st.sync_active.clone(),
                st.sync_foreground.clone(),
            )
        };
        if url.is_empty() || tok.is_empty() {
            self.stop_ws_sync();
            return;
        }
        if let Err(err) = validate_plain_http_url(&url, locale) {
            self.stop_ws_sync();
            let mut st = self.state.lock().unwrap();
            st.connection_state = ConnectionState::ConnectionFailed(err.clone());
            st.stream_error = err;
            drop(st);
            self.sync_connection_and_settings_ui();
            return;
        }

        active.store(true, Ordering::SeqCst);
        let rt_handle = self.runtime.handle().clone();
        let ctrl = self.clone_handle();
        let res = {
            let mut st = self.state.lock().unwrap();
            st.ws_sync
                .restart(&rt_handle, url, tok, active, fg, move |msg| match msg {
                    SyncMessage::Connected { revision } => {
                        let need_refresh = {
                            let mut st = ctrl.state.lock().unwrap();
                            let prev = st.revision_tracker.last_revision();
                            st.revision_tracker.set_revision(revision);
                            revision > prev
                        };
                        if need_refresh {
                            ctrl.refresh_all_async();
                        }
                    }
                    SyncMessage::Event(ev) => {
                        let (apply, is_playlist_event) = {
                            let mut st = ctrl.state.lock().unwrap();
                            (
                                st.revision_tracker.should_apply(&ev),
                                ev.r#type.starts_with("playlist."),
                            )
                        };
                        if apply {
                            if is_playlist_event {
                                ctrl.refresh_playlists_async();
                            } else {
                                ctrl.refresh_all_async();
                            }
                        }
                    }
                    SyncMessage::Disconnected(reason) => {
                        if reason == "unauthorized" {
                            ctrl.stop_ws_sync();
                            {
                                let mut st = ctrl.state.lock().unwrap();
                                st.connection_state =
                                    ConnectionState::AuthError("401 Unauthorized".into());
                            }
                            let c_ui = ctrl.clone_handle();
                            let _ = slint::invoke_from_event_loop(move || {
                                c_ui.sync_connection_and_settings_ui();
                            });
                        }
                    }
                })
        };
        if let Err(err) = res {
            let mut st = self.state.lock().unwrap();
            st.connection_state = ConnectionState::ConnectionFailed(err);
        }
    }

    pub fn stop_ws_sync(&self) {
        let mut st = self.state.lock().unwrap();
        st.sync_active.store(false, Ordering::SeqCst);
        st.ws_sync.stop();
    }

    pub fn set_foreground(&self, foreground: bool) {
        let st = self.state.lock().unwrap();
        st.sync_foreground.store(foreground, Ordering::SeqCst);
    }

    pub fn on_lifecycle_changed(&self, foreground: bool) {
        self.set_foreground(foreground);
        if foreground {
            let insets = bridge::current_safe_insets();
            let sys = bridge::current_system_appearance();
            let ctrl = self.clone_handle();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = ctrl.weak_app.upgrade() {
                    ui.set_inset_top(insets.top);
                    ui.set_inset_bottom(insets.bottom);
                    ui.set_inset_left(insets.left);
                    ui.set_inset_right(insets.right);
                }
                ctrl.set_system_appearance(sys.is_dark, sys.reduced_motion);
                ctrl.sync_connection_and_settings_ui();
                ctrl.sync_playback_ui(false);
            });
        }
    }

    pub fn is_sync_active(&self) -> bool {
        self.state
            .lock()
            .unwrap()
            .sync_active
            .load(Ordering::SeqCst)
    }

    pub fn is_foreground(&self) -> bool {
        self.state
            .lock()
            .unwrap()
            .sync_foreground
            .load(Ordering::SeqCst)
    }

    pub fn is_ws_running(&self) -> bool {
        self.state.lock().unwrap().ws_sync.is_running()
    }

    pub fn play_track_by_id(&self, track_id: &str) {
        let (track, url, tok, prefs) = {
            let mut st = self.state.lock().unwrap();
            let Some(found) = st
                .tracks
                .iter()
                .find(|t| t.id.to_string() == track_id)
                .cloned()
            else {
                return;
            };
            let playable = st.to_playable(&found);
            st.playback.play_single(playable.clone());
            let prefs = st.record_recent_track_in_memory(track_id);
            st.stream_error.clear();
            (
                playable,
                st.server_url.clone(),
                st.bearer_token.clone(),
                prefs,
            )
        };
        self.persist_prefs_async(prefs);
        self.dispatch_play(&track, &url, &tok);
        self.sync_playback_ui(true);
    }

    pub fn play_album_by_id(&self, album_id: &str, shuffle: bool) {
        let (track_opt, url, tok, prefs_opt) = {
            let mut st = self.state.lock().unwrap();
            let mut album_tracks: Vec<&Track> = st
                .tracks
                .iter()
                .filter(|t| t.album_id.to_string() == album_id)
                .collect();
            album_tracks.sort_by_key(|t| (t.disc_number, t.track_number));
            let playables: Vec<PlayableTrack> = album_tracks
                .into_iter()
                .map(|t| st.to_playable(t))
                .collect();
            let started = st.playback.play_collection(playables, shuffle);
            let prefs_opt = started
                .as_ref()
                .map(|tr| st.record_recent_track_in_memory(&tr.id));
            st.stream_error.clear();
            (
                started,
                st.server_url.clone(),
                st.bearer_token.clone(),
                prefs_opt,
            )
        };
        let has_recent = prefs_opt.is_some();
        if let Some(prefs) = prefs_opt {
            self.persist_prefs_async(prefs);
        }
        if let Some(tr) = track_opt {
            self.dispatch_play(&tr, &url, &tok);
        }
        self.sync_playback_ui(has_recent);
    }

    /// Dispatches playback to Android's foreground `HarmoniaAudioService` using the single
    /// authenticated HTTP Range `MediaPlayer` path (no redundant concurrent `symphonia` probe).
    fn dispatch_play(&self, track: &PlayableTrack, url: &str, tok: &str) {
        #[cfg(not(feature = "lite"))]
        let stream_quality = {
            let mut st = self.state.lock().unwrap();
            let eff = effective_stream_quality_for(&st);
            st.stream_quality_note.clear();
            st.stream_quality_error.clear();
            st.pending_session_stream_override = None;
            if crate::playback::downloaded_track_path(&track.id).is_some() {
                st.active_stream_quality = "local".to_string();
                st.active_stream_format = track.file_format.clone();
                st.active_stream_server_url.clear();
                st.stream_quality_note = strings_for(st.locale)
                    .stream_local_download_note
                    .to_string();
            } else {
                st.active_stream_quality = eff.clone();
                st.active_stream_format = if eff.starts_with("mp3_") {
                    "mp3".to_string()
                } else {
                    track.file_format.clone()
                };
                st.active_stream_server_url = url.trim().trim_end_matches('/').to_string();
            }
            eff
        };
        #[cfg(feature = "lite")]
        let stream_quality = "original".to_string();

        let (resolved_target, _, _) = crate::playback::resolve_platform_play_target_with_quality(
            url,
            tok,
            track,
            None,
            &stream_quality,
        );
        let is_local_file = crate::playback::is_local_file_target(&resolved_target);
        if !cfg!(feature = "lite") && !is_local_file && (url.is_empty() || tok.is_empty()) {
            return;
        }
        let (locale, vol) = {
            let mut st = self.state.lock().unwrap();
            st.pending_seek_guard = None;
            (st.locale, st.playback.volume)
        };
        if !cfg!(feature = "lite") && !is_local_file {
            if let Err(err) = validate_plain_http_url(url, locale) {
                let mut st = self.state.lock().unwrap();
                st.playback.status = PlaybackStatus::Error(err.clone());
                st.stream_error = err;
                return;
            }
        }
        let state_snapshot = Arc::new(Mutex::new(PlaybackState {
            volume: vol,
            ..PlaybackState::default()
        }));
        crate::playback::dispatch_platform_play_with_quality(
            &state_snapshot,
            url,
            tok,
            track,
            &stream_quality,
        );
        #[cfg(not(feature = "lite"))]
        {
            let ctrl_ui = self.clone_handle();
            let _ = slint::invoke_from_event_loop(move || ctrl_ui.sync_downloads_ui());
        }
    }

    #[cfg(not(feature = "lite"))]
    pub fn switch_active_stream_quality(&self, explicit_quality: Option<&str>) {
        let switch_req = {
            let mut st = self.state.lock().unwrap();
            if st.active_network_kind == "offline" {
                if explicit_quality.is_some() {
                    st.stream_quality_error =
                        "Offline: cannot switch streaming quality right now.".to_string();
                }
                return;
            }

            let prev_override = st.session_stream_override.clone();
            if let Some(q) = explicit_quality {
                let valid = st.download_capabilities.profiles.iter().any(|p| p.id == q);
                if !valid {
                    st.stream_quality_error =
                        format!("Streaming profile '{}' is unavailable on this server", q);
                    return;
                }
                st.session_stream_override = Some(q.to_string());
                st.stream_quality_error.clear();
            }

            let target_q = effective_stream_quality_for(&st);
            let Some(tr) = st.playback.current_track().cloned() else {
                st.pending_session_stream_override = None;
                return;
            };
            if crate::playback::downloaded_track_path(&tr.id).is_some() {
                st.pending_session_stream_override = None;
                st.stream_quality_note = strings_for(st.locale)
                    .stream_local_download_note
                    .to_string();
                return;
            }
            if matches!(
                st.playback.status,
                PlaybackStatus::Stopped | PlaybackStatus::Error(_)
            ) {
                st.pending_session_stream_override = None;
                return;
            }

            let url = st.server_url.clone();
            let normalized_url = url.trim().trim_end_matches('/').to_string();
            // Skip redundant switches when both quality and server endpoint are unchanged.
            if target_q == st.active_stream_quality && normalized_url == st.active_stream_server_url
            {
                st.pending_session_stream_override = None;
                st.stream_quality_error.clear();
                return;
            }

            if explicit_quality.is_some() {
                st.pending_session_stream_override = Some(prev_override);
            } else {
                st.pending_session_stream_override = None;
            }
            let pos_ms = st.playback.position_ms.max(0);
            let tok = st.bearer_token.clone();
            st.stream_quality_note.clear();
            Some((tr, url, tok, target_q, pos_ms))
        };

        if let Some((tr, url, tok, target_q, pos_ms)) = switch_req {
            let (stream_url, resolved_tok, _) =
                crate::playback::resolve_platform_play_target_with_quality(
                    &url, &tok, &tr, None, &target_q,
                );
            if !stream_url.is_empty() && !crate::playback::is_local_file_target(&stream_url) {
                bridge::audio_switch_quality(&stream_url, &resolved_tok, &tr.id, pos_ms);
            }
        }
        let ctrl_ui = self.clone_handle();
        let _ = slint::invoke_from_event_loop(move || ctrl_ui.sync_downloads_ui());
    }

    /// Commits a normalized seek ratio `[0.0, 1.0]`, updating UI state immediately while
    /// guarding against stale asynchronous `MediaPlayer.currentPosition` ticks during settle.
    pub fn seek_to_ratio(&self, ratio: f32) {
        let target_ms = {
            let mut st = self.state.lock().unwrap();
            let ms = st.playback.seek_ratio(ratio);
            st.pending_seek_guard = Some((ms, Instant::now()));
            ms
        };
        bridge::audio_seek_ms(target_ms);
        self.sync_playback_ui(false);
    }

    /// Processes playback lifecycle events from `HarmoniaAudioService` directly in Rust
    /// without depending on a live Slint UI event loop or `NativeActivity`, then schedules a
    /// best-effort UI refresh when a foreground window is attached.
    pub fn handle_platform_playback_event(&self, event: &str, pos_ms: i64) {
        let mut refresh_ui = false;
        let mut refresh_recent = false;
        let mut next_play: Option<(PlayableTrack, String, String)> = None;
        let mut prefs_to_save: Option<AppPreferences> = None;

        match event {
            "position" => {
                let snap = {
                    let mut st = self.state.lock().unwrap();
                    if st.playback.current_track().is_none() {
                        st.pending_seek_guard = None;
                        None
                    } else if apply_async_position(&mut st, pos_ms) {
                        let settled_pos = st.playback.position_ms;
                        let dur = st.playback.duration_ms.max(1);
                        let prog = (settled_pos as f32 / dur as f32).clamp(0.0, 1.0);
                        Some((prog, format_duration(settled_pos)))
                    } else {
                        None
                    }
                };
                if let Some((prog, elapsed)) = snap {
                    let weak = self.weak_app.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = weak.upgrade() {
                            ui.set_playback_progress(prog);
                            ui.set_elapsed_text(SharedString::from(elapsed.as_str()));
                        }
                    });
                }
                return;
            }
            "playing" => {
                let mut st = self.state.lock().unwrap();
                st.playback.status = PlaybackStatus::Playing;
                apply_async_position(&mut st, pos_ms);
                st.stream_error.clear();
                #[cfg(not(feature = "lite"))]
                {
                    st.stream_quality_error.clear();
                }
                refresh_ui = true;
            }
            "paused" => {
                let mut st = self.state.lock().unwrap();
                st.playback.status = PlaybackStatus::Paused;
                apply_async_position(&mut st, pos_ms);
                refresh_ui = true;
            }
            "completed" | "next" => {
                let (next_tr, url, tok, prefs_opt) = {
                    let mut st = self.state.lock().unwrap();
                    st.pending_seek_guard = None;
                    let tr = st.playback.next_track();
                    let prefs_opt = tr
                        .as_ref()
                        .map(|item| st.record_recent_track_in_memory(&item.id));
                    st.stream_error.clear();
                    (
                        tr,
                        st.server_url.clone(),
                        st.bearer_token.clone(),
                        prefs_opt,
                    )
                };
                prefs_to_save = prefs_opt;
                refresh_recent = prefs_to_save.is_some();
                if let Some(tr) = next_tr {
                    next_play = Some((tr, url, tok));
                } else {
                    bridge::audio_stop();
                }
                refresh_ui = true;
            }
            "prev" => {
                let (prev_tr, url, tok, prefs_opt) = {
                    let mut st = self.state.lock().unwrap();
                    st.pending_seek_guard = None;
                    let tr = st.playback.prev_track();
                    let prefs_opt = tr
                        .as_ref()
                        .map(|item| st.record_recent_track_in_memory(&item.id));
                    st.stream_error.clear();
                    (
                        tr,
                        st.server_url.clone(),
                        st.bearer_token.clone(),
                        prefs_opt,
                    )
                };
                prefs_to_save = prefs_opt;
                refresh_recent = prefs_to_save.is_some();
                if let Some(tr) = prev_tr {
                    next_play = Some((tr, url, tok));
                }
                refresh_ui = true;
            }
            "quality_switched" => {
                #[cfg(not(feature = "lite"))]
                {
                    let mut st = self.state.lock().unwrap();
                    st.stream_quality_error.clear();
                    st.pending_session_stream_override = None;
                    st.active_stream_server_url =
                        st.server_url.trim().trim_end_matches('/').to_string();
                    apply_async_position(&mut st, pos_ms);
                }
                let ctrl_ui = self.clone_handle();
                let _ = slint::invoke_from_event_loop(move || ctrl_ui.sync_downloads_ui());
            }
            "quality_switch_failed" => {
                if pos_ms == -3 {
                    // Cancelled or superseded by a newer switch/track/stop: ignore silently.
                    return;
                }
                #[cfg(not(feature = "lite"))]
                {
                    let detail = crate::stream_cache::last_stream_error();
                    let mut st = self.state.lock().unwrap();
                    if let Some(prev_override) = st.pending_session_stream_override.take() {
                        st.session_stream_override = prev_override;
                    }
                    st.stream_quality_error = format_quality_switch_error(pos_ms, &detail);
                }
                let ctrl_ui = self.clone_handle();
                let _ = slint::invoke_from_event_loop(move || ctrl_ui.sync_downloads_ui());
            }
            "error" => {
                let mut st = self.state.lock().unwrap();
                st.pending_seek_guard = None;
                let msg = if pos_ms == -1 {
                    unsupported_tls_message(st.locale).to_string()
                } else {
                    format!("Android playback error ({})", pos_ms)
                };
                st.playback.status = PlaybackStatus::Error(msg.clone());
                st.stream_error = msg;
                refresh_ui = true;
            }
            _ => {}
        }

        if let Some(prefs) = prefs_to_save {
            self.persist_prefs_async(prefs);
        }

        if let Some((tr, url, tok)) = next_play {
            self.dispatch_play(&tr, &url, &tok);
        }

        if refresh_ui {
            let ctrl_ui = self.clone_handle();
            let _ = slint::invoke_from_event_loop(move || ctrl_ui.sync_playback_ui(refresh_recent));
        }
    }

    fn clone_handle(&self) -> Arc<Self> {
        Arc::new(Self {
            runtime: self.runtime.clone(),
            store: self.store.clone(),
            cache: self.cache.clone(),
            app_data_dir: self.app_data_dir.clone(),
            prefs_path: self.prefs_path.clone(),
            state: self.state.clone(),
            weak_app: self.weak_app.clone(),
            pairing_poll_handle: Mutex::new(None),
            ui_sync_metrics: self.ui_sync_metrics.clone(),
            #[cfg(feature = "lite")]
            lite_playlists: self.lite_playlists.clone(),
            #[cfg(feature = "lite")]
            lite_folder: self.lite_folder.clone(),
            #[cfg(not(feature = "lite"))]
            downloads: self.downloads.clone(),
        })
    }

    pub fn stop_pairing_poll_loop(&self) {
        if let Some(handle) = self.pairing_poll_handle.lock().unwrap().take() {
            handle.abort();
        }
    }

    /// Starts automatic background polling for a pending Pairing v3 request so credentials
    /// arrive and seal into Keystore automatically once approved on Desktop (no manual hex entry).
    pub fn start_pairing_poll_loop(&self) {
        self.stop_pairing_poll_loop();
        let c = self.clone_handle();
        let handle = self.runtime.spawn(async move {
            loop {
                let keep_going = {
                    let st = c.state.lock().unwrap();
                    matches!(
                        st.pairing_status,
                        PairingUiStatus::WaitingForApproval | PairingUiStatus::ReceivingCredentials
                    )
                };
                if !keep_going {
                    break;
                }
                let pairing = PairingController::new(c.store.clone());
                let res = pairing.poll_and_complete(None).await;
                let done = match &res {
                    Ok(PairingOutcome::Connected { .. })
                    | Ok(PairingOutcome::Expired)
                    | Ok(PairingOutcome::Rejected)
                    | Ok(PairingOutcome::RequestApprovedPendingCapability) => true,
                    Err(PairingError::DeliveryExpired)
                    | Err(PairingError::NoPendingPairing)
                    | Err(PairingError::RequestRejected)
                    | Err(PairingError::Crypto(_))
                    | Err(PairingError::Storage(_)) => true,
                    _ => false,
                };
                let c_ui = c.clone_handle();
                let _ = slint::invoke_from_event_loop(move || {
                    c_ui.apply_pairing_poll_result(res);
                });
                if done {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(1500)).await;
            }
        });
        *self.pairing_poll_handle.lock().unwrap() = Some(handle);
    }

    fn apply_pairing_poll_result(&self, res: Result<PairingOutcome, PairingError>) {
        let mut should_refresh = false;
        {
            let mut st = self.state.lock().unwrap();
            match res {
                Ok(PairingOutcome::Connected {
                    server_url,
                    device_id,
                }) => {
                    st.server_url = server_url.clone();
                    st.device_id = Some(device_id);
                    if let Ok(Some(creds)) = self.store.load_credentials() {
                        st.bearer_token = creds.bearer_token.clone();
                        st.server_id = creds.server_id.clone();
                        st.server_name = creds.server_name.clone().unwrap_or_default();
                        st.endpoint_urls = creds.endpoint_urls.clone();
                    }
                    st.prefs.server_url = Some(server_url);
                    st.prefs.server_id = st.server_id.clone();
                    st.prefs.endpoint_urls = st.endpoint_urls.clone();
                    let _ = save_preferences(Some(self.prefs_path.as_path()), &st.prefs);
                    st.pairing_status = PairingUiStatus::Connected;
                    st.pairing_request_id.clear();
                    st.pairing_error.clear();
                    st.pairing_needs_manual_capability = false;
                    st.connection_state = ConnectionState::Connecting;
                    should_refresh = true;
                }
                Ok(PairingOutcome::StillPending) => {
                    st.pairing_status = PairingUiStatus::WaitingForApproval;
                    st.pairing_error.clear();
                }
                Ok(PairingOutcome::RequestApprovedPendingCapability) => {
                    st.pairing_status = PairingUiStatus::RequestApproved;
                    st.pairing_needs_manual_capability = true;
                }
                Ok(PairingOutcome::Expired) | Err(PairingError::DeliveryExpired) => {
                    st.pairing_status = PairingUiStatus::Expired;
                    st.pairing_request_id.clear();
                    st.pairing_needs_manual_capability = false;
                }
                Ok(PairingOutcome::Rejected) | Err(PairingError::RequestRejected) => {
                    st.pairing_status = PairingUiStatus::Rejected;
                    st.pairing_request_id.clear();
                    st.pairing_needs_manual_capability = false;
                }
                Ok(PairingOutcome::WaitingForApproval { request_id, .. }) => {
                    st.pairing_request_id = request_id;
                    st.pairing_status = PairingUiStatus::WaitingForApproval;
                }
                Err(PairingError::UnauthorizedOrNotYetApproved) => {
                    st.pairing_status = PairingUiStatus::WaitingForApproval;
                    st.pairing_needs_manual_capability = true;
                }
                Err(PairingError::Api(e)) => {
                    st.pairing_status = PairingUiStatus::WaitingForApproval;
                    st.pairing_error = e.to_string();
                }
                Err(e) => {
                    st.pairing_status = PairingUiStatus::Failed(e.to_string());
                    st.pairing_error = e.to_string();
                }
            }
        }
        if let Some(ui) = self.weak_app.upgrade() {
            ui.set_pairing_busy(false);
            if should_refresh {
                ui.set_pairing_open(false);
            }
        }
        self.sync_pairing_ui();
        if should_refresh {
            self.sync_connection_and_settings_ui();
            self.stop_pairing_poll_loop();
            self.refresh_all_async();
            self.start_ws_sync();
        }
    }
}

fn wire_callbacks(ui: &HarmoniaMobileApp, ctrl: &Arc<AppController>) {
    #[cfg(feature = "lite")]
    {
        let ctrl_saf = ctrl.clone();
        bridge::set_saf_scan_callback(Box::new(move |ev| {
            ctrl_saf.handle_saf_scan_event(ev);
        }));

        let ctrl_pick = ctrl.clone();
        ui.on_select_music_folder(move || {
            if let Some(ui) = ctrl_pick.weak_app.upgrade() {
                ui.set_lite_scanning(true);
                ui.set_lite_scan_status(SharedString::new());
            }
            bridge::launch_saf_folder_picker();
        });

        let ctrl_rescan = ctrl.clone();
        ui.on_rescan_music_folder(move || {
            if let Some(ui) = ctrl_rescan.weak_app.upgrade() {
                ui.set_lite_scanning(true);
                ui.set_lite_scan_status(SharedString::new());
            }
            bridge::rescan_saf_folder();
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_locale_selected(move |code| {
            ctrl.set_locale_and_persist(code.as_str());
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_appearance_mode_selected(move |raw_mode| {
            ctrl.set_appearance_mode(raw_mode.as_str());
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_reduced_motion_mode_selected(move |raw_mode| {
            ctrl.set_reduced_motion_mode(raw_mode.as_str());
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_theme_target_selected(move |raw_target| {
            {
                let mut st = ctrl.state.lock().unwrap();
                let tgt = ThemeColorTarget::from_str_lossy(raw_target.as_str());
                st.theme_ui.editor.target = tgt;
                let slot = match tgt {
                    ThemeColorTarget::Accent => ThemeColorSlot::AccentPrimary,
                    ThemeColorTarget::Background => ThemeColorSlot::BgMain,
                };
                st.theme_ui.editor.select_slot(slot);
                st.theme_ui.error.clear();
            }
            ctrl.sync_theme_ui(true, true);
        });
    }
    {
        let ctrl = ctrl.clone();
        ui.on_theme_slot_selected(move |raw_slot| {
            {
                let mut st = ctrl.state.lock().unwrap();
                let slot = ThemeColorSlot::from_str_lossy(raw_slot.as_str());
                st.theme_ui.editor.select_slot(slot);
                st.theme_ui.error.clear();
            }
            ctrl.sync_theme_ui(true, true);
        });
    }
    {
        let ctrl = ctrl.clone();
        ui.on_theme_hsv_changed(move |h, sv_s, v| {
            {
                let mut st = ctrl.state.lock().unwrap();
                let _report = st.theme_ui.editor.apply_slot_hsv(h, sv_s, v);
                st.theme_ui.error.clear();
            }
            ctrl.sync_theme_ui(true, true);
        });
    }
    {
        let ctrl = ctrl.clone();
        ui.on_theme_hex_submitted(move |hex| {
            let applied = {
                let mut st = ctrl.state.lock().unwrap();
                let loc = st.locale;
                match st.theme_ui.editor.apply_slot_hex(hex.as_str()) {
                    Ok(_) => {
                        st.theme_ui.error.clear();
                        true
                    }
                    Err(e) => {
                        st.theme_ui.error = format_theme_validation_error(loc, &e).to_string();
                        false
                    }
                }
            };
            ctrl.sync_theme_ui(false, applied);
        });
    }
    {
        let ctrl = ctrl.clone();
        ui.on_theme_rgb_submitted(move |r, g, b| {
            let applied = {
                let mut st = ctrl.state.lock().unwrap();
                let loc = st.locale;
                match st
                    .theme_ui
                    .editor
                    .apply_slot_rgb(r.as_str(), g.as_str(), b.as_str())
                {
                    Ok(_) => {
                        st.theme_ui.error.clear();
                        true
                    }
                    Err(e) => {
                        st.theme_ui.error = format_theme_validation_error(loc, &e).to_string();
                        false
                    }
                }
            };
            ctrl.sync_theme_ui(applied, false);
        });
    }
    {
        let ctrl = ctrl.clone();
        ui.on_theme_hsl_submitted(move |h, s, l| {
            let applied = {
                let mut st = ctrl.state.lock().unwrap();
                let loc = st.locale;
                match parse_hsl_channels(h.as_str(), s.as_str(), l.as_str()) {
                    Ok(rgb) => {
                        let _report = st.theme_ui.editor.apply_slot_color(rgb);
                        st.theme_ui.error.clear();
                        true
                    }
                    Err(e) => {
                        st.theme_ui.error = format_theme_validation_error(loc, &e).to_string();
                        false
                    }
                }
            };
            ctrl.sync_theme_ui(applied, applied);
        });
    }
    {
        let ctrl = ctrl.clone();
        ui.on_theme_save(move || {
            let prefs_opt = {
                let mut st = ctrl.state.lock().unwrap();
                let loc = st.locale;
                match st.theme_ui.editor.commit_preview() {
                    Ok(prefs) => {
                        st.theme_ui.error.clear();
                        st.prefs.theme = prefs;
                        Some(st.prefs.clone())
                    }
                    Err(e) => {
                        st.theme_ui.error = format_theme_validation_error(loc, &e).to_string();
                        None
                    }
                }
            };
            if let Some(prefs) = prefs_opt {
                ctrl.persist_prefs_async(prefs);
            }
            ctrl.sync_theme_ui(true, true);
        });
    }
    {
        let ctrl = ctrl.clone();
        ui.on_theme_cancel_preview(move || {
            {
                let mut st = ctrl.state.lock().unwrap();
                st.theme_ui.editor.cancel_preview();
                st.theme_ui.error.clear();
            }
            ctrl.sync_theme_ui(true, true);
        });
    }
    {
        let ctrl = ctrl.clone();
        ui.on_theme_reset_slot(move || {
            {
                let mut st = ctrl.state.lock().unwrap();
                st.theme_ui.editor.reset_active_slot();
                st.theme_ui.error.clear();
            }
            ctrl.sync_theme_ui(true, true);
        });
    }
    {
        let ctrl = ctrl.clone();
        ui.on_theme_reset_default(move || {
            let prefs = {
                let mut st = ctrl.state.lock().unwrap();
                st.theme_ui.error.clear();
                let tp = st.theme_ui.editor.reset_default();
                st.prefs.theme = tp;
                st.prefs.clone()
            };
            ctrl.persist_prefs_async(prefs);
            ctrl.sync_theme_ui(true, true);
        });
    }
    {
        let ctrl = ctrl.clone();
        ui.on_theme_preview_suggestion(move || {
            {
                let mut st = ctrl.state.lock().unwrap();
                let slot = st.theme_ui.editor.active_slot;
                let report = st.theme_ui.editor.contrast_report();
                let target_slot = report
                    .suggestion_for(slot)
                    .map(|_| slot)
                    .or_else(|| report.issues.first().map(|i| i.slot));
                if let Some(ts) = target_slot {
                    st.theme_ui.editor.preview_contrast_suggestion(ts);
                }
            }
            ctrl.sync_theme_ui(true, true);
        });
    }
    {
        let ctrl = ctrl.clone();
        ui.on_theme_apply_suggestion(move || {
            {
                let mut st = ctrl.state.lock().unwrap();
                let slot = st.theme_ui.editor.active_slot;
                let report = st.theme_ui.editor.contrast_report();
                let target_slot = report
                    .suggestion_for(slot)
                    .map(|_| slot)
                    .or_else(|| report.issues.first().map(|i| i.slot));
                if let Some(ts) = target_slot {
                    st.theme_ui.editor.apply_contrast_suggestion(ts);
                }
                st.theme_ui.error.clear();
            }
            ctrl.sync_theme_ui(true, true);
        });
    }
    {
        let ctrl = ctrl.clone();
        ui.on_theme_acknowledge_low_contrast(move || {
            {
                let mut st = ctrl.state.lock().unwrap();
                st.theme_ui.editor.acknowledge_low_contrast();
                st.theme_ui.error.clear();
            }
            ctrl.sync_theme_ui(false, false);
        });
    }
    {
        let ctrl = ctrl.clone();
        ui.on_theme_select_palette(move |id| {
            let prefs_opt = {
                let mut st = ctrl.state.lock().unwrap();
                st.theme_ui.error.clear();
                st.theme_ui.editor.select_palette(id.as_str()).map(|tp| {
                    st.prefs.theme = tp;
                    st.prefs.clone()
                })
            };
            if let Some(prefs) = prefs_opt {
                ctrl.persist_prefs_async(prefs);
            }
            ctrl.sync_theme_ui(true, true);
        });
    }
    {
        let ctrl = ctrl.clone();
        let weak_ui = ui.as_weak();
        ui.on_theme_save_palette(move |name| {
            let prefs_opt = {
                let mut st = ctrl.state.lock().unwrap();
                let loc = st.locale;
                match st.theme_ui.editor.save_custom_palette(name.as_str()) {
                    Ok(tp) => {
                        st.theme_ui.error.clear();
                        st.prefs.theme = tp;
                        Some(st.prefs.clone())
                    }
                    Err(e) => {
                        st.theme_ui.error = format_theme_validation_error(loc, &e).to_string();
                        None
                    }
                }
            };
            if let Some(prefs) = prefs_opt {
                ctrl.persist_prefs_async(prefs);
                if let Some(u) = weak_ui.upgrade() {
                    u.set_theme_palette_name(SharedString::default());
                }
            }
            ctrl.sync_theme_ui(true, true);
        });
    }
    {
        let ctrl = ctrl.clone();
        let weak_ui = ui.as_weak();
        ui.on_theme_rename_palette(move |name| {
            let prefs_opt = {
                let mut st = ctrl.state.lock().unwrap();
                let active_id = st.theme_ui.editor.prefs.active.id.clone();
                st.theme_ui
                    .editor
                    .rename_custom_palette(&active_id, name.as_str())
                    .map(|tp| {
                        st.theme_ui.error.clear();
                        st.prefs.theme = tp;
                        st.prefs.clone()
                    })
            };
            if let Some(prefs) = prefs_opt {
                ctrl.persist_prefs_async(prefs);
                if let Some(u) = weak_ui.upgrade() {
                    u.set_theme_palette_name(SharedString::default());
                }
            }
            ctrl.sync_theme_ui(false, false);
        });
    }
    {
        let ctrl = ctrl.clone();
        let weak_ui = ui.as_weak();
        ui.on_theme_duplicate_palette(move |name| {
            let prefs_opt = {
                let mut st = ctrl.state.lock().unwrap();
                let active_id = st.theme_ui.editor.prefs.active.id.clone();
                st.theme_ui
                    .editor
                    .duplicate_palette(&active_id, name.as_str())
                    .map(|tp| {
                        st.theme_ui.error.clear();
                        st.prefs.theme = tp;
                        st.prefs.clone()
                    })
            };
            if let Some(prefs) = prefs_opt {
                ctrl.persist_prefs_async(prefs);
                if let Some(u) = weak_ui.upgrade() {
                    u.set_theme_palette_name(SharedString::default());
                }
            }
            ctrl.sync_theme_ui(true, true);
        });
    }
    {
        let ctrl = ctrl.clone();
        ui.on_theme_delete_palette(move |id| {
            let prefs = {
                let mut st = ctrl.state.lock().unwrap();
                st.theme_ui.error.clear();
                let tp = st.theme_ui.editor.delete_custom_palette(id.as_str());
                st.prefs.theme = tp;
                st.prefs.clone()
            };
            ctrl.persist_prefs_async(prefs);
            ctrl.sync_theme_ui(false, false);
        });
    }

    // ---- Playlists & Cover Artwork Cropper ----
    {
        let ctrl = ctrl.clone();
        ui.on_select_playlist(move |playlist_id| {
            let pid_str = playlist_id.to_string();
            #[cfg(feature = "lite")]
            {
                if let Ok(pid) = Uuid::parse_str(pid_str.trim()) {
                    let store = ctrl.lite_playlists.lock().unwrap();
                    let mut st = ctrl.state.lock().unwrap();
                    st.playlist_ui.selected_playlist_id = pid_str.clone();
                    st.playlist_ui.notice_text.clear();
                    if let Some(detail) =
                        store.resolve_playlist_detail_slices(pid, &st.tracks, &st.albums)
                    {
                        apply_playlist_detail_update(&mut st, detail);
                    }
                }
                ctrl.sync_playlists_ui();
                return;
            }
            let client_opt = {
                let mut st = ctrl.state.lock().unwrap();
                st.playlist_ui.selected_playlist_id = pid_str.clone();
                st.playlist_ui.notice_text.clear();
                st.api_client()
            };
            ctrl.sync_playlists_ui();
            let (Some(client), Ok(pid)) = (client_opt, Uuid::parse_str(pid_str.trim())) else {
                return;
            };
            let c_bg = ctrl.clone();
            ctrl.runtime.spawn(async move {
                if let Ok(detail) = client.playlist_detail(pid).await {
                    {
                        let mut st = c_bg.state.lock().unwrap();
                        apply_playlist_detail_update(&mut st, detail);
                    }
                    let c_ui = c_bg.clone_handle();
                    let _ = slint::invoke_from_event_loop(move || c_ui.sync_playlists_ui());
                }
            });
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_back_to_playlists(move || {
            {
                let mut st = ctrl.state.lock().unwrap();
                st.playlist_ui.selected_playlist_id.clear();
                st.playlist_ui.selected_detail = None;
                st.playlist_ui.notice_text.clear();
            }
            ctrl.sync_playlists_ui();
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_open_create_playlist(move || {
            ctrl.state.lock().unwrap().playlist_ui.editing_playlist_id = None;
            if let Some(ui) = ctrl.weak_app.upgrade() {
                ui.set_playlist_edit_is_rename(false);
                ui.set_playlist_edit_name(SharedString::new());
                ui.set_playlist_edit_desc(SharedString::new());
                ui.set_playlist_edit_error(SharedString::new());
                ui.set_playlist_edit_busy(false);
                ui.set_playlist_edit_open(true);
            }
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_open_rename_playlist(move |playlist_id| {
            let pid_str = playlist_id.to_string();
            let (name, desc) = {
                let mut st = ctrl.state.lock().unwrap();
                st.playlist_ui.editing_playlist_id = Some(pid_str.clone());
                st.playlist_ui
                    .playlists
                    .iter()
                    .find(|p| p.id.to_string() == pid_str)
                    .map(|p| (p.name.clone(), p.description.clone().unwrap_or_default()))
                    .unwrap_or_default()
            };
            if let Some(ui) = ctrl.weak_app.upgrade() {
                ui.set_playlist_edit_is_rename(true);
                ui.set_playlist_edit_name(SharedString::from(name.as_str()));
                ui.set_playlist_edit_desc(SharedString::from(desc.as_str()));
                ui.set_playlist_edit_error(SharedString::new());
                ui.set_playlist_edit_busy(false);
                ui.set_playlist_edit_open(true);
            }
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_submit_playlist_edit(move || {
            let Some(ui) = ctrl.weak_app.upgrade() else {
                return;
            };
            let name = ui.get_playlist_edit_name().trim().to_string();
            if name.is_empty() {
                return;
            }
            let desc_raw = ui.get_playlist_edit_desc().trim().to_string();
            let desc = if desc_raw.is_empty() {
                None
            } else {
                Some(desc_raw)
            };
            #[cfg(feature = "lite")]
            {
                let editing_id = ctrl
                    .state
                    .lock()
                    .unwrap()
                    .playlist_ui
                    .editing_playlist_id
                    .clone();
                let res = {
                    let mut store = ctrl.lite_playlists.lock().unwrap();
                    let out = if let Some(ref pid_str) = editing_id {
                        let Ok(pid) = Uuid::parse_str(pid_str.trim()) else {
                            return;
                        };
                        store.rename_playlist(pid, &name, desc)
                    } else {
                        store.create_playlist(&name, desc)
                    };
                    if out.is_ok() {
                        let _ = store.save_playlists(&ctrl.app_data_dir);
                    }
                    (out, store.clone())
                };
                match res.0 {
                    Ok(updated) => {
                        let cid = updated.id.to_string();
                        {
                            let mut st = ctrl.state.lock().unwrap();
                            upsert_playlist_summary(&mut st, updated.clone());
                            st.playlist_ui.selected_playlist_id = cid;
                            if let Some(detail) = res
                                .1
                                .resolve_playlist_detail_slices(updated.id, &st.tracks, &st.albums)
                            {
                                apply_playlist_detail_update(&mut st, detail);
                            }
                            st.playlist_ui.editing_playlist_id = None;
                        }
                        ui.set_playlist_edit_busy(false);
                        ui.set_playlist_edit_open(false);
                        ctrl.sync_playlists_ui();
                    }
                    Err(err) => {
                        ui.set_playlist_edit_busy(false);
                        ui.set_playlist_edit_error(SharedString::from(err.as_str()));
                    }
                }
                return;
            }
            let (client_opt, editing_id, exp_rev, locale) = {
                let st = ctrl.state.lock().unwrap();
                let eid = st.playlist_ui.editing_playlist_id.clone();
                let rev = eid
                    .as_deref()
                    .and_then(|id| playlist_expected_revision(&st, id));
                (st.api_client(), eid, rev, st.locale)
            };
            let Some(client) = client_opt else {
                let msg = match locale {
                    Locale::Ru => "Нет подключения к серверу",
                    Locale::En => "Not connected to server",
                };
                ui.set_playlist_edit_error(SharedString::from(msg));
                return;
            };
            ui.set_playlist_edit_busy(true);
            ui.set_playlist_edit_error(SharedString::new());

            let c_bg = ctrl.clone();
            ctrl.runtime.spawn(async move {
                if let Some(pid_str) = editing_id {
                    let Ok(pid) = Uuid::parse_str(pid_str.trim()) else {
                        return;
                    };
                    let req = RenamePlaylistRequest {
                        name,
                        description: desc,
                        expected_revision: exp_rev,
                    };
                    match client.rename_playlist(pid, &req).await {
                        Ok(updated) => {
                            let detail = client.playlist_detail(pid).await.ok();
                            {
                                let mut st = c_bg.state.lock().unwrap();
                                upsert_playlist_summary(&mut st, updated);
                                if let Some(d) = detail {
                                    apply_playlist_detail_update(&mut st, d);
                                }
                                st.playlist_ui.editing_playlist_id = None;
                            }
                            let c_ui = c_bg.clone_handle();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(ui) = c_ui.weak_app.upgrade() {
                                    ui.set_playlist_edit_busy(false);
                                    ui.set_playlist_edit_open(false);
                                }
                                c_ui.sync_playlists_ui();
                            });
                        }
                        Err(SharedError::Conflict { .. }) => {
                            let msg = c_bg
                                .apply_playlist_conflict_refresh(&client, Some(pid))
                                .await;
                            let c_ui = c_bg.clone_handle();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(ui) = c_ui.weak_app.upgrade() {
                                    ui.set_playlist_edit_busy(false);
                                    ui.set_playlist_edit_error(SharedString::from(msg.as_str()));
                                }
                                c_ui.sync_playlists_ui();
                            });
                        }
                        Err(err) => {
                            let msg = err.to_string();
                            let c_ui = c_bg.clone_handle();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(ui) = c_ui.weak_app.upgrade() {
                                    ui.set_playlist_edit_busy(false);
                                    ui.set_playlist_edit_error(SharedString::from(msg.as_str()));
                                }
                            });
                        }
                    }
                } else {
                    match client.create_playlist(&name, desc.as_deref()).await {
                        Ok(created) => {
                            let cid = created.id.to_string();
                            let detail = client.playlist_detail(created.id).await.ok();
                            {
                                let mut st = c_bg.state.lock().unwrap();
                                upsert_playlist_summary(&mut st, created);
                                st.playlist_ui.selected_playlist_id = cid;
                                if let Some(d) = detail {
                                    apply_playlist_detail_update(&mut st, d);
                                }
                            }
                            let c_ui = c_bg.clone_handle();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(ui) = c_ui.weak_app.upgrade() {
                                    ui.set_playlist_edit_busy(false);
                                    ui.set_playlist_edit_open(false);
                                }
                                c_ui.sync_playlists_ui();
                            });
                        }
                        Err(err) => {
                            let msg = err.to_string();
                            let c_ui = c_bg.clone_handle();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(ui) = c_ui.weak_app.upgrade() {
                                    ui.set_playlist_edit_busy(false);
                                    ui.set_playlist_edit_error(SharedString::from(msg.as_str()));
                                }
                            });
                        }
                    }
                }
            });
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_request_delete_playlist(move |playlist_id| {
            let pid_str = playlist_id.to_string();
            let (locale, pl_name) = {
                let mut st = ctrl.state.lock().unwrap();
                st.playlist_ui.deleting_playlist_id = Some(pid_str.clone());
                let name = st
                    .playlist_ui
                    .playlists
                    .iter()
                    .find(|p| p.id.to_string() == pid_str)
                    .map(|p| p.name.clone())
                    .unwrap_or_default();
                (st.locale, name)
            };
            if let Some(ui) = ctrl.weak_app.upgrade() {
                let s = strings_for(locale);
                let body = if pl_name.is_empty() {
                    s.playlist_delete_confirm.to_string()
                } else {
                    format!("{}\n\n«{}»", s.playlist_delete_confirm, pl_name)
                };
                ui.set_confirm_kind(SharedString::from("delete_playlist"));
                ui.set_confirm_title(SharedString::from(s.playlist_delete_title));
                ui.set_confirm_body(SharedString::from(body.as_str()));
                ui.set_confirm_label(SharedString::from(s.playlist_delete_btn));
                ui.set_confirm_open(true);
            }
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_play_playlist(move |playlist_id| {
            ctrl.play_or_queue_playlist(playlist_id.to_string(), true);
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_queue_playlist(move |playlist_id| {
            ctrl.play_or_queue_playlist(playlist_id.to_string(), false);
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_move_playlist_track(move |entry_id, delta| {
            let entry_str = entry_id.to_string();
            let (client_opt, pid, ordered_ids, exp_rev) = {
                let st = ctrl.state.lock().unwrap();
                let Some(ref detail) = st.playlist_ui.selected_detail else {
                    return;
                };
                let Some(pos) = detail
                    .tracks
                    .iter()
                    .position(|t| t.id.to_string() == entry_str)
                else {
                    return;
                };
                let target = pos as isize + delta as isize;
                if target < 0 || target >= detail.tracks.len() as isize {
                    return;
                }
                let mut ids: Vec<Uuid> = detail.tracks.iter().map(|t| t.id).collect();
                ids.swap(pos, target as usize);
                #[cfg(feature = "lite")]
                {
                    let pid = detail.playlist.id;
                    drop(st);
                    let detail_opt = {
                        let mut store = ctrl.lite_playlists.lock().unwrap();
                        if store.reorder_tracks(pid, &ids).is_ok() {
                            let _ = store.save_playlists(&ctrl.app_data_dir);
                            let st = ctrl.state.lock().unwrap();
                            store.resolve_playlist_detail_slices(pid, &st.tracks, &st.albums)
                        } else {
                            None
                        }
                    };
                    if let Some(d) = detail_opt {
                        let mut st = ctrl.state.lock().unwrap();
                        apply_playlist_detail_update(&mut st, d);
                    }
                    ctrl.sync_playlists_ui();
                    return;
                }
                (
                    st.api_client(),
                    detail.playlist.id,
                    ids,
                    Some(detail.playlist.revision),
                )
            };
            let Some(client) = client_opt else {
                return;
            };
            let c_bg = ctrl.clone();
            ctrl.runtime.spawn(async move {
                let req = ReorderPlaylistTracksRequest {
                    entry_ids: ordered_ids,
                    expected_revision: exp_rev,
                };
                match client.reorder_playlist_tracks(pid, &req).await {
                    Ok(detail) => {
                        {
                            let mut st = c_bg.state.lock().unwrap();
                            apply_playlist_detail_update(&mut st, detail);
                        }
                        let c_ui = c_bg.clone_handle();
                        let _ = slint::invoke_from_event_loop(move || c_ui.sync_playlists_ui());
                    }
                    Err(SharedError::Conflict { .. }) => {
                        let _ = c_bg
                            .apply_playlist_conflict_refresh(&client, Some(pid))
                            .await;
                        let c_ui = c_bg.clone_handle();
                        let _ = slint::invoke_from_event_loop(move || c_ui.sync_playlists_ui());
                    }
                    Err(_) => {}
                }
            });
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_remove_playlist_track(move |entry_id| {
            let entry_str = entry_id.to_string();
            let (client_opt, pid, eid, exp_rev) = {
                let st = ctrl.state.lock().unwrap();
                let Some(ref detail) = st.playlist_ui.selected_detail else {
                    return;
                };
                let Ok(eid) = Uuid::parse_str(entry_str.trim()) else {
                    return;
                };
                #[cfg(feature = "lite")]
                {
                    let pid = detail.playlist.id;
                    drop(st);
                    let detail_opt = {
                        let mut store = ctrl.lite_playlists.lock().unwrap();
                        if store.remove_track(pid, eid).is_ok() {
                            let _ = store.save_playlists(&ctrl.app_data_dir);
                            let st = ctrl.state.lock().unwrap();
                            store.resolve_playlist_detail_slices(pid, &st.tracks, &st.albums)
                        } else {
                            None
                        }
                    };
                    if let Some(d) = detail_opt {
                        let mut st = ctrl.state.lock().unwrap();
                        apply_playlist_detail_update(&mut st, d);
                    }
                    ctrl.sync_playlists_ui();
                    return;
                }
                (
                    st.api_client(),
                    detail.playlist.id,
                    eid,
                    Some(detail.playlist.revision),
                )
            };
            let Some(client) = client_opt else {
                return;
            };
            let c_bg = ctrl.clone();
            ctrl.runtime.spawn(async move {
                match client.remove_playlist_track(pid, eid, exp_rev).await {
                    Ok(detail) => {
                        {
                            let mut st = c_bg.state.lock().unwrap();
                            apply_playlist_detail_update(&mut st, detail);
                        }
                        let c_ui = c_bg.clone_handle();
                        let _ = slint::invoke_from_event_loop(move || c_ui.sync_playlists_ui());
                    }
                    Err(SharedError::Conflict { .. }) => {
                        let _ = c_bg
                            .apply_playlist_conflict_refresh(&client, Some(pid))
                            .await;
                        let c_ui = c_bg.clone_handle();
                        let _ = slint::invoke_from_event_loop(move || c_ui.sync_playlists_ui());
                    }
                    Err(_) => {}
                }
            });
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_add_to_playlist(move |track_id| {
            let tid_str = track_id.to_string();
            let (title, artist, empty_playlists) = {
                let mut st = ctrl.state.lock().unwrap();
                let Some(t) = st
                    .tracks
                    .iter()
                    .find(|t| t.id.to_string() == tid_str)
                    .cloned()
                else {
                    return;
                };
                let credits = st.track_credits_for_track(&t);
                let art_disp = credits
                    .iter()
                    .map(|(_, n)| n.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                st.playlist_ui.add_target_track_id = Some(tid_str);
                (t.title, art_disp, st.playlist_ui.playlists.is_empty())
            };
            if let Some(ui) = ctrl.weak_app.upgrade() {
                ui.set_add_playlist_track_title(SharedString::from(title.as_str()));
                ui.set_add_playlist_track_artist(SharedString::from(artist.as_str()));
                ui.set_add_playlist_quick_name(SharedString::new());
                ui.set_add_playlist_feedback(SharedString::new());
                ui.set_add_playlist_feedback_error(false);
                ui.set_add_playlist_busy(false);
                ui.set_add_playlist_open(true);
            }
            if empty_playlists {
                ctrl.refresh_playlists_async();
            }
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_add_track_to_selected_playlist(move |playlist_id| {
            ctrl.add_track_to_playlist_async(playlist_id.to_string(), false);
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_create_playlist_and_add(move |raw_name| {
            let name = raw_name.trim().to_string();
            if name.is_empty() {
                return;
            }
            #[cfg(feature = "lite")]
            {
                let has_target = ctrl
                    .state
                    .lock()
                    .unwrap()
                    .playlist_ui
                    .add_target_track_id
                    .is_some();
                if !has_target {
                    return;
                }
                let created_res = {
                    let mut store = ctrl.lite_playlists.lock().unwrap();
                    let r = store.create_playlist(&name, None);
                    if r.is_ok() {
                        let _ = store.save_playlists(&ctrl.app_data_dir);
                    }
                    r
                };
                match created_res {
                    Ok(created) => {
                        let cid = created.id.to_string();
                        {
                            let mut st = ctrl.state.lock().unwrap();
                            upsert_playlist_summary(&mut st, created);
                        }
                        ctrl.add_track_to_playlist_async(cid, true);
                    }
                    Err(err) => {
                        if let Some(ui) = ctrl.weak_app.upgrade() {
                            ui.set_add_playlist_busy(false);
                            ui.set_add_playlist_feedback(SharedString::from(err.as_str()));
                            ui.set_add_playlist_feedback_error(true);
                        }
                    }
                }
                return;
            }
            let (client_opt, has_target, locale) = {
                let st = ctrl.state.lock().unwrap();
                (
                    st.api_client(),
                    st.playlist_ui.add_target_track_id.is_some(),
                    st.locale,
                )
            };
            let Some(client) = client_opt else {
                if let Some(ui) = ctrl.weak_app.upgrade() {
                    let msg = match locale {
                        Locale::Ru => "Нет подключения к серверу",
                        Locale::En => "Not connected to server",
                    };
                    ui.set_add_playlist_feedback(SharedString::from(msg));
                    ui.set_add_playlist_feedback_error(true);
                }
                return;
            };
            if !has_target {
                return;
            }
            if let Some(ui) = ctrl.weak_app.upgrade() {
                ui.set_add_playlist_busy(true);
                ui.set_add_playlist_feedback(SharedString::new());
                ui.set_add_playlist_feedback_error(false);
            }
            let c_bg = ctrl.clone();
            ctrl.runtime.spawn(async move {
                match client.create_playlist(&name, None).await {
                    Ok(created) => {
                        let cid = created.id.to_string();
                        {
                            let mut st = c_bg.state.lock().unwrap();
                            upsert_playlist_summary(&mut st, created);
                        }
                        c_bg.add_track_to_playlist_async(cid, true);
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        let c_ui = c_bg.clone_handle();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = c_ui.weak_app.upgrade() {
                                ui.set_add_playlist_busy(false);
                                ui.set_add_playlist_feedback(SharedString::from(msg.as_str()));
                                ui.set_add_playlist_feedback_error(true);
                            }
                        });
                    }
                }
            });
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_open_playlist_cover_cropper(move |playlist_id| {
            let pid_str = playlist_id.to_string();
            let pl_name = {
                let mut st = ctrl.state.lock().unwrap();
                st.playlist_ui.crop_playlist_id = Some(pid_str.clone());
                st.playlist_ui.crop_source_rgba.clear();
                st.playlist_ui.crop_source_w = 0;
                st.playlist_ui.crop_source_h = 0;
                st.playlist_ui.crop_x = 0.5;
                st.playlist_ui.crop_y = 0.5;
                st.playlist_ui.crop_scale = 1.0;
                st.playlist_ui
                    .playlists
                    .iter()
                    .find(|p| p.id.to_string() == pid_str)
                    .map(|p| p.name.clone())
                    .unwrap_or_default()
            };
            if let Some(ui) = ctrl.weak_app.upgrade() {
                ui.set_playlist_crop_playlist_name(SharedString::from(pl_name.as_str()));
                ui.set_playlist_crop_has_image(false);
                ui.set_playlist_crop_error(SharedString::new());
                ui.set_playlist_crop_busy(false);
                ui.set_playlist_crop_x(0.5);
                ui.set_playlist_crop_y(0.5);
                ui.set_playlist_crop_scale(1.0);
                ui.set_playlist_crop_source_image(Image::default());
                ui.set_playlist_crop_preview_image(Image::default());
                ui.set_playlist_crop_open(true);
            }
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_pick_playlist_cover_image(move || {
            if let Some(ui) = ctrl.weak_app.upgrade() {
                ui.set_playlist_crop_busy(true);
                ui.set_playlist_crop_error(SharedString::new());
            }
            bridge::launch_image_picker();
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_playlist_crop_changed(move |cx, cy, cs| {
            let mut st = ctrl.state.lock().unwrap();
            st.playlist_ui.crop_x = cx.clamp(0.0, 1.0);
            st.playlist_ui.crop_y = cy.clamp(0.0, 1.0);
            st.playlist_ui.crop_scale = cs.clamp(0.15, 1.0);
            if let Some(ui) = ctrl.weak_app.upgrade() {
                sync_cropper_preview_to_window(&ui, &st.playlist_ui);
            }
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_upload_playlist_cover(move || {
            let (client_opt, pid_str, rgba, w, h, cx, cy, cs, exp_rev, locale) = {
                let st = ctrl.state.lock().unwrap();
                let Some(pid_str) = st.playlist_ui.crop_playlist_id.clone() else {
                    return;
                };
                if st.playlist_ui.crop_source_rgba.is_empty()
                    || st.playlist_ui.crop_source_w == 0
                    || st.playlist_ui.crop_source_h == 0
                {
                    return;
                }
                (
                    st.api_client(),
                    pid_str.clone(),
                    st.playlist_ui.crop_source_rgba.clone(),
                    st.playlist_ui.crop_source_w,
                    st.playlist_ui.crop_source_h,
                    st.playlist_ui.crop_x,
                    st.playlist_ui.crop_y,
                    st.playlist_ui.crop_scale,
                    playlist_expected_revision(&st, &pid_str),
                    st.locale,
                )
            };
            let (Some(client), Ok(pid)) = (client_opt, Uuid::parse_str(pid_str.trim())) else {
                return;
            };
            if let Some(ui) = ctrl.weak_app.upgrade() {
                ui.set_playlist_crop_busy(true);
                ui.set_playlist_crop_error(SharedString::new());
            }
            let c_bg = ctrl.clone();
            ctrl.runtime.spawn(async move {
                let encoded = tokio::task::spawn_blocking(move || {
                    let crop = normalized_square_crop(w, h, cx, cy, cs)?;
                    crop_resize_encode_png(&rgba, w, h, crop, DEFAULT_PLAYLIST_ARTWORK_SIZE)
                })
                .await;
                let png_bytes = match encoded {
                    Ok(Ok(bytes)) => bytes,
                    Ok(Err(err)) => {
                        let msg = format_artwork_error(locale, &err);
                        let c_ui = c_bg.clone_handle();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = c_ui.weak_app.upgrade() {
                                ui.set_playlist_crop_busy(false);
                                ui.set_playlist_crop_error(SharedString::from(msg.as_str()));
                            }
                        });
                        return;
                    }
                    Err(e) => {
                        let msg = e.to_string();
                        let c_ui = c_bg.clone_handle();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = c_ui.weak_app.upgrade() {
                                ui.set_playlist_crop_busy(false);
                                ui.set_playlist_crop_error(SharedString::from(msg.as_str()));
                            }
                        });
                        return;
                    }
                };
                match client
                    .upload_playlist_artwork(pid, "cover.png", "image/png", &png_bytes, exp_rev)
                    .await
                {
                    Ok(updated) => {
                        let key = playlist_art_cache_key(&pid_str);
                        let thumb_opt = tokio::task::spawn_blocking({
                            let cache = c_bg.cache.clone();
                            let k = key.clone();
                            move || decode_and_cache_thumbnail(&cache, &k, &png_bytes)
                        })
                        .await
                        .ok()
                        .flatten();
                        let stamp = updated
                            .artwork_updated_at
                            .clone()
                            .unwrap_or_else(|| updated.revision.to_string());
                        {
                            let mut st = c_bg.state.lock().unwrap();
                            st.playlist_ui.artwork_stamps.insert(pid_str, stamp);
                            upsert_playlist_summary(&mut st, updated);
                            st.playlist_ui.crop_source_rgba.clear();
                        }
                        if let Some(art) = thumb_opt {
                            c_bg.commit_decoded_artwork(vec![(key.clone(), art)]);
                        }
                        let c_ui = c_bg.clone_handle();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = c_ui.weak_app.upgrade() {
                                ui.set_playlist_crop_busy(false);
                                ui.set_playlist_crop_open(false);
                            }
                            c_ui.sync_artwork_updates_ui(&[key]);
                            c_ui.sync_playlists_ui();
                        });
                    }
                    Err(SharedError::Conflict { .. }) => {
                        let msg = c_bg
                            .apply_playlist_conflict_refresh(&client, Some(pid))
                            .await;
                        let c_ui = c_bg.clone_handle();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = c_ui.weak_app.upgrade() {
                                ui.set_playlist_crop_busy(false);
                                ui.set_playlist_crop_error(SharedString::from(msg.as_str()));
                            }
                            c_ui.sync_playlists_ui();
                        });
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        let c_ui = c_bg.clone_handle();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = c_ui.weak_app.upgrade() {
                                ui.set_playlist_crop_busy(false);
                                ui.set_playlist_crop_error(SharedString::from(msg.as_str()));
                            }
                        });
                    }
                }
            });
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_tab_selected(move |tab| {
            if tab == 3 {
                let c = ctrl.clone();
                ctrl.runtime.spawn(async move {
                    let client_opt = c.state.lock().unwrap().api_client();
                    if let Some(client) = client_opt {
                        if let Ok(devs) = client.devices().await {
                            c.state.lock().unwrap().devices = devs;
                            let cu = c.clone();
                            let _ = slint::invoke_from_event_loop(move || cu.sync_devices_ui());
                        }
                    }
                });
            } else if tab == 4 {
                let c = ctrl.clone();
                ctrl.runtime.spawn(async move {
                    let cu = c.clone();
                    let _ = slint::invoke_from_event_loop(move || cu.sync_storage_ui());
                });
            }
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_sort_changed(move |mode| {
            let tracks_sort_changed = {
                let mut st = ctrl.state.lock().unwrap();
                let prev_title = st.sort_mode == 1;
                st.sort_mode = mode;
                prev_title != (mode == 1)
            };
            ctrl.sync_library_sorted_ui(tracks_sort_changed);
        });
    }

    {
        let ctrl = ctrl.clone();
        let search_timer = Arc::new(Mutex::new(None::<slint::Timer>));
        ui.on_search_edited(move |q| {
            let query = q.to_string();
            let c = ctrl.clone();
            let timer = slint::Timer::default();
            timer.start(
                slint::TimerMode::SingleShot,
                Duration::from_millis(180),
                move || {
                    let c2 = c.clone();
                    c2.execute_search_now(query.clone());
                },
            );
            *search_timer.lock().unwrap() = Some(timer);
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_search_submitted(move |q| {
            ctrl.execute_search_now(q.to_string());
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_select_album(move |id| {
            {
                let mut st = ctrl.state.lock().unwrap();
                st.selected_artist_id.clear();
                st.selected_album_id = id.to_string();
            }
            if let Some(ui) = ctrl.weak_app.upgrade() {
                ui.set_selected_artist_id(SharedString::new());
                ui.set_active_tab(2);
                ui.set_library_sub_tab(0);
            }
            ctrl.sync_album_detail_ui();
            ctrl.sync_downloads_ui();
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_back_to_albums(move || {
            ctrl.state.lock().unwrap().selected_album_id.clear();
            ctrl.sync_album_detail_ui();
            ctrl.sync_downloads_ui();
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_select_artist(move |id| {
            {
                let mut st = ctrl.state.lock().unwrap();
                st.selected_album_id.clear();
                st.selected_artist_id = id.to_string();
            }
            if let Some(ui) = ctrl.weak_app.upgrade() {
                ui.set_selected_album_id(SharedString::new());
                ui.set_active_tab(2);
                ui.set_library_sub_tab(1);
            }
            ctrl.sync_artist_detail_ui();
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_back_to_artists(move || {
            ctrl.state.lock().unwrap().selected_artist_id.clear();
            ctrl.sync_artist_detail_ui();
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_play_track(move |id| {
            ctrl.play_track_by_id(id.as_str());
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_play_album(move |id, shuf| {
            ctrl.play_album_by_id(id.as_str(), shuf);
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_queue_album(move |id| {
            let mut st = ctrl.state.lock().unwrap();
            let mut tracks: Vec<&Track> = st
                .tracks
                .iter()
                .filter(|t| t.album_id.to_string() == id.as_str())
                .collect();
            tracks.sort_by_key(|t| (t.disc_number, t.track_number));
            let playables: Vec<PlayableTrack> =
                tracks.into_iter().map(|t| st.to_playable(t)).collect();
            st.playback.enqueue(playables);
            drop(st);
            ctrl.sync_playback_ui(false);
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_play_artist(move |id| {
            let (started, url, tok, prefs_opt) = {
                let mut st = ctrl.state.lock().unwrap();
                let playables: Vec<PlayableTrack> =
                    if let Ok(aid) = uuid::Uuid::parse_str(id.as_str()) {
                        let owned_alb_ids: HashSet<uuid::Uuid> = st
                            .albums
                            .iter()
                            .filter(|a| a.album_artist_id == Some(aid))
                            .map(|a| a.id)
                            .collect();
                        let owned_tracks: Vec<&Track> = st
                            .tracks
                            .iter()
                            .filter(|t| owned_alb_ids.contains(&t.album_id))
                            .collect();
                        let additional_tracks =
                            collect_artist_additional_tracks(aid, &owned_alb_ids, &st.tracks);
                        let mut seen_ids = HashSet::new();
                        owned_tracks
                            .into_iter()
                            .chain(additional_tracks)
                            .filter(|t| seen_ids.insert(t.id))
                            .map(|t| st.to_playable(t))
                            .collect()
                    } else {
                        Vec::new()
                    };
                let s = st.playback.play_collection(playables, false);
                let prefs_opt = s
                    .as_ref()
                    .map(|tr| st.record_recent_track_in_memory(&tr.id));
                (s, st.server_url.clone(), st.bearer_token.clone(), prefs_opt)
            };
            let has_recent = prefs_opt.is_some();
            if let Some(prefs) = prefs_opt {
                ctrl.persist_prefs_async(prefs);
            }
            if let Some(tr) = started {
                ctrl.dispatch_play(&tr, &url, &tok);
            }
            ctrl.sync_playback_ui(has_recent);
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_queue_track(move |id| {
            let mut st = ctrl.state.lock().unwrap();
            if let Some(tr) = st
                .tracks
                .iter()
                .find(|t| t.id.to_string() == id.as_str())
                .cloned()
            {
                let playable = st.to_playable(&tr);
                st.playback.enqueue(vec![playable]);
            }
            drop(st);
            ctrl.sync_playback_ui(false);
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_track_more(move |id| {
            let (title, artist, album_id, artist_id, credit_items) = {
                let st = ctrl.state.lock().unwrap();
                let Some(tr) = st.tracks.iter().find(|t| t.id.to_string() == id.as_str()) else {
                    return;
                };
                let credits = st.track_credits_for_track(tr);
                let artist_disp = credits
                    .iter()
                    .map(|(_, n)| n.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                let primary_id = credits
                    .first()
                    .map(|(aid, _)| aid.clone())
                    .unwrap_or_default();
                let items: Vec<ArtistCreditItem> = credits
                    .into_iter()
                    .map(|(aid, name)| ArtistCreditItem {
                        id: SharedString::from(aid),
                        name: SharedString::from(name),
                    })
                    .collect();
                (
                    tr.title.clone(),
                    artist_disp,
                    tr.album_id.to_string(),
                    primary_id,
                    items,
                )
            };
            if let Some(ui) = ctrl.weak_app.upgrade() {
                ui.set_action_track_id(id.clone());
                ui.set_action_track_title(SharedString::from(title));
                ui.set_action_track_artist(SharedString::from(artist));
                ui.set_action_track_artists(ModelRc::new(VecModel::from(credit_items)));
                ui.set_action_track_album_id(SharedString::from(album_id));
                ui.set_action_track_artist_id(SharedString::from(artist_id));
                ui.set_action_track_override_quality(SharedString::default());
                #[cfg(not(feature = "lite"))]
                {
                    let (caps, persisted_override, def_q) = {
                        let st = ctrl.state.lock().unwrap();
                        (
                            st.download_capabilities.clone(),
                            st.prefs
                                .track_download_quality_overrides
                                .get(id.as_str())
                                .cloned()
                                .unwrap_or_default(),
                            st.prefs
                                .download_quality
                                .clone()
                                .filter(|v| !v.trim().is_empty())
                                .unwrap_or_else(|| "original".to_string()),
                        )
                    };
                    ui.set_action_track_override_quality(SharedString::from(
                        persisted_override.as_str(),
                    ));
                    if let Some(rec) = ctrl.downloads.get_record(id.as_str()) {
                        ui.set_action_track_download_state(SharedString::from(rec.state.as_str()));
                        ui.set_action_track_download_progress(rec.progress());
                        ui.set_action_track_download_error(SharedString::from(
                            rec.error_message.as_deref().unwrap_or(""),
                        ));
                        let label = caps
                            .profiles
                            .iter()
                            .find(|p| p.id == rec.quality_id)
                            .map(|p| p.label.clone())
                            .unwrap_or_else(|| rec.quality_id.clone());
                        ui.set_action_track_download_quality_label(SharedString::from(label));
                    } else {
                        ui.set_action_track_download_state(SharedString::default());
                        ui.set_action_track_download_progress(0.0);
                        ui.set_action_track_download_error(SharedString::default());
                        let eff_q = if persisted_override.is_empty() {
                            def_q
                        } else {
                            persisted_override
                        };
                        let label = caps
                            .profiles
                            .iter()
                            .find(|p| p.id == eff_q)
                            .map(|p| p.label.clone())
                            .unwrap_or_default();
                        ui.set_action_track_download_quality_label(SharedString::from(label));
                    }
                }
                ui.set_action_sheet_open(true);
            }
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_quick_download_track(move |id| {
            let tid = id.to_string();
            if let Some(rec) = ctrl.downloads.get_record(&tid) {
                match rec.state {
                    DownloadState::Queued | DownloadState::Downloading => {
                        if ctrl.downloads.cancel_download(&tid).is_ok() {
                            ctrl.sync_downloads_ui();
                        }
                        return;
                    }
                    DownloadState::Downloaded => {
                        if let Some(ui) = ctrl.weak_app.upgrade() {
                            ui.invoke_track_more(id);
                        }
                        return;
                    }
                    DownloadState::Failed | DownloadState::Cancelled => {}
                }
            }
            ctrl.enqueue_single_track_download(&tid, None, false);
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_download_track(move |id, quality_override| {
            let q = quality_override.trim();
            let q_opt = (!q.is_empty()).then(|| q.to_string());
            ctrl.enqueue_single_track_download(id.as_str(), q_opt, false);
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_override_track_download_quality(move |id, quality_id| {
            let tid = id.to_string();
            let q = quality_id.trim().to_string();
            let (prefs_snap, label_opt) = {
                let mut st = ctrl.state.lock().unwrap();
                if q.is_empty() {
                    st.prefs.track_download_quality_overrides.remove(&tid);
                } else {
                    let valid = st.download_capabilities.profiles.iter().any(|p| p.id == q);
                    if !valid {
                        return;
                    }
                    st.prefs
                        .track_download_quality_overrides
                        .insert(tid.clone(), q.clone());
                }
                let eff_q = if q.is_empty() {
                    st.prefs
                        .download_quality
                        .clone()
                        .filter(|v| !v.trim().is_empty())
                        .unwrap_or_else(|| "original".to_string())
                } else {
                    q
                };
                let lbl = st
                    .download_capabilities
                    .profiles
                    .iter()
                    .find(|p| p.id == eff_q)
                    .map(|p| p.label.clone());
                (st.prefs.clone(), lbl)
            };
            ctrl.persist_prefs_async(prefs_snap);
            if let Some(ui) = ctrl.weak_app.upgrade() {
                if ctrl.downloads.get_record(&tid).is_none() {
                    if let Some(lbl) = label_opt {
                        ui.set_action_track_download_quality_label(SharedString::from(lbl));
                    }
                }
            }
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_redownload_track(move |id, quality_id| {
            let tid = id.to_string();
            let q = quality_id.trim().to_string();
            if !q.is_empty() {
                let prefs_snap = {
                    let mut st = ctrl.state.lock().unwrap();
                    st.prefs
                        .track_download_quality_overrides
                        .insert(tid.clone(), q.clone());
                    st.prefs.clone()
                };
                ctrl.persist_prefs_async(prefs_snap);
            }
            let q_opt = (!q.is_empty()).then_some(q);
            ctrl.enqueue_single_track_download(&tid, q_opt, true);
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_retry_download(move |id| {
            let tid = id.to_string();
            let (base_url, token, is_unmetered, allow_mobile) = {
                let st = ctrl.state.lock().unwrap();
                (
                    st.server_url.clone(),
                    st.bearer_token.clone(),
                    is_network_unmetered_for_downloads(&st.active_network_kind),
                    st.prefs.download_over_mobile_data.unwrap_or(false),
                )
            };
            if base_url.trim().is_empty() || token.trim().is_empty() {
                return;
            }
            let on_change = ctrl.download_change_notifier();
            if ctrl
                .downloads
                .retry_download_with_policy(
                    ctrl.runtime.handle(),
                    base_url,
                    token,
                    tid,
                    None,
                    is_unmetered,
                    allow_mobile,
                    on_change,
                )
                .is_ok()
            {
                ctrl.sync_downloads_ui();
            }
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_retry_all_failed_downloads(move || {
            let (base_url, token, is_unmetered, allow_mobile) = {
                let st = ctrl.state.lock().unwrap();
                (
                    st.server_url.clone(),
                    st.bearer_token.clone(),
                    is_network_unmetered_for_downloads(&st.active_network_kind),
                    st.prefs.download_over_mobile_data.unwrap_or(false),
                )
            };
            if base_url.trim().is_empty() || token.trim().is_empty() {
                return;
            }
            let on_change = ctrl.download_change_notifier();
            if ctrl
                .downloads
                .retry_all_failed(
                    ctrl.runtime.handle(),
                    base_url,
                    token,
                    is_unmetered,
                    allow_mobile,
                    on_change,
                )
                .is_ok()
            {
                ctrl.sync_downloads_ui();
            }
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_cancel_all_queued_downloads(move || {
            let queued_ids: Vec<String> = ctrl
                .downloads
                .all_records()
                .values()
                .filter(|r| r.state == DownloadState::Queued)
                .map(|r| r.track_id.clone())
                .collect();
            if ctrl.downloads.cancel_batch(&queued_ids).is_ok() {
                ctrl.sync_downloads_ui();
            }
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_request_download_album(move |album_id| {
            let (title, track_count, locale, def_q, wifi_warn) = {
                let st = ctrl.state.lock().unwrap();
                let title = st
                    .albums
                    .iter()
                    .find(|a| a.id.to_string() == album_id.as_str())
                    .map(|a| a.title.clone())
                    .unwrap_or_default();
                let count = st
                    .tracks
                    .iter()
                    .filter(|t| t.album_id.to_string() == album_id.as_str())
                    .count();
                let q = st
                    .prefs
                    .download_quality
                    .clone()
                    .filter(|v| !v.trim().is_empty())
                    .unwrap_or_else(|| "original".to_string());
                let warn = !network_allows_download(
                    is_network_unmetered_for_downloads(&st.active_network_kind),
                    st.prefs.download_over_mobile_data.unwrap_or(false),
                );
                (title, count, st.locale, q, warn)
            };
            if track_count == 0 {
                return;
            }
            if let Some(ui) = ctrl.weak_app.upgrade() {
                ui.set_batch_download_kind(SharedString::from("album"));
                ui.set_batch_download_target_id(album_id);
                ui.set_batch_download_title(SharedString::from(title.as_str()));
                ui.set_batch_download_subtitle(SharedString::from(format_tracks(
                    locale,
                    track_count,
                )));
                ui.set_batch_download_quality(SharedString::from(def_q.as_str()));
                ui.set_batch_download_wifi_warning(wifi_warn);
                ui.set_batch_download_open(true);
            }
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_cancel_album_download(move |album_id| {
            let ids: Vec<String> = {
                let st = ctrl.state.lock().unwrap();
                st.tracks
                    .iter()
                    .filter(|t| t.album_id.to_string() == album_id.as_str())
                    .map(|t| t.id.to_string())
                    .collect()
            };
            if ctrl.downloads.cancel_batch(&ids).is_ok() {
                ctrl.sync_downloads_ui();
            }
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_request_download_playlist(move |playlist_id| {
            let (title, track_count, locale, def_q, wifi_warn) = {
                let st = ctrl.state.lock().unwrap();
                let detail = st
                    .playlist_ui
                    .selected_detail
                    .as_ref()
                    .filter(|d| d.playlist.id.to_string() == playlist_id.as_str());
                let title = detail
                    .map(|d| d.playlist.name.clone())
                    .or_else(|| {
                        st.playlist_ui
                            .playlists
                            .iter()
                            .find(|p| p.id.to_string() == playlist_id.as_str())
                            .map(|p| p.name.clone())
                    })
                    .unwrap_or_default();
                let count = detail
                    .map(|d| {
                        d.tracks
                            .iter()
                            .filter(|e| e.is_available && e.track_id.is_some())
                            .count()
                    })
                    .unwrap_or(0);
                let q = st
                    .prefs
                    .download_quality
                    .clone()
                    .filter(|v| !v.trim().is_empty())
                    .unwrap_or_else(|| "original".to_string());
                let warn = !network_allows_download(
                    is_network_unmetered_for_downloads(&st.active_network_kind),
                    st.prefs.download_over_mobile_data.unwrap_or(false),
                );
                (title, count, st.locale, q, warn)
            };
            if track_count == 0 {
                return;
            }
            if let Some(ui) = ctrl.weak_app.upgrade() {
                ui.set_batch_download_kind(SharedString::from("playlist"));
                ui.set_batch_download_target_id(playlist_id);
                ui.set_batch_download_title(SharedString::from(title.as_str()));
                ui.set_batch_download_subtitle(SharedString::from(format_tracks(
                    locale,
                    track_count,
                )));
                ui.set_batch_download_quality(SharedString::from(def_q.as_str()));
                ui.set_batch_download_wifi_warning(wifi_warn);
                ui.set_batch_download_open(true);
            }
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_cancel_playlist_download(move |playlist_id| {
            let ids: Vec<String> = {
                let st = ctrl.state.lock().unwrap();
                st.playlist_ui
                    .selected_detail
                    .as_ref()
                    .filter(|d| d.playlist.id.to_string() == playlist_id.as_str())
                    .map(|d| {
                        d.tracks
                            .iter()
                            .filter(|e| e.is_available)
                            .filter_map(|e| e.track_id.map(|u| u.to_string()))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            if ctrl.downloads.cancel_batch(&ids).is_ok() {
                ctrl.sync_downloads_ui();
            }
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_confirm_batch_download(move |kind, target_id, quality_id| {
            let (base_url, token, track_ids, overrides, is_unmetered, allow_mobile) = {
                let st = ctrl.state.lock().unwrap();
                let ids: Vec<String> = match kind.as_str() {
                    "album" => {
                        let mut tracks: Vec<&Track> = st
                            .tracks
                            .iter()
                            .filter(|t| t.album_id.to_string() == target_id.as_str())
                            .collect();
                        tracks.sort_by_key(|t| (t.disc_number, t.track_number));
                        tracks.into_iter().map(|t| t.id.to_string()).collect()
                    }
                    "playlist" => st
                        .playlist_ui
                        .selected_detail
                        .as_ref()
                        .filter(|d| d.playlist.id.to_string() == target_id.as_str())
                        .map(|d| {
                            d.tracks
                                .iter()
                                .filter(|e| e.is_available)
                                .filter_map(|e| e.track_id.map(|u| u.to_string()))
                                .collect()
                        })
                        .unwrap_or_default(),
                    _ => Vec::new(),
                };
                (
                    st.server_url.clone(),
                    st.bearer_token.clone(),
                    ids,
                    st.prefs.track_download_quality_overrides.clone(),
                    is_network_unmetered_for_downloads(&st.active_network_kind),
                    st.prefs.download_over_mobile_data.unwrap_or(false),
                )
            };
            if base_url.trim().is_empty() || token.trim().is_empty() || track_ids.is_empty() {
                return;
            }
            let chosen_q = if quality_id.trim().is_empty() {
                "original".to_string()
            } else {
                quality_id.trim().to_string()
            };
            let on_change = ctrl.download_change_notifier();
            if ctrl
                .downloads
                .enqueue_batch_download(
                    ctrl.runtime.handle(),
                    base_url,
                    token,
                    &track_ids,
                    &overrides,
                    EnqueueOptions {
                        quality_id: chosen_q,
                        allow_downgrade: false,
                        is_wifi_or_unmetered: is_unmetered,
                        allow_mobile_data: allow_mobile,
                    },
                    on_change,
                )
                .is_ok()
            {
                ctrl.sync_downloads_ui();
            }
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_download_over_mobile_data_toggled(move |enabled| {
            let (prefs_snap, base_url, token, is_unmetered) = {
                let mut st = ctrl.state.lock().unwrap();
                st.prefs.download_over_mobile_data = Some(enabled);
                (
                    st.prefs.clone(),
                    st.server_url.clone(),
                    st.bearer_token.clone(),
                    is_network_unmetered_for_downloads(&st.active_network_kind),
                )
            };
            ctrl.persist_prefs_async(prefs_snap);
            let on_change = ctrl.download_change_notifier();
            ctrl.downloads.on_network_or_policy_changed(
                is_unmetered,
                enabled,
                false,
                ctrl.runtime.handle(),
                base_url,
                token,
                on_change,
            );
            ctrl.sync_downloads_ui();
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_open_downloads_tab(move || {
            {
                let mut st = ctrl.state.lock().unwrap();
                st.selected_album_id.clear();
                st.selected_artist_id.clear();
                st.playlist_ui.selected_playlist_id.clear();
            }
            if let Some(ui) = ctrl.weak_app.upgrade() {
                ui.set_selected_album_id(SharedString::new());
                ui.set_selected_artist_id(SharedString::new());
                ui.set_selected_playlist_id(SharedString::new());
                ui.set_active_tab(2);
                ui.set_library_sub_tab(4);
            }
            ctrl.sync_downloads_ui();
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_cancel_download(move |id| {
            if ctrl.downloads.cancel_download(id.as_str()).is_ok() {
                ctrl.sync_downloads_ui();
            }
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_remove_download(move |id| {
            let tid = id.to_string();
            let active_id = ctrl.active_playing_track_id();
            if let Some(ui) = ctrl.weak_app.upgrade() {
                ui.set_storage_busy(true);
            }
            let c_bg = ctrl.clone();
            ctrl.runtime.spawn(async move {
                let dl = Arc::clone(&c_bg.downloads);
                let tid_bg = tid.clone();
                let res = tokio::task::spawn_blocking(move || {
                    dl.remove_downloads_batch(&[tid_bg], active_id.as_deref())
                })
                .await
                .unwrap_or_else(|e| crate::downloads::BatchRemoveResult {
                    removed_count: 0,
                    removed_bytes: 0,
                    skipped_active: false,
                    errors: vec![e.to_string()],
                });
                {
                    let mut st = c_bg.state.lock().unwrap();
                    let s = strings_for(st.locale);
                    if res.skipped_active {
                        st.storage_status_note = s.storage_active_protected_note.to_string();
                    } else {
                        st.selected_download_ids.remove(&tid);
                        st.storage_status_note.clear();
                    }
                }
                let c_ui = c_bg.clone_handle();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = c_ui.weak_app.upgrade() {
                        ui.set_storage_busy(false);
                    }
                    c_ui.sync_downloads_ui();
                });
            });
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_toggle_download_select(move |id| {
            {
                let mut st = ctrl.state.lock().unwrap();
                let tid = id.to_string();
                if !st.selected_download_ids.remove(&tid) {
                    st.selected_download_ids.insert(tid);
                }
                st.storage_status_note.clear();
            }
            ctrl.sync_storage_ui();
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_remove_selected_downloads(move || {
            let (selected_count, locale) = {
                let st = ctrl.state.lock().unwrap();
                (st.selected_download_ids.len(), st.locale)
            };
            if selected_count == 0 {
                return;
            }
            if let Some(ui) = ctrl.weak_app.upgrade() {
                let s = strings_for(locale);
                ui.set_confirm_kind(SharedString::from("remove_selected_downloads"));
                ui.set_confirm_title(SharedString::from(s.storage_confirm_delete_selected_title));
                ui.set_confirm_body(SharedString::from(match locale {
                    Locale::Ru => format!(
                        "Выбранных треков: {}. {}",
                        selected_count, s.storage_active_protected_note
                    ),
                    Locale::En => format!(
                        "Selected tracks: {}. {}",
                        selected_count, s.storage_active_protected_note
                    ),
                }));
                ui.set_confirm_label(SharedString::from(s.storage_confirm_btn));
                ui.set_confirm_open(true);
            }
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_download_quality_selected(move |quality_id| {
            let prefs_snap = {
                let mut st = ctrl.state.lock().unwrap();
                let valid = st
                    .download_capabilities
                    .profiles
                    .iter()
                    .any(|p| p.id == quality_id.as_str());
                if !valid {
                    return;
                }
                st.prefs.download_quality = Some(quality_id.to_string());
                st.prefs.clone()
            };
            ctrl.persist_prefs_async(prefs_snap);
            ctrl.sync_downloads_ui();
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_stream_auto_network_toggled(move |enabled| {
            let prefs_snap = {
                let mut st = ctrl.state.lock().unwrap();
                st.prefs.stream_auto_network = Some(enabled);
                st.session_stream_override = None;
                st.stream_quality_error.clear();
                st.prefs.clone()
            };
            ctrl.persist_prefs_async(prefs_snap);
            ctrl.switch_active_stream_quality(None);
            ctrl.sync_downloads_ui();
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_stream_quality_global_selected(move |quality_id| {
            let prefs_snap = {
                let mut st = ctrl.state.lock().unwrap();
                let valid = st
                    .download_capabilities
                    .profiles
                    .iter()
                    .any(|p| p.id == quality_id.as_str());
                if !valid {
                    st.stream_quality_error =
                        format!("Streaming profile '{}' is unavailable", quality_id);
                    return;
                }
                st.prefs.stream_quality_global = Some(quality_id.to_string());
                st.session_stream_override = None;
                st.stream_quality_error.clear();
                st.prefs.clone()
            };
            ctrl.persist_prefs_async(prefs_snap);
            ctrl.switch_active_stream_quality(None);
            ctrl.sync_downloads_ui();
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_stream_quality_wifi_selected(move |quality_id| {
            let prefs_snap = {
                let mut st = ctrl.state.lock().unwrap();
                let valid = st
                    .download_capabilities
                    .profiles
                    .iter()
                    .any(|p| p.id == quality_id.as_str());
                if !valid {
                    st.stream_quality_error =
                        format!("Streaming profile '{}' is unavailable", quality_id);
                    return;
                }
                st.prefs.stream_quality_wifi = Some(quality_id.to_string());
                st.session_stream_override = None;
                st.stream_quality_error.clear();
                st.prefs.clone()
            };
            ctrl.persist_prefs_async(prefs_snap);
            ctrl.switch_active_stream_quality(None);
            ctrl.sync_downloads_ui();
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_stream_quality_mobile_selected(move |quality_id| {
            let prefs_snap = {
                let mut st = ctrl.state.lock().unwrap();
                let valid = st
                    .download_capabilities
                    .profiles
                    .iter()
                    .any(|p| p.id == quality_id.as_str());
                if !valid {
                    st.stream_quality_error =
                        format!("Streaming profile '{}' is unavailable", quality_id);
                    return;
                }
                st.prefs.stream_quality_mobile = Some(quality_id.to_string());
                st.session_stream_override = None;
                st.stream_quality_error.clear();
                st.prefs.clone()
            };
            ctrl.persist_prefs_async(prefs_snap);
            ctrl.switch_active_stream_quality(None);
            ctrl.sync_downloads_ui();
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_active_stream_quality_selected(move |quality_id| {
            ctrl.switch_active_stream_quality(Some(quality_id.as_str()));
            ctrl.sync_downloads_ui();
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_clear_downloads(move || {
            let dl = ctrl.downloads.storage_breakdown();
            let total_records =
                dl.completed_count + dl.active_count + dl.queued_count + dl.failed_count;
            if total_records == 0 && dl.total_bytes == 0 {
                return;
            }
            if let Some(ui) = ctrl.weak_app.upgrade() {
                let locale = ctrl.state.lock().unwrap().locale;
                let s = strings_for(locale);
                let size_str = format_bytes_human(dl.total_bytes);
                ui.set_confirm_kind(SharedString::from("clear_downloads"));
                ui.set_confirm_title(SharedString::from(s.storage_confirm_clear_downloads_title));
                ui.set_confirm_body(SharedString::from(match locale {
                    Locale::Ru => format!(
                        "Будет удалено загрузок: {} ({}). {}",
                        total_records, size_str, s.storage_active_protected_note
                    ),
                    Locale::En => format!(
                        "This will delete {} downloaded/queued items ({}). {}",
                        total_records, size_str, s.storage_active_protected_note
                    ),
                }));
                ui.set_confirm_label(SharedString::from(s.storage_confirm_btn));
                ui.set_confirm_open(true);
            }
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_stream_cache_limit_selected(move |limit_mb| {
            let clamped_mb = limit_mb.clamp(32, 2048) as u64;
            let new_bytes = clamped_mb * 1024 * 1024;
            let prefs_snap = {
                let mut st = ctrl.state.lock().unwrap();
                st.prefs.stream_cache_max_bytes = Some(new_bytes);
                st.storage_status_note.clear();
                st.prefs.clone()
            };
            ctrl.persist_prefs_async(prefs_snap);
            if let Some(ui) = ctrl.weak_app.upgrade() {
                ui.set_storage_busy(true);
            }
            let c_bg = ctrl.clone();
            ctrl.runtime.spawn(async move {
                let _ = tokio::task::spawn_blocking(move || {
                    if let Some(sc) = crate::stream_cache::global_stream_cache() {
                        sc.set_max_bytes(new_bytes);
                    }
                })
                .await;
                let c_ui = c_bg.clone_handle();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = c_ui.weak_app.upgrade() {
                        ui.set_storage_busy(false);
                    }
                    c_ui.sync_storage_ui();
                });
            });
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_clear_stream_cache(move || {
            if let Some(ui) = ctrl.weak_app.upgrade() {
                let locale = ctrl.state.lock().unwrap().locale;
                let s = strings_for(locale);
                ui.set_confirm_kind(SharedString::from("clear_stream_cache"));
                ui.set_confirm_title(SharedString::from(s.storage_confirm_clear_stream_title));
                ui.set_confirm_body(SharedString::from(s.storage_confirm_clear_stream_body));
                ui.set_confirm_label(SharedString::from(s.storage_confirm_btn));
                ui.set_confirm_open(true);
            }
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_clear_artwork_cache(move || {
            if let Some(ui) = ctrl.weak_app.upgrade() {
                let locale = ctrl.state.lock().unwrap().locale;
                let s = strings_for(locale);
                ui.set_confirm_kind(SharedString::from("clear_artwork_cache"));
                ui.set_confirm_title(SharedString::from(s.storage_confirm_clear_artwork_title));
                ui.set_confirm_body(SharedString::from(s.storage_confirm_clear_artwork_body));
                ui.set_confirm_label(SharedString::from(s.storage_confirm_btn));
                ui.set_confirm_open(true);
            }
        });
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl = ctrl.clone();
        ui.on_reconcile_storage(move || {
            if let Some(ui) = ctrl.weak_app.upgrade() {
                ui.set_storage_busy(true);
            }
            let c_bg = ctrl.clone();
            ctrl.runtime.spawn(async move {
                let dl = Arc::clone(&c_bg.downloads);
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = dl.reconcile();
                    if let Some(sc) = crate::stream_cache::global_stream_cache() {
                        let _ = sc.reconcile();
                    }
                })
                .await;
                {
                    let mut st = c_bg.state.lock().unwrap();
                    st.storage_status_note.clear();
                }
                let c_ui = c_bg.clone_handle();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = c_ui.weak_app.upgrade() {
                        ui.set_storage_busy(false);
                    }
                    c_ui.sync_downloads_ui();
                });
            });
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_toggle_play_pause(move || {
            let status = ctrl.state.lock().unwrap().playback.toggle_play_pause();
            match status {
                PlaybackStatus::Paused => bridge::audio_pause(),
                PlaybackStatus::Playing => bridge::audio_resume(),
                _ => {}
            }
            ctrl.sync_playback_ui(false);
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_next_track(move || {
            let (next_tr, url, tok) = {
                let mut st = ctrl.state.lock().unwrap();
                (
                    st.playback.next_track(),
                    st.server_url.clone(),
                    st.bearer_token.clone(),
                )
            };
            if let Some(tr) = next_tr {
                ctrl.dispatch_play(&tr, &url, &tok);
            } else {
                bridge::audio_stop();
            }
            ctrl.sync_playback_ui(false);
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_prev_track(move || {
            let (prev_tr, url, tok) = {
                let mut st = ctrl.state.lock().unwrap();
                (
                    st.playback.prev_track(),
                    st.server_url.clone(),
                    st.bearer_token.clone(),
                )
            };
            if let Some(tr) = prev_tr {
                ctrl.dispatch_play(&tr, &url, &tok);
            }
            ctrl.sync_playback_ui(false);
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_toggle_shuffle(move || {
            let mut st = ctrl.state.lock().unwrap();
            st.playback.shuffle = !st.playback.shuffle;
            drop(st);
            ctrl.sync_playback_ui(false);
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_cycle_repeat(move || {
            let mut st = ctrl.state.lock().unwrap();
            st.playback.repeat = st.playback.repeat.next();
            drop(st);
            ctrl.sync_playback_ui(false);
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_seek_ratio(move |ratio| {
            ctrl.seek_to_ratio(ratio);
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_select_queue_index(move |idx| {
            let (tr_opt, url, tok) = {
                let mut st = ctrl.state.lock().unwrap();
                let selected = if idx >= 0 {
                    st.playback.select_index(idx as usize)
                } else {
                    None
                };
                (selected, st.server_url.clone(), st.bearer_token.clone())
            };
            if let Some(tr) = tr_opt {
                ctrl.dispatch_play(&tr, &url, &tok);
            }
            ctrl.sync_playback_ui(false);
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_move_queue_item(move |from, to| {
            if from >= 0 && to >= 0 {
                ctrl.state
                    .lock()
                    .unwrap()
                    .playback
                    .move_item(from as usize, to as usize);
                ctrl.sync_playback_ui(false);
            }
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_remove_queue_item(move |idx| {
            if idx >= 0 {
                ctrl.state.lock().unwrap().playback.remove_at(idx as usize);
                ctrl.sync_playback_ui(false);
            }
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_confirm_accepted(move |kind| match kind.as_str() {
            "clear_queue" => {
                ctrl.state.lock().unwrap().playback.clear_queue();
                bridge::audio_stop();
                ctrl.sync_playback_ui(false);
            }
            "disconnect" => {
                ctrl.stop_pairing_poll_loop();
                ctrl.stop_ws_sync();
                bridge::audio_stop();
                let _ = ctrl.store.clear_credentials();
                let _ = ctrl.store.clear_pending_pairing_blob();
                let mut st = ctrl.state.lock().unwrap();
                st.bearer_token.clear();
                st.device_id = None;
                st.server_id = None;
                st.server_name.clear();
                st.endpoint_urls.clear();
                st.prefs.server_id = None;
                st.prefs.endpoint_urls.clear();
                let _ = save_preferences(Some(ctrl.prefs_path.as_path()), &st.prefs);
                st.connection_state = ConnectionState::Offline;
                st.devices.clear();
                st.pairing_status = PairingUiStatus::Idle;
                st.pairing_request_id.clear();
                st.pairing_error.clear();
                st.pairing_needs_manual_capability = false;
                st.revision_tracker = RevisionTracker::new();
                st.stream_error.clear();
                drop(st);
                ctrl.sync_connection_and_settings_ui();
                ctrl.sync_devices_ui();
                ctrl.sync_pairing_ui();
            }
            "delete_playlist" => {
                let (client_opt, del_id) = {
                    let st = ctrl.state.lock().unwrap();
                    (st.api_client(), st.playlist_ui.deleting_playlist_id.clone())
                };
                #[cfg(feature = "lite")]
                {
                    let Some(pid_str) = del_id else {
                        return;
                    };
                    let Ok(pid) = Uuid::parse_str(pid_str.trim()) else {
                        return;
                    };
                    {
                        let mut store = ctrl.lite_playlists.lock().unwrap();
                        if store.delete_playlist(pid).is_ok() {
                            let _ = store.save_playlists(&ctrl.app_data_dir);
                        }
                    }
                    {
                        let mut st = ctrl.state.lock().unwrap();
                        st.playlist_ui.playlists.retain(|p| p.id != pid);
                        if st.playlist_ui.selected_playlist_id == pid_str {
                            st.playlist_ui.selected_playlist_id.clear();
                            st.playlist_ui.selected_detail = None;
                        }
                        st.playlist_ui.deleting_playlist_id = None;
                    }
                    ctrl.sync_playlists_ui();
                    return;
                }
                let (Some(client), Some(pid_str)) = (client_opt, del_id) else {
                    return;
                };
                let Ok(pid) = Uuid::parse_str(pid_str.trim()) else {
                    return;
                };
                let c_bg = ctrl.clone();
                ctrl.runtime.spawn(async move {
                    if client.delete_playlist(pid).await.is_ok() {
                        let key = playlist_art_cache_key(&pid_str);
                        {
                            let mut st = c_bg.state.lock().unwrap();
                            st.playlist_ui.playlists.retain(|p| p.id != pid);
                            st.playlist_ui.artwork_stamps.remove(&pid_str);
                            st.artwork_pixels.remove(&key);
                            st.artwork_versions.remove(&key);
                            c_bg.cache.remove_artwork(&key);
                            if st.playlist_ui.selected_playlist_id == pid_str {
                                st.playlist_ui.selected_playlist_id.clear();
                                st.playlist_ui.selected_detail = None;
                            }
                            st.playlist_ui.deleting_playlist_id = None;
                        }
                        let c_ui = c_bg.clone_handle();
                        let _ = slint::invoke_from_event_loop(move || c_ui.sync_playlists_ui());
                    }
                });
            }
            "delete_revoked_device" => {
                let (client_opt, del_id, locale) = {
                    let mut st = ctrl.state.lock().unwrap();
                    st.devices_error.clear();
                    (st.api_client(), st.deleting_device_id.take(), st.locale)
                };
                let (Some(client), Some(did)) = (client_opt, del_id) else {
                    return;
                };
                if let Some(ui) = ctrl.weak_app.upgrade() {
                    ui.set_devices_busy(true);
                    ui.set_devices_error(SharedString::new());
                }
                let c_bg = ctrl.clone();
                ctrl.runtime.spawn(async move {
                    match client.delete_revoked_device(&did).await {
                        Ok(_) => {
                            let refreshed = client.devices().await.ok();
                            {
                                let mut st = c_bg.state.lock().unwrap();
                                st.devices_error.clear();
                                if let Some(list) = refreshed {
                                    st.devices = list;
                                } else {
                                    st.devices.retain(|d| d.id != did);
                                }
                            }
                            let c_ui = c_bg.clone_handle();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(ui) = c_ui.weak_app.upgrade() {
                                    ui.set_devices_busy(false);
                                }
                                c_ui.sync_devices_ui();
                            });
                        }
                        Err(err) => {
                            let msg = match err {
                                SharedError::Http { status: 403, .. } => match locale {
                                    Locale::Ru => "Удаление устройств доступно только с токеном администратора".to_string(),
                                    Locale::En => "Deleting devices requires an operator token".to_string(),
                                },
                                other => other.to_string(),
                            };
                            {
                                let mut st = c_bg.state.lock().unwrap();
                                st.devices_error = msg.clone();
                            }
                            let c_ui = c_bg.clone_handle();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(ui) = c_ui.weak_app.upgrade() {
                                    ui.set_devices_busy(false);
                                }
                                c_ui.sync_devices_ui();
                            });
                        }
                    }
                });
            }
            "delete_all_revoked_devices" => {
                let (client_opt, locale) = {
                    let mut st = ctrl.state.lock().unwrap();
                    st.devices_error.clear();
                    (st.api_client(), st.locale)
                };
                let Some(client) = client_opt else {
                    return;
                };
                if let Some(ui) = ctrl.weak_app.upgrade() {
                    ui.set_devices_busy(true);
                    ui.set_devices_error(SharedString::new());
                }
                let c_bg = ctrl.clone();
                ctrl.runtime.spawn(async move {
                    match client.delete_all_revoked_devices().await {
                        Ok(_) => {
                            let refreshed = client.devices().await.ok();
                            {
                                let mut st = c_bg.state.lock().unwrap();
                                st.devices_error.clear();
                                if let Some(list) = refreshed {
                                    st.devices = list;
                                } else {
                                    st.devices.retain(|d| d.revoked_at.is_none());
                                }
                            }
                            let c_ui = c_bg.clone_handle();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(ui) = c_ui.weak_app.upgrade() {
                                    ui.set_devices_busy(false);
                                }
                                c_ui.sync_devices_ui();
                            });
                        }
                        Err(err) => {
                            let msg = match err {
                                SharedError::Http { status: 403, .. } => match locale {
                                    Locale::Ru => "Удаление устройств доступно только с токеном администратора".to_string(),
                                    Locale::En => "Deleting devices requires an operator token".to_string(),
                                },
                                other => other.to_string(),
                            };
                            {
                                let mut st = c_bg.state.lock().unwrap();
                                st.devices_error = msg;
                            }
                            let c_ui = c_bg.clone_handle();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(ui) = c_ui.weak_app.upgrade() {
                                    ui.set_devices_busy(false);
                                }
                                c_ui.sync_devices_ui();
                            });
                        }
                    }
                });
            }
            #[cfg(not(feature = "lite"))]
            "clear_stream_cache" => {
                if let Some(ui) = ctrl.weak_app.upgrade() {
                    ui.set_storage_busy(true);
                }
                let c_bg = ctrl.clone();
                ctrl.runtime.spawn(async move {
                    let pinned_active = tokio::task::spawn_blocking(move || {
                        if let Some(sc) = crate::stream_cache::global_stream_cache() {
                            let _ = sc.clear_all();
                            sc.stats().pinned_count > 0
                        } else {
                            false
                        }
                    })
                    .await
                    .unwrap_or(false);
                    {
                        let mut st = c_bg.state.lock().unwrap();
                        let s = strings_for(st.locale);
                        if pinned_active {
                            st.storage_status_note = s.storage_active_protected_note.to_string();
                        } else {
                            st.storage_status_note.clear();
                        }
                    }
                    let c_ui = c_bg.clone_handle();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = c_ui.weak_app.upgrade() {
                            ui.set_storage_busy(false);
                        }
                        c_ui.sync_storage_ui();
                    });
                });
            }
            "clear_artwork_cache" => {
                {
                    let mut st = ctrl.state.lock().unwrap();
                    st.artwork_pixels.clear();
                    st.artwork_versions.clear();
                    st.storage_status_note.clear();
                }
                if let Some(ui) = ctrl.weak_app.upgrade() {
                    ui.set_storage_busy(true);
                }
                let c_bg = ctrl.clone();
                ctrl.runtime.spawn(async move {
                    let cache = c_bg.cache.clone();
                    let _ = tokio::task::spawn_blocking(move || cache.clear_artwork_cache()).await;
                    let c_ui = c_bg.clone_handle();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = c_ui.weak_app.upgrade() {
                            ui.set_storage_busy(false);
                        }
                        c_ui.sync_artwork_cleared_ui();
                    });
                });
            }
            #[cfg(not(feature = "lite"))]
            "clear_downloads" => {
                let active_id = ctrl.active_playing_track_id();
                if let Some(ui) = ctrl.weak_app.upgrade() {
                    ui.set_storage_busy(true);
                }
                let c_bg = ctrl.clone();
                ctrl.runtime.spawn(async move {
                    let dl = Arc::clone(&c_bg.downloads);
                    let res = tokio::task::spawn_blocking(move || {
                        dl.remove_all_downloads_safe(active_id.as_deref())
                    })
                    .await
                    .unwrap_or_else(|e| crate::downloads::BatchRemoveResult {
                        removed_count: 0,
                        removed_bytes: 0,
                        skipped_active: false,
                        errors: vec![e.to_string()],
                    });
                    {
                        let mut st = c_bg.state.lock().unwrap();
                        let s = strings_for(st.locale);
                        st.selected_download_ids.clear();
                        if res.skipped_active {
                            st.storage_status_note = s.storage_active_protected_note.to_string();
                        } else {
                            st.storage_status_note.clear();
                        }
                    }
                    let c_ui = c_bg.clone_handle();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = c_ui.weak_app.upgrade() {
                            ui.set_storage_busy(false);
                        }
                        c_ui.sync_downloads_ui();
                    });
                });
            }
            #[cfg(not(feature = "lite"))]
            "remove_selected_downloads" => {
                let ids: Vec<String> = ctrl
                    .state
                    .lock()
                    .unwrap()
                    .selected_download_ids
                    .iter()
                    .cloned()
                    .collect();
                if ids.is_empty() {
                    return;
                }
                let active_id = ctrl.active_playing_track_id();
                if let Some(ui) = ctrl.weak_app.upgrade() {
                    ui.set_storage_busy(true);
                }
                let c_bg = ctrl.clone();
                ctrl.runtime.spawn(async move {
                    let dl = Arc::clone(&c_bg.downloads);
                    let ids_bg = ids.clone();
                    let res = tokio::task::spawn_blocking(move || {
                        dl.remove_downloads_batch(&ids_bg, active_id.as_deref())
                    })
                    .await
                    .unwrap_or_else(|e| crate::downloads::BatchRemoveResult {
                        removed_count: 0,
                        removed_bytes: 0,
                        skipped_active: false,
                        errors: vec![e.to_string()],
                    });
                    {
                        let mut st = c_bg.state.lock().unwrap();
                        let s = strings_for(st.locale);
                        if res.skipped_active {
                            st.storage_status_note = s.storage_active_protected_note.to_string();
                        } else {
                            st.selected_download_ids.clear();
                            st.storage_status_note.clear();
                        }
                    }
                    let c_ui = c_bg.clone_handle();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = c_ui.weak_app.upgrade() {
                            ui.set_storage_busy(false);
                        }
                        c_ui.sync_downloads_ui();
                    });
                });
            }
            _ => {}
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_request_disconnect(move || {
            if let Some(ui) = ctrl.weak_app.upgrade() {
                let locale = ctrl.state.lock().unwrap().locale;
                let s = strings_for(locale);
                ui.set_confirm_kind(SharedString::from("disconnect"));
                ui.set_confirm_title(SharedString::from(s.settings_disconnect));
                ui.set_confirm_body(SharedString::from(match locale {
                    Locale::Ru => "Токен доступа будет удалён из защищённого хранилища устройства.",
                    Locale::En => {
                        "Your stored device bearer token will be erased from secure storage."
                    }
                }));
                ui.set_confirm_label(SharedString::from(s.confirm));
                ui.set_confirm_open(true);
            }
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_clear_cache(move || {
            {
                let mut st = ctrl.state.lock().unwrap();
                st.artwork_pixels.clear();
                st.artwork_versions.clear();
            }
            let c_bg = ctrl.clone();
            ctrl.runtime.spawn(async move {
                let cache = c_bg.cache.clone();
                let _ = tokio::task::spawn_blocking(move || cache.clear_all()).await;
                let c_ui = c_bg.clone_handle();
                let _ = slint::invoke_from_event_loop(move || c_ui.sync_artwork_cleared_ui());
            });
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_test_connection(move || {
            ctrl.stop_ws_sync();
            let candidate_url = if let Some(ui) = ctrl.weak_app.upgrade() {
                ui.get_server_url().trim().to_string()
            } else {
                ctrl.state.lock().unwrap().server_url.clone()
            };
            let locale = ctrl.state.lock().unwrap().locale;
            match validate_plain_http_url(&candidate_url, locale) {
                Ok(valid_url) => {
                    let (expected_sid, has_tok, known_eps) = {
                        let mut st = ctrl.state.lock().unwrap();
                        st.stream_error.clear();
                        st.connection_state = ConnectionState::Connecting;
                        (
                            st.server_id.clone(),
                            !st.bearer_token.trim().is_empty(),
                            st.endpoint_urls.clone(),
                        )
                    };
                    ctrl.sync_connection_and_settings_ui();

                    let c = ctrl.clone();
                    ctrl.runtime.spawn(async move {
                        let http = reqwest::Client::builder()
                            .timeout(Duration::from_secs(4))
                            .build()
                            .unwrap_or_default();
                        let candidates = if has_tok {
                            // Verify explicit URL against expected server_id without falling back to old URL
                            Vec::new()
                        } else {
                            known_eps
                        };
                        match resolve_server_endpoint(
                            &http,
                            if has_tok { expected_sid.as_deref() } else { None },
                            &valid_url,
                            &candidates,
                            false,
                            DISCOVERY_DEFAULT_PORT,
                        )
                        .await
                        {
                            Ok((resolved_url, health, merged_eps)) => {
                                let new_sid = (!health.server_id.trim().is_empty())
                                    .then(|| health.server_id.clone())
                                    .or(expected_sid);
                                let new_sname = if !health.server_name.trim().is_empty() {
                                    health.server_name.clone()
                                } else {
                                    c.state.lock().unwrap().server_name.clone()
                                };
                                let mut merged_eps = merged_eps;
                                if has_tok {
                                    let tok = c.state.lock().unwrap().bearer_token.clone();
                                    if !tok.trim().is_empty() {
                                        if let Ok(net_info) =
                                            ApiClient::new(&resolved_url, &tok)
                                                .network_endpoints()
                                                .await
                                        {
                                            let remote_urls: Vec<String> = net_info
                                                .endpoints
                                                .into_iter()
                                                .map(|e| e.url)
                                                .collect();
                                            if !remote_urls.is_empty() {
                                                merged_eps = merge_endpoints(
                                                    &resolved_url,
                                                    &merged_eps,
                                                    &remote_urls,
                                                );
                                            }
                                        }
                                    }
                                }
                                if let Ok(Some(mut creds)) = c.store.load_credentials() {
                                    creds.server_url = resolved_url.clone();
                                    creds.server_id = new_sid.clone();
                                    if !new_sname.is_empty() {
                                        creds.server_name = Some(new_sname.clone());
                                    }
                                    creds.endpoint_urls = merge_endpoints(
                                        &resolved_url,
                                        &creds.endpoint_urls,
                                        &merged_eps,
                                    );
                                    let _ = c.store.save_credentials(&creds);
                                }
                                {
                                    let mut st = c.state.lock().unwrap();
                                    st.server_url = resolved_url.clone();
                                    st.server_id = new_sid.clone();
                                    st.server_name = new_sname;
                                    st.endpoint_urls =
                                        merge_endpoints(&resolved_url, &st.endpoint_urls, &merged_eps);
                                    st.prefs.server_url = Some(resolved_url);
                                    st.prefs.server_id = new_sid;
                                    st.prefs.endpoint_urls = st.endpoint_urls.clone();
                                    let _ = save_preferences(Some(c.prefs_path.as_path()), &st.prefs);
                                    st.revision_tracker = RevisionTracker::new();
                                    if !has_tok {
                                        st.connection_state = ConnectionState::Offline;
                                    }
                                }
                                let c_ui = c.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    c_ui.sync_connection_and_settings_ui();
                                    if has_tok {
                                        c_ui.refresh_all_async();
                                        c_ui.start_ws_sync();
                                    }
                                });
                            }
                            Err(EndpointResolutionError::ServerIdentityMismatch { .. }) => {
                                let msg = match locale {
                                    Locale::Ru => "По этому адресу отвечает другой сервер Harmonia (server_id не совпадает). Используйте новый сопряжённый профиль или верните прежний адрес.".to_string(),
                                    Locale::En => "Another Harmonia server responded at that URL (server_id mismatch). Keep the same server or disconnect to pair with the new one.".to_string(),
                                };
                                {
                                    let mut st = c.state.lock().unwrap();
                                    st.connection_state = ConnectionState::AuthError(msg.clone());
                                    st.stream_error = msg;
                                }
                                let c_ui = c.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    c_ui.sync_connection_and_settings_ui();
                                });
                            }
                            Err(err) => {
                                let ts_vpn_active = c.state.lock().unwrap().tailscale_status.vpn_active;
                                let msg = if harmonia_shared::is_tailscale_endpoint(&valid_url) && !ts_vpn_active {
                                    tailscale_off_error_message(locale).to_string()
                                } else {
                                    err.to_string()
                                };
                                {
                                    let mut st = c.state.lock().unwrap();
                                    st.connection_state = ConnectionState::ConnectionFailed(msg.clone());
                                    st.stream_error = msg;
                                }
                                let c_ui = c.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    c_ui.sync_connection_and_settings_ui();
                                });
                            }
                        }
                    });
                }
                Err(err) => {
                    let mut st = ctrl.state.lock().unwrap();
                    st.connection_state = ConnectionState::ConnectionFailed(err.clone());
                    st.stream_error = err;
                    drop(st);
                    ctrl.sync_connection_and_settings_ui();
                }
            }
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_discover_servers(move || {
            let (locale, current_url) = {
                let st = ctrl.state.lock().unwrap();
                (st.locale, st.server_url.clone())
            };
            if let Some(ui) = ctrl.weak_app.upgrade() {
                ui.set_discovering_servers(true);
                ui.set_discovery_status(SharedString::from(match locale {
                    Locale::Ru => "Поиск серверов Harmonia в сети...",
                    Locale::En => "Discovering Harmonia servers...",
                }));
            }
            let c = ctrl.clone();
            ctrl.runtime.spawn(async move {
                let extra = if current_url.trim().is_empty() {
                    Vec::new()
                } else {
                    vec![current_url]
                };
                let found = discover_lan_servers(
                    Duration::from_millis(950),
                    DISCOVERY_DEFAULT_PORT,
                    &extra,
                )
                .await;
                let c_ui = c.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    let items: Vec<DiscoveredServerItem> = found
                        .iter()
                        .map(|srv| DiscoveredServerItem {
                            server_id: SharedString::from(srv.server_id.as_str()),
                            server_name: SharedString::from(srv.server_name.as_str()),
                            primary_url: SharedString::from(srv.primary_url.as_str()),
                            endpoints_label: SharedString::from(srv.endpoints.join(" · ")),
                        })
                        .collect();
                    let locale = {
                        let mut st = c_ui.state.lock().unwrap();
                        st.discovered_servers = found;
                        st.locale
                    };
                    let status = if items.is_empty() {
                        match locale {
                            Locale::Ru => {
                                "Серверы в локальной сети не найдены. Введите адрес вручную."
                            }
                            Locale::En => "No LAN servers found. Enter address manually.",
                        }
                        .to_string()
                    } else {
                        match locale {
                            Locale::Ru => format!("Найдено серверов: {}", items.len()),
                            Locale::En => format!("Servers found: {}", items.len()),
                        }
                    };
                    if let Some(ui) = c_ui.weak_app.upgrade() {
                        ui.set_discovered_servers(ModelRc::new(VecModel::from(items)));
                        ui.set_discovery_status(SharedString::from(status.as_str()));
                        ui.set_discovering_servers(false);
                    }
                });
            });
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_select_discovered_server(move |url| {
            let selected = url.to_string();
            let has_tok = !ctrl.state.lock().unwrap().bearer_token.trim().is_empty();
            if let Some(ui) = ctrl.weak_app.upgrade() {
                ui.set_server_url(SharedString::from(selected.as_str()));
                if ui.get_pairing_open() {
                    let eps = {
                        let mut st = ctrl.state.lock().unwrap();
                        let found_eps = st
                            .discovered_servers
                            .iter()
                            .find(|d| d.primary_url == selected || d.endpoints.contains(&selected))
                            .map(|d| d.endpoints.clone())
                            .unwrap_or_default();
                        st.server_url = selected.clone();
                        st.endpoint_urls = merge_endpoints(&selected, &found_eps, &[]);
                        st.endpoint_urls.clone()
                    };
                    let _ = eps;
                    let dname = ui.get_pairing_device_name().to_string();
                    ui.invoke_pairing_submit_direct(
                        SharedString::from(selected.as_str()),
                        SharedString::from(dname.as_str()),
                    );
                } else if has_tok {
                    // Do not overwrite RuntimeState server_id/endpoint_urls until on_test_connection
                    // verifies the target server_id matches stored credentials.
                    ui.invoke_test_connection();
                } else {
                    let mut st = ctrl.state.lock().unwrap();
                    let found_eps = st
                        .discovered_servers
                        .iter()
                        .find(|d| d.primary_url == selected || d.endpoints.contains(&selected))
                        .map(|d| d.endpoints.clone())
                        .unwrap_or_default();
                    st.server_url = selected;
                    st.endpoint_urls = merge_endpoints(&st.server_url, &found_eps, &[]);
                }
            }
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_refresh_devices(move || {
            ctrl.refresh_all_async();
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_request_delete_revoked_device(move |dev_id| {
            let did = dev_id.to_string();
            let (locale, dev_name, is_revoked) = {
                let mut st = ctrl.state.lock().unwrap();
                let found = st.devices.iter().find(|d| d.id == did);
                let revoked = found.map(|d| d.revoked_at.is_some()).unwrap_or(false);
                let name = found.map(|d| d.name.clone()).unwrap_or_default();
                if revoked {
                    st.deleting_device_id = Some(did.clone());
                }
                (st.locale, name, revoked)
            };
            if !is_revoked {
                return;
            }
            if let Some(ui) = ctrl.weak_app.upgrade() {
                let s = strings_for(locale);
                let body = if dev_name.is_empty() {
                    s.devices_delete_confirm_body.to_string()
                } else {
                    format!("{}\n\n«{}»", s.devices_delete_confirm_body, dev_name)
                };
                ui.set_confirm_kind(SharedString::from("delete_revoked_device"));
                ui.set_confirm_title(SharedString::from(s.devices_delete_confirm_title));
                ui.set_confirm_body(SharedString::from(body.as_str()));
                ui.set_confirm_label(SharedString::from(s.devices_delete_btn));
                ui.set_confirm_open(true);
            }
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_request_delete_all_revoked(move || {
            let (locale, revoked_count) = {
                let st = ctrl.state.lock().unwrap();
                let cnt = st.devices.iter().filter(|d| d.revoked_at.is_some()).count();
                (st.locale, cnt)
            };
            if revoked_count == 0 {
                return;
            }
            if let Some(ui) = ctrl.weak_app.upgrade() {
                let s = strings_for(locale);
                let body = format!("{} ({})", s.devices_delete_all_confirm_body, revoked_count);
                ui.set_confirm_kind(SharedString::from("delete_all_revoked_devices"));
                ui.set_confirm_title(SharedString::from(s.devices_delete_all_confirm_title));
                ui.set_confirm_body(SharedString::from(body.as_str()));
                ui.set_confirm_label(SharedString::from(s.devices_delete_btn));
                ui.set_confirm_open(true);
            }
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_open_pairing(move || {
            let fresh_ts = bridge::query_tailscale_status();
            {
                let mut st = ctrl.state.lock().unwrap();
                st.tailscale_status = fresh_ts;
            }
            if let Some(ui) = ctrl.weak_app.upgrade() {
                ui.set_pairing_open(true);
            }
            ctrl.sync_tailscale_ui();
            ctrl.sync_pairing_ui();
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_open_tailscale(move || {
            let _ = bridge::open_or_connect_tailscale();
            let fresh_ts = bridge::query_tailscale_status();
            {
                let mut st = ctrl.state.lock().unwrap();
                st.tailscale_status = fresh_ts;
            }
            ctrl.sync_tailscale_ui();
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_refresh_tailscale(move || {
            let fresh_ts = bridge::query_tailscale_status();
            let prev_active = {
                let mut st = ctrl.state.lock().unwrap();
                let prev = st.tailscale_status.vpn_active;
                st.tailscale_status = fresh_ts.clone();
                prev
            };
            ctrl.sync_tailscale_ui();
            #[cfg(not(feature = "lite"))]
            if fresh_ts.vpn_active && !prev_active {
                let c_bg = ctrl.clone();
                let (url_cur, sid_cur, eps_cur, tok_cur) = {
                    let st = c_bg.state.lock().unwrap();
                    (
                        st.server_url.clone(),
                        st.server_id.clone(),
                        st.endpoint_urls.clone(),
                        st.bearer_token.clone(),
                    )
                };
                if !url_cur.is_empty() && !tok_cur.trim().is_empty() {
                    ctrl.runtime.spawn(async move {
                        let http = reqwest::Client::builder()
                            .connect_timeout(Duration::from_secs(5))
                            .timeout(Duration::from_secs(6))
                            .build()
                            .unwrap_or_default();
                        if let Ok((resolved_url, health, merged_eps)) =
                            resolve_server_endpoint_for_network(
                                &http,
                                sid_cur.as_deref(),
                                &url_cur,
                                &eps_cur,
                                true,
                                false,
                                DISCOVERY_DEFAULT_PORT,
                            )
                            .await
                        {
                            let new_sid = (!health.server_id.trim().is_empty())
                                .then(|| health.server_id.clone())
                                .or(sid_cur);
                            let mut st = c_bg.state.lock().unwrap();
                            st.server_url = resolved_url.clone();
                            st.server_id = new_sid.clone();
                            st.endpoint_urls = merged_eps.clone();
                            st.prefs.server_url = Some(resolved_url);
                            st.prefs.server_id = new_sid;
                            st.prefs.endpoint_urls = merged_eps;
                            drop(st);
                            let c_ui = c_bg.clone();
                            let _ = slint::invoke_from_event_loop(move || {
                                c_ui.sync_connection_and_settings_ui();
                                c_ui.refresh_all_async();
                                c_ui.start_ws_sync();
                            });
                        }
                    });
                }
            }
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_pairing_scan_qr(move || {
            {
                let mut st = ctrl.state.lock().unwrap();
                st.last_handled_qr = None;
                st.pairing_status = PairingUiStatus::Scanning;
                st.pairing_error.clear();
            }
            ctrl.sync_pairing_ui();
            bridge::launch_qr_scanner();
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_pairing_submit_direct(move |server_url, device_name| {
            ctrl.stop_pairing_poll_loop();
            let url = server_url.to_string();
            let dname = device_name.to_string();
            let known_eps = {
                let mut st = ctrl.state.lock().unwrap();
                st.pairing_status = PairingUiStatus::Submitting;
                st.pairing_error.clear();
                st.pairing_needs_manual_capability = false;
                st.endpoint_urls.clone()
            };
            if let Some(ui) = ctrl.weak_app.upgrade() {
                ui.set_pairing_busy(true);
            }
            ctrl.sync_pairing_ui();

            let c = ctrl.clone();
            ctrl.runtime.spawn(async move {
                let pairing = PairingController::new(c.store.clone());
                let res = pairing.submit_direct(&url, &dname, &known_eps).await;
                let cu = c.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    let mut start_poller = false;
                    {
                        let mut st = cu.state.lock().unwrap();
                        match res {
                            Ok(rec) => {
                                st.server_url = rec.server_url.clone();
                                if let Some(ref sid) = rec.server_id {
                                    st.server_id = Some(sid.clone());
                                }
                                if let Some(ref sname) = rec.server_name {
                                    st.server_name = sname.clone();
                                }
                                st.endpoint_urls = merge_endpoints(
                                    &rec.server_url,
                                    &st.endpoint_urls,
                                    &rec.endpoint_urls,
                                );
                                st.pairing_request_id = rec.pairing_request_id.clone();
                                st.pairing_status = PairingUiStatus::WaitingForApproval;
                                st.pairing_error.clear();
                                st.pairing_needs_manual_capability = false;
                                start_poller = true;
                            }
                            Err(PairingError::UnsupportedServerPairingV3) => {
                                let msg = match st.locale {
                                    Locale::Ru => "Запущенный сервер не поддерживает прямое сопряжение Pairing v3 (обновите и перезапустите сервер или используйте QR-код).",
                                    Locale::En => "The running server does not support direct Pairing v3 (upgrade/restart the server or use QR pairing).",
                                }
                                .to_string();
                                st.pairing_status = PairingUiStatus::Failed(msg.clone());
                                st.pairing_error = msg;
                            }
                            Err(e) => {
                                st.pairing_status = PairingUiStatus::Failed(e.to_string());
                                st.pairing_error = e.to_string();
                            }
                        }
                    }
                    if let Some(ui) = cu.weak_app.upgrade() {
                        ui.set_pairing_busy(false);
                    }
                    cu.sync_pairing_ui();
                    if start_poller {
                        cu.start_pairing_poll_loop();
                    }
                });
            });
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_pairing_submit_qr(move |qr_json, device_name| {
            ctrl.stop_pairing_poll_loop();
            let qr = qr_json.to_string();
            let dname = device_name.to_string();
            {
                let mut st = ctrl.state.lock().unwrap();
                st.pairing_status = PairingUiStatus::Submitting;
                st.pairing_error.clear();
                st.pairing_needs_manual_capability = false;
            }
            if let Some(ui) = ctrl.weak_app.upgrade() {
                ui.set_pairing_busy(true);
            }
            ctrl.sync_pairing_ui();

            let c = ctrl.clone();
            ctrl.runtime.spawn(async move {
                let pairing = PairingController::new(c.store.clone());
                let res = pairing.submit_qr(&qr, &dname).await;
                let cu = c.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    let mut start_poller = false;
                    {
                        let mut st = cu.state.lock().unwrap();
                        match res {
                            Ok(rec) => {
                                st.server_url = rec.server_url.clone();
                                if let Some(ref sid) = rec.server_id {
                                    st.server_id = Some(sid.clone());
                                }
                                if let Some(ref sname) = rec.server_name {
                                    st.server_name = sname.clone();
                                }
                                st.endpoint_urls = merge_endpoints(
                                    &rec.server_url,
                                    &st.endpoint_urls,
                                    &rec.endpoint_urls,
                                );
                                st.pairing_request_id = rec.pairing_request_id.clone();
                                st.pairing_status = PairingUiStatus::WaitingForApproval;
                                st.pairing_error.clear();
                                st.pairing_needs_manual_capability = false;
                                start_poller = true;
                            }
                            Err(PairingError::UnsupportedServerPairingV3) => {
                                let msg = match st.locale {
                                    Locale::Ru => "Запущенный сервер не поддерживает прямое сопряжение Pairing v3 (обновите и перезапустите сервер или используйте QR-код).",
                                    Locale::En => "The running server does not support direct Pairing v3 (upgrade/restart the server or use QR pairing).",
                                }
                                .to_string();
                                st.pairing_status = PairingUiStatus::Failed(msg.clone());
                                st.pairing_error = msg;
                            }
                            Err(e) => {
                                st.pairing_status = PairingUiStatus::Failed(e.to_string());
                                st.pairing_error = e.to_string();
                            }
                        }
                    }
                    if let Some(ui) = cu.weak_app.upgrade() {
                        ui.set_pairing_busy(false);
                    }
                    cu.sync_pairing_ui();
                    if start_poller {
                        cu.start_pairing_poll_loop();
                    }
                });
            });
        });
    }

    {
        let ctrl_retry = ctrl.clone();
        let ctrl = ctrl.clone();
        let poll_with_cap = move |cap: String| {
            {
                let mut st = ctrl.state.lock().unwrap();
                st.pairing_status = PairingUiStatus::ReceivingCredentials;
                st.pairing_error.clear();
            }
            if let Some(ui) = ctrl.weak_app.upgrade() {
                ui.set_pairing_busy(true);
            }
            ctrl.sync_pairing_ui();

            let c = ctrl.clone();
            ctrl.runtime.spawn(async move {
                let pairing = PairingController::new(c.store.clone());
                let cap_opt = if cap.trim().is_empty() {
                    None
                } else {
                    Some(cap.trim())
                };
                let res = pairing.poll_and_complete(cap_opt).await;
                let cu = c.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    cu.apply_pairing_poll_result(res);
                });
            });
        };

        let p1 = poll_with_cap.clone();
        ui.on_pairing_poll_capability(move |cap| {
            p1(cap.to_string());
        });

        let p2 = poll_with_cap;
        ui.on_pairing_retry(move || {
            let cap = ctrl_retry
                .weak_app
                .upgrade()
                .map(|ui| ui.get_pairing_capability_hex().to_string())
                .unwrap_or_default();
            p2(cap);
        });
    }

    {
        let ctrl = ctrl.clone();
        ui.on_pairing_reset(move || {
            ctrl.stop_pairing_poll_loop();
            let _ = ctrl.store.clear_pending_pairing_blob();
            let mut st = ctrl.state.lock().unwrap();
            st.pairing_status = PairingUiStatus::Idle;
            st.pairing_request_id.clear();
            st.pairing_error.clear();
            st.pairing_needs_manual_capability = false;
            st.last_handled_qr = None;
            drop(st);
            if let Some(ui) = ctrl.weak_app.upgrade() {
                ui.set_pairing_qr_json(SharedString::new());
                ui.set_pairing_capability_hex(SharedString::new());
            }
            ctrl.sync_pairing_ui();
        });
    }

    {
        let ctrl = ctrl.clone();
        bridge::set_qr_event_callback(Box::new(move |event| {
            let c_inner = ctrl.clone();
            let _ = slint::invoke_from_event_loop(move || {
                c_inner.handle_qr_event_on_ui(event);
            });
        }));
    }

    {
        let ctrl = ctrl.clone();
        bridge::set_image_pick_callback(Box::new(move |event| {
            let c_inner = ctrl.clone();
            let _ = slint::invoke_from_event_loop(move || {
                c_inner.handle_image_pick_event_on_ui(event);
            });
        }));
    }

    {
        let ctrl = ctrl.clone();
        bridge::set_audio_event_callback(Box::new(move |event, pos_ms| {
            ctrl.handle_platform_playback_event(&event, pos_ms);
        }));
    }

    #[cfg(not(feature = "lite"))]
    {
        let ctrl_ts = ctrl.clone();
        bridge::set_tailscale_status_callback(Box::new(move |status| {
            let (vpn_turned_on, should_reconnect, url_cur, sid_cur, eps_cur, tok_cur) = {
                let mut st = ctrl_ts.state.lock().unwrap();
                let prev_active = st.tailscale_status.vpn_active;
                st.tailscale_status = status.clone();
                let turned_on = status.vpn_active && !prev_active;
                let has_token = !st.bearer_token.trim().is_empty();
                let disconnected_or_err = matches!(
                    st.connection_state,
                    ConnectionState::Offline | ConnectionState::ConnectionFailed(_)
                );
                let reconnect =
                    has_token && (turned_on || (status.vpn_active && disconnected_or_err));
                (
                    turned_on,
                    reconnect,
                    st.server_url.clone(),
                    st.server_id.clone(),
                    st.endpoint_urls.clone(),
                    st.bearer_token.clone(),
                )
            };
            let c_ui = ctrl_ts.clone();
            let _ = slint::invoke_from_event_loop(move || {
                c_ui.sync_tailscale_ui();
            });
            if should_reconnect && !url_cur.is_empty() && !tok_cur.trim().is_empty() {
                let c_bg = ctrl_ts.clone();
                ctrl_ts.runtime.spawn(async move {
                    let http = reqwest::Client::builder()
                        .connect_timeout(Duration::from_secs(5))
                        .timeout(Duration::from_secs(6))
                        .build()
                        .unwrap_or_default();
                    if let Ok((resolved_url, health, merged_eps)) =
                        resolve_server_endpoint_for_network(
                            &http,
                            sid_cur.as_deref(),
                            &url_cur,
                            &eps_cur,
                            vpn_turned_on,
                            !vpn_turned_on,
                            DISCOVERY_DEFAULT_PORT,
                        )
                        .await
                    {
                        let mut final_eps = merged_eps;
                        if let Ok(net_info) = ApiClient::new(&resolved_url, &tok_cur)
                            .network_endpoints()
                            .await
                        {
                            let remote_urls: Vec<String> =
                                net_info.endpoints.into_iter().map(|e| e.url).collect();
                            if !remote_urls.is_empty() {
                                final_eps =
                                    merge_endpoints(&resolved_url, &final_eps, &remote_urls);
                            }
                        }
                        let new_sid = (!health.server_id.trim().is_empty())
                            .then(|| health.server_id.clone())
                            .or(sid_cur);
                        if let Ok(Some(mut creds)) = c_bg.store.load_credentials() {
                            creds.server_url = resolved_url.clone();
                            creds.server_id = new_sid.clone();
                            creds.endpoint_urls = final_eps.clone();
                            let _ = c_bg.store.save_credentials(&creds);
                        }
                        {
                            let mut st = c_bg.state.lock().unwrap();
                            st.server_url = resolved_url.clone();
                            st.server_id = new_sid.clone();
                            st.endpoint_urls = final_eps.clone();
                            st.prefs.server_url = Some(resolved_url);
                            st.prefs.server_id = new_sid;
                            st.prefs.endpoint_urls = final_eps;
                            let _ = save_preferences(Some(c_bg.prefs_path.as_path()), &st.prefs);
                        }
                        let c_done = c_bg.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            c_done.sync_connection_and_settings_ui();
                            c_done.refresh_all_async();
                            c_done.start_ws_sync();
                        });
                    }
                });
            }
        }));

        let ctrl_net = ctrl.clone();
        bridge::set_network_changed_callback(Box::new(move |kind| {
            // Always drop stale keep-alive sockets across any network/VPN/route transition.
            crate::stream_cache::reset_global_http_client();
            ctrl_net.downloads.reset_http_client();

            let (kind_changed, auto_net, url_cur, sid_cur, eps_cur, tok_cur, has_active_stream) = {
                let mut st = ctrl_net.state.lock().unwrap();
                let prev_kind = st.active_network_kind.clone();
                let changed = prev_kind != kind;
                st.active_network_kind = kind.clone();
                // Only reset manual session override on real online transport switches (never on brief offline flaps).
                if changed && kind != "offline" && prev_kind != "offline" {
                    st.session_stream_override = None;
                }
                let active_stream = st.playback.current_track().is_some()
                    && !matches!(
                        st.playback.status,
                        PlaybackStatus::Stopped | PlaybackStatus::Error(_)
                    );
                (
                    changed,
                    st.prefs.stream_auto_network.unwrap_or(true),
                    st.server_url.clone(),
                    st.server_id.clone(),
                    st.endpoint_urls.clone(),
                    st.bearer_token.clone(),
                    active_stream,
                )
            };

            // Step 2B download-manager network policy hook:
            // Immediately pause active downloads when switching to cellular/offline under Wi-Fi-only.
            let allow_mobile_dl = ctrl_net
                .state
                .lock()
                .unwrap()
                .prefs
                .download_over_mobile_data
                .unwrap_or(false);
            let is_unmetered = is_network_unmetered_for_downloads(&kind);
            if kind == "offline" || !network_allows_download(is_unmetered, allow_mobile_dl) {
                let on_change = ctrl_net.download_change_notifier();
                ctrl_net.downloads.on_network_or_policy_changed(
                    false,
                    false,
                    true,
                    ctrl_net.runtime.handle(),
                    url_cur.clone(),
                    tok_cur.clone(),
                    on_change,
                );
            }

            if kind == "offline" {
                let c_ui = ctrl_net.clone();
                let _ = slint::invoke_from_event_loop(move || c_ui.sync_downloads_ui());
                return;
            }

            let c_bg = ctrl_net.clone();
            let kind_bg = kind.clone();
            ctrl_net.runtime.spawn(async move {
                let mut url_roamed = false;
                let mut effective_url = url_cur.clone();

                if !url_cur.is_empty() && !tok_cur.is_empty() {
                    let http = reqwest::Client::builder()
                        .connect_timeout(Duration::from_secs(5))
                        .timeout(Duration::from_secs(6))
                        .build()
                        .unwrap_or_default();
                    let prefer_ts_or_wan = kind_bg == "cellular" || kind_bg == "mobile";
                    if let Ok((resolved_url, health, merged_eps)) =
                        resolve_server_endpoint_for_network(
                            &http,
                            sid_cur.as_deref(),
                            &url_cur,
                            &eps_cur,
                            prefer_ts_or_wan,
                            !prefer_ts_or_wan,
                            DISCOVERY_DEFAULT_PORT,
                        )
                        .await
                    {
                        url_roamed = resolved_url.trim().trim_end_matches('/')
                            != url_cur.trim().trim_end_matches('/');
                        effective_url = resolved_url.clone();
                        let new_sid = (!health.server_id.trim().is_empty())
                            .then(|| health.server_id.clone())
                            .or(sid_cur);
                        if url_roamed {
                            if let Ok(Some(mut creds)) = c_bg.store.load_credentials() {
                                creds.server_url = resolved_url.clone();
                                creds.server_id = new_sid.clone();
                                creds.endpoint_urls = merged_eps.clone();
                                let _ = c_bg.store.save_credentials(&creds);
                            }
                        }
                        {
                            let mut st = c_bg.state.lock().unwrap();
                            st.server_url = resolved_url.clone();
                            st.server_id = new_sid.clone();
                            st.endpoint_urls = merged_eps.clone();
                            st.prefs.server_url = Some(resolved_url);
                            st.prefs.server_id = new_sid;
                            st.prefs.endpoint_urls = merged_eps;
                        }
                    }

                    // Refresh capabilities on the active route (400/404 degrades gracefully to original-only).
                    if let Ok(caps) = c_bg
                        .downloads
                        .fetch_capabilities(&effective_url, &tok_cur)
                        .await
                    {
                        c_bg.state.lock().unwrap().download_capabilities = caps;
                    }

                    // Restart WebSocket sync on the new route/interface.
                    c_bg.start_ws_sync();
                }

                // Auto-resume paused/queued downloads on unmetered Wi-Fi/ethernet (or cellular when permitted)
                // using the newly resolved server endpoint.
                let (cur_unmetered, cur_allow_mobile, cur_tok) = {
                    let st = c_bg.state.lock().unwrap();
                    (
                        is_network_unmetered_for_downloads(&st.active_network_kind),
                        st.prefs.download_over_mobile_data.unwrap_or(false),
                        st.bearer_token.clone(),
                    )
                };
                if network_allows_download(cur_unmetered, cur_allow_mobile)
                    && !effective_url.is_empty()
                    && !cur_tok.is_empty()
                {
                    let on_change = c_bg.download_change_notifier();
                    c_bg.downloads.on_network_or_policy_changed(
                        cur_unmetered,
                        cur_allow_mobile,
                        false,
                        c_bg.runtime.handle(),
                        effective_url.clone(),
                        cur_tok,
                        on_change,
                    );
                }

                if has_active_stream && (url_roamed || (kind_changed && auto_net)) {
                    c_bg.switch_active_stream_quality(None);
                }

                let c_ui = c_bg.clone_handle();
                let _ = slint::invoke_from_event_loop(move || {
                    c_ui.sync_connection_and_settings_ui();
                    c_ui.sync_downloads_ui();
                });
            });
        }));

        let ctrl_info = ctrl.clone();
        bridge::set_stream_info_callback(Box::new(move |(_tid, quality, format)| {
            {
                let mut st = ctrl_info.state.lock().unwrap();
                st.active_stream_quality = quality;
                st.active_stream_format = format;
                st.stream_quality_error.clear();
            }
            let c_ui = ctrl_info.clone();
            let _ = slint::invoke_from_event_loop(move || c_ui.sync_downloads_ui());
        }));
    }
}

#[cfg(not(feature = "lite"))]
fn format_quality_switch_error(code: i64, detail: &str) -> String {
    let clean_detail = detail.trim();
    match code {
        -501 => {
            "Selected streaming quality is unavailable on this server; continuing current stream."
                .to_string()
        }
        -401 => "Stream authentication failed (401); continuing current stream.".to_string(),
        -404 => "Track stream not found (404); continuing current stream.".to_string(),
        -408 => {
            "Quality switch timed out on current network; continuing current stream.".to_string()
        }
        -500 => "Server error preparing stream quality; continuing current stream.".to_string(),
        -2 => {
            if clean_detail.is_empty() {
                "Network error switching quality; continuing current stream.".to_string()
            } else {
                format!(
                    "Network error switching quality ({clean_detail}); continuing current stream."
                )
            }
        }
        _ => {
            if clean_detail.is_empty() {
                "Could not switch streaming quality; continuing current stream.".to_string()
            } else {
                format!("Could not switch streaming quality ({clean_detail}); continuing current stream.")
            }
        }
    }
}

/// Resolves the effective streaming quality for `RuntimeState` without silently substituting
/// an unsupported server profile.
#[cfg(not(feature = "lite"))]
pub fn effective_stream_quality_for(st: &RuntimeState) -> String {
    let raw = if let Some(ref ov) = st.session_stream_override {
        ov.clone()
    } else {
        let auto_net = st.prefs.stream_auto_network.unwrap_or(true);
        let q_global = st
            .prefs
            .stream_quality_global
            .as_deref()
            .unwrap_or("original");
        let q_wifi = st
            .prefs
            .stream_quality_wifi
            .as_deref()
            .unwrap_or("original");
        let q_mobile = st
            .prefs
            .stream_quality_mobile
            .as_deref()
            .unwrap_or("original");
        crate::playback::network_effective_quality(
            auto_net,
            &st.active_network_kind,
            q_global,
            q_wifi,
            q_mobile,
        )
    };
    if st
        .download_capabilities
        .profiles
        .iter()
        .any(|p| p.id == raw)
    {
        raw
    } else {
        "original".to_string()
    }
}

/// Action decided when processing a QR scan or `harmonia://pair` deep-link event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QrEventAction {
    SubmitPayload {
        raw: String,
        open_pairing_sheet: bool,
    },
    DuplicateIgnored,
    ScannerCancelled,
    ScannerFailed(String),
}

/// Apply a QR scanner or deep-link event to `RuntimeState` with deduplication and clean status reset.
pub fn apply_qr_event(st: &mut RuntimeState, event: bridge::QrEvent) -> QrEventAction {
    match event {
        bridge::QrEvent::Scanned {
            raw,
            from_deep_link,
        } => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                let msg = "Empty QR pairing payload".to_string();
                st.pairing_status = PairingUiStatus::Failed(msg.clone());
                st.pairing_error = msg.clone();
                return QrEventAction::ScannerFailed(msg);
            }
            let active_or_done = matches!(
                st.pairing_status,
                PairingUiStatus::Submitting
                    | PairingUiStatus::WaitingForApproval
                    | PairingUiStatus::RequestApproved
                    | PairingUiStatus::ReceivingCredentials
                    | PairingUiStatus::Connected
            );
            if st.last_handled_qr.as_deref() == Some(trimmed) && (from_deep_link || active_or_done)
            {
                return QrEventAction::DuplicateIgnored;
            }
            st.last_handled_qr = Some(trimmed.to_string());
            st.pairing_status = PairingUiStatus::Submitting;
            st.pairing_error.clear();
            QrEventAction::SubmitPayload {
                raw: trimmed.to_string(),
                open_pairing_sheet: from_deep_link,
            }
        }
        bridge::QrEvent::Cancelled => {
            if matches!(st.pairing_status, PairingUiStatus::Scanning) {
                st.pairing_status = PairingUiStatus::Idle;
                st.pairing_error.clear();
            }
            QrEventAction::ScannerCancelled
        }
        bridge::QrEvent::Error(raw_msg) => {
            let msg = if raw_msg.trim().is_empty() {
                "QR scanner error".to_string()
            } else {
                raw_msg.trim().to_string()
            };
            if matches!(
                st.pairing_status,
                PairingUiStatus::Scanning | PairingUiStatus::Idle
            ) {
                st.pairing_status = PairingUiStatus::Failed(msg.clone());
                st.pairing_error = msg.clone();
            }
            QrEventAction::ScannerFailed(msg)
        }
    }
}

impl AppController {
    fn handle_qr_event_on_ui(&self, event: bridge::QrEvent) {
        let action = {
            let mut st = self.state.lock().unwrap();
            apply_qr_event(&mut st, event)
        };
        match action {
            QrEventAction::SubmitPayload {
                raw,
                open_pairing_sheet,
            } => {
                self.sync_pairing_ui();
                if let Some(ui) = self.weak_app.upgrade() {
                    if open_pairing_sheet {
                        ui.set_pairing_open(true);
                    }
                    ui.set_pairing_qr_json(SharedString::from(raw.as_str()));
                    let dname = ui.get_pairing_device_name().to_string();
                    ui.invoke_pairing_submit_qr(
                        SharedString::from(raw.as_str()),
                        SharedString::from(dname),
                    );
                }
            }
            QrEventAction::DuplicateIgnored => {}
            QrEventAction::ScannerCancelled | QrEventAction::ScannerFailed(_) => {
                self.sync_pairing_ui();
            }
        }
    }
}

const MAX_LIST_ARTWORK_DIM: u32 = MAX_THUMBNAIL_DIM;

fn load_or_migrate_cached_thumbnail(cache: &LocalCache, album_id: &str) -> Option<DecodedArtwork> {
    if let Some((width, height, rgba)) = cache.read_thumbnail(album_id) {
        return Some(DecodedArtwork {
            width,
            height,
            rgba: Arc::new(rgba),
        });
    }
    let bytes = cache.read_artwork(album_id)?;
    let img = decode_artwork(&bytes)?;
    let _ = cache.write_thumbnail(album_id, img.width, img.height, &img.rgba);
    Some(img)
}

fn decode_and_cache_thumbnail(
    cache: &LocalCache,
    album_id: &str,
    bytes: &[u8],
) -> Option<DecodedArtwork> {
    let img = decode_artwork(bytes)?;
    let _ = cache.write_thumbnail(album_id, img.width, img.height, &img.rgba);
    Some(img)
}

thread_local! {
    static ANDROID_ART_CACHE: std::cell::RefCell<HashMap<String, (u64, Image)>> =
        std::cell::RefCell::new(HashMap::new());
}

fn sync_slint_artwork_cache_map(
    artwork_pixels: &HashMap<String, DecodedArtwork>,
    artwork_versions: &HashMap<String, u64>,
) -> HashMap<String, Image> {
    let mut map = HashMap::with_capacity(artwork_pixels.len());
    ANDROID_ART_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        cache.retain(|id, (v, _)| {
            artwork_pixels.contains_key(id) && artwork_versions.get(id).copied().unwrap_or(0) == *v
        });
        for (id, art) in artwork_pixels {
            let ver = artwork_versions.get(id).copied().unwrap_or(0);
            if let Some((cached_ver, img)) = cache.get(id) {
                if *cached_ver == ver {
                    map.insert(id.clone(), img.clone());
                    continue;
                }
            }
            let img = artwork_to_slint_image(art);
            cache.insert(id.clone(), (ver, img.clone()));
            map.insert(id.clone(), img);
        }
    });
    map
}

fn sync_slint_artwork_cache_subset(
    items: &[(String, u64, DecodedArtwork)],
) -> HashMap<String, Image> {
    let mut map = HashMap::with_capacity(items.len());
    ANDROID_ART_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        for (id, ver, art) in items {
            if let Some((cached_ver, img)) = cache.get(id) {
                if *cached_ver == *ver {
                    map.insert(id.clone(), img.clone());
                    continue;
                }
            }
            let img = artwork_to_slint_image(art);
            cache.insert(id.clone(), (*ver, img.clone()));
            map.insert(id.clone(), img);
        }
    });
    map
}

fn update_or_set_vec_model<T: Clone + 'static>(
    current: ModelRc<T>,
    items: Vec<T>,
    setter: impl FnOnce(ModelRc<T>),
) {
    if let Some(vec_model) = current.as_any().downcast_ref::<VecModel<T>>() {
        vec_model.set_vec(items);
    } else {
        setter(ModelRc::new(VecModel::from(items)));
    }
}

#[cfg(not(feature = "lite"))]
fn sync_track_model_downloads(
    model: &ModelRc<TrackItem>,
    records: &HashMap<String, DownloadRecord>,
) {
    let count = model.row_count();
    for idx in 0..count {
        let Some(mut item) = model.row_data(idx) else {
            continue;
        };
        let (new_state, new_prog, new_qual) = if let Some(rec) = records.get(item.id.as_str()) {
            (rec.state.as_str(), rec.progress(), rec.quality_id.as_str())
        } else {
            ("", 0.0, "")
        };
        if item.download_state.as_str() != new_state
            || (item.download_progress - new_prog).abs() > 0.005
            || item.download_quality.as_str() != new_qual
        {
            item.download_state = SharedString::from(new_state);
            item.download_progress = new_prog;
            item.download_quality = SharedString::from(new_qual);
            model.set_row_data(idx, item);
        }
    }
}

#[cfg(not(feature = "lite"))]
fn sync_playlist_track_model_downloads(
    model: &ModelRc<PlaylistTrackItem>,
    records: &HashMap<String, DownloadRecord>,
) {
    let count = model.row_count();
    for idx in 0..count {
        let Some(mut item) = model.row_data(idx) else {
            continue;
        };
        let (new_state, new_prog) = if let Some(rec) = records.get(item.track_id.as_str()) {
            (rec.state.as_str(), rec.progress())
        } else {
            ("", 0.0)
        };
        if item.download_state.as_str() != new_state
            || (item.download_progress - new_prog).abs() > 0.005
        {
            item.download_state = SharedString::from(new_state);
            item.download_progress = new_prog;
            model.set_row_data(idx, item);
        }
    }
}

#[cfg(not(feature = "lite"))]
fn format_batch_progress_ui(locale: Locale, prog: &BatchProgressSummary) -> (bool, String) {
    if prog.total == 0 {
        return (false, String::new());
    }
    let is_active = prog.active > 0 || prog.queued > 0;
    let pct = (prog.progress * 100.0).round() as u32;
    if is_active {
        let text = if prog.paused_for_wifi > 0 && prog.active == 0 {
            match locale {
                Locale::Ru => format!(
                    "Ожидание Wi-Fi · {}/{} ({pct}%)",
                    prog.completed, prog.total
                ),
                Locale::En => format!(
                    "Waiting for Wi-Fi · {}/{} ({pct}%)",
                    prog.completed, prog.total
                ),
            }
        } else {
            match locale {
                Locale::Ru => format!("Загрузка: {}/{} ({pct}%)", prog.completed, prog.total),
                Locale::En => format!("Downloading: {}/{} ({pct}%)", prog.completed, prog.total),
            }
        };
        (true, text)
    } else if prog.completed == prog.total {
        let text = match locale {
            Locale::Ru => format!("Скачано офлайн: {}/{}", prog.completed, prog.total),
            Locale::En => format!("Downloaded offline: {}/{}", prog.completed, prog.total),
        };
        (false, text)
    } else if prog.completed > 0 || prog.failed > 0 {
        let text = match locale {
            Locale::Ru => format!(
                "Скачано: {}/{}{}",
                prog.completed,
                prog.total,
                if prog.failed > 0 {
                    format!(" · ошибок: {}", prog.failed)
                } else {
                    String::new()
                }
            ),
            Locale::En => format!(
                "Downloaded: {}/{}{}",
                prog.completed,
                prog.total,
                if prog.failed > 0 {
                    format!(" · {} failed", prog.failed)
                } else {
                    String::new()
                }
            ),
        };
        (false, text)
    } else {
        (false, String::new())
    }
}

fn patch_track_model_artwork(
    model: ModelRc<TrackItem>,
    updated_imgs: &HashMap<String, Image>,
) -> usize {
    let Some(vec_model) = model.as_any().downcast_ref::<VecModel<TrackItem>>() else {
        return 0;
    };
    let mut patched = 0usize;
    for idx in 0..vec_model.row_count() {
        if let Some(mut row) = vec_model.row_data(idx) {
            if let Some(img) = updated_imgs.get(row.album_id.as_str()) {
                row.artwork = img.clone();
                row.has_artwork = true;
                vec_model.set_row_data(idx, row);
                patched += 1;
            }
        }
    }
    patched
}

fn patch_album_model_artwork(
    model: ModelRc<AlbumItem>,
    updated_imgs: &HashMap<String, Image>,
) -> usize {
    let Some(vec_model) = model.as_any().downcast_ref::<VecModel<AlbumItem>>() else {
        return 0;
    };
    let mut patched = 0usize;
    for idx in 0..vec_model.row_count() {
        if let Some(mut row) = vec_model.row_data(idx) {
            if let Some(img) = updated_imgs.get(row.id.as_str()) {
                row.artwork = img.clone();
                row.has_artwork = true;
                vec_model.set_row_data(idx, row);
                patched += 1;
            }
        }
    }
    patched
}

fn patch_artist_model_artwork(
    model: ModelRc<ArtistItem>,
    updated_imgs: &HashMap<String, Image>,
) -> usize {
    let Some(vec_model) = model.as_any().downcast_ref::<VecModel<ArtistItem>>() else {
        return 0;
    };
    let mut patched = 0usize;
    for idx in 0..vec_model.row_count() {
        if let Some(mut row) = vec_model.row_data(idx) {
            if let Some(img) = updated_imgs.get(row.id.as_str()) {
                row.artwork = img.clone();
                row.has_artwork = true;
                vec_model.set_row_data(idx, row);
                patched += 1;
            }
        }
    }
    patched
}

fn clear_track_model_artwork(model: ModelRc<TrackItem>) {
    let Some(vec_model) = model.as_any().downcast_ref::<VecModel<TrackItem>>() else {
        return;
    };
    for idx in 0..vec_model.row_count() {
        if let Some(mut row) = vec_model.row_data(idx) {
            if row.has_artwork {
                row.artwork = Image::default();
                row.has_artwork = false;
                vec_model.set_row_data(idx, row);
            }
        }
    }
}

fn clear_album_model_artwork(model: ModelRc<AlbumItem>) {
    let Some(vec_model) = model.as_any().downcast_ref::<VecModel<AlbumItem>>() else {
        return;
    };
    for idx in 0..vec_model.row_count() {
        if let Some(mut row) = vec_model.row_data(idx) {
            if row.has_artwork {
                row.artwork = Image::default();
                row.has_artwork = false;
                vec_model.set_row_data(idx, row);
            }
        }
    }
}

fn clear_artist_model_artwork(model: ModelRc<ArtistItem>) {
    let Some(vec_model) = model.as_any().downcast_ref::<VecModel<ArtistItem>>() else {
        return;
    };
    for idx in 0..vec_model.row_count() {
        if let Some(mut row) = vec_model.row_data(idx) {
            if row.has_artwork {
                row.artwork = Image::default();
                row.has_artwork = false;
                vec_model.set_row_data(idx, row);
            }
        }
    }
}

pub fn sort_albums_refs<'a>(albums: &'a [Album], sort_mode: i32) -> Vec<&'a Album> {
    let mut refs: Vec<&'a Album> = albums.iter().collect();
    match sort_mode {
        1 => {
            let mut keyed: Vec<(String, uuid::Uuid, &'a Album)> = refs
                .into_iter()
                .map(|a| (a.title.to_lowercase(), a.id, a))
                .collect();
            keyed.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
            return keyed.into_iter().map(|(_, _, a)| a).collect();
        }
        2 => refs.sort_by(|a, b| {
            b.year
                .unwrap_or(0)
                .cmp(&a.year.unwrap_or(0))
                .then(a.id.cmp(&b.id))
        }),
        3 => refs.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(a.id.cmp(&b.id))),
        _ => {}
    }
    refs
}

pub fn sort_tracks_refs<'a>(tracks: &'a [Track], sort_mode: i32) -> Vec<&'a Track> {
    let refs: Vec<&'a Track> = tracks.iter().collect();
    if sort_mode == 1 {
        let mut keyed: Vec<(String, i32, i32, uuid::Uuid, &'a Track)> = refs
            .into_iter()
            .map(|t| {
                (
                    t.title.to_lowercase(),
                    t.disc_number,
                    t.track_number,
                    t.id,
                    t,
                )
            })
            .collect();
        keyed.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then(a.1.cmp(&b.1))
                .then(a.2.cmp(&b.2))
                .then(a.3.cmp(&b.3))
        });
        return keyed.into_iter().map(|(_, _, _, _, t)| t).collect();
    }
    refs
}

fn format_server_identity(st: &RuntimeState) -> String {
    if !st.server_name.trim().is_empty() {
        if let Some(ref sid) = st.server_id {
            let short: String = sid.chars().take(8).collect();
            format!("{} ({}...)", st.server_name, short)
        } else {
            st.server_name.clone()
        }
    } else {
        st.server_id.clone().unwrap_or_default()
    }
}

fn format_catalog_summary(
    locale: Locale,
    albums: &[Album],
    tracks: &[Track],
    artists: &[Artist],
) -> String {
    if albums.is_empty() && tracks.is_empty() && artists.is_empty() {
        String::new()
    } else {
        format_library_summary(
            locale,
            LibraryCounts {
                albums: albums.len(),
                tracks: tracks.len(),
                artists: artists.len(),
            },
        )
    }
}

fn apply_connection_and_settings_props(
    ui: &HarmoniaMobileApp,
    locale: Locale,
    conn_state: &ConnectionState,
    offline_cached: bool,
    server_url: &str,
    server_identity: &str,
    has_token: bool,
    cache_kb: u64,
    stream_err: &str,
) {
    let is_connected = matches!(conn_state, ConnectionState::Connected);
    let is_auth_or_conn_err = matches!(
        conn_state,
        ConnectionState::AuthError(_) | ConnectionState::ConnectionFailed(_)
    );
    let status_label = format_connection_status(locale, conn_state);

    ui.set_connected(is_connected);
    ui.set_has_auth_error(is_auth_or_conn_err);
    ui.set_offline_cached(offline_cached);
    ui.set_connection_badge(SharedString::from(status_label.as_str()));
    ui.set_server_url(SharedString::from(server_url));
    ui.set_settings_server_identity(SharedString::from(server_identity));
    ui.set_settings_status_text(SharedString::from(status_label.as_str()));
    ui.set_settings_has_token(has_token);
    ui.set_cache_summary(SharedString::from(format!("{} KiB", cache_kb).as_str()));
    ui.set_stream_error(SharedString::from(stream_err));
}

fn apply_pairing_props(
    ui: &HarmoniaMobileApp,
    locale: Locale,
    pairing_status: &PairingUiStatus,
    pairing_req_id: &str,
    pairing_err: &str,
    pairing_manual_cap: bool,
) {
    let pairing_text = format_pairing_status(locale, pairing_status);
    ui.set_pairing_status_text(SharedString::from(pairing_text.as_str()));
    ui.set_pairing_request_id(SharedString::from(pairing_req_id));
    ui.set_pairing_error_text(SharedString::from(pairing_err));
    ui.set_pairing_has_pending(!pairing_req_id.is_empty());
    ui.set_pairing_needs_manual_capability(pairing_manual_cap);
}

fn build_device_items(
    locale: Locale,
    device_id: Option<&str>,
    devices: &[Device],
) -> (Vec<DeviceItem>, String) {
    let devs: Vec<DeviceItem> = devices
        .iter()
        .map(|d| DeviceItem {
            id: SharedString::from(d.id.as_str()),
            name: SharedString::from(d.name.as_str()),
            device_type: SharedString::from(d.device_type.as_str()),
            last_seen: SharedString::from(d.last_seen_at.as_deref().unwrap_or(&d.created_at)),
            is_revoked: d.revoked_at.is_some(),
            is_current: device_id == Some(d.id.as_str()),
        })
        .collect();
    let devs_sub = if devs.is_empty() {
        String::new()
    } else {
        format_devices(locale, devs.len())
    };
    (devs, devs_sub)
}

fn build_home_models(
    locale: Locale,
    lookup: &CatalogLookup<'_>,
    recent_ids: &[String],
    tracks: &[Track],
    albums: &[Album],
    artists: &[Artist],
    art_imgs: &HashMap<String, Image>,
) -> (
    Vec<TrackItem>,
    Vec<TrackItem>,
    Vec<AlbumItem>,
    Vec<ArtistItem>,
) {
    let recent_t: Vec<TrackItem> = recent_ids
        .iter()
        .filter_map(|rid| lookup.track_by_id(rid))
        .take(4)
        .map(|t| lookup.track_to_item(locale, t, art_imgs))
        .collect();

    let mut added_refs: Vec<&Track> = tracks.iter().collect();
    added_refs.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    let added_t: Vec<TrackItem> = added_refs
        .into_iter()
        .take(6)
        .map(|t| lookup.track_to_item(locale, t, art_imgs))
        .collect();

    let mut recent_alb_refs: Vec<&Album> = albums.iter().collect();
    recent_alb_refs.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    let recent_alb: Vec<AlbumItem> = recent_alb_refs
        .into_iter()
        .take(4)
        .map(|a| lookup.album_to_item(locale, a, art_imgs))
        .collect();

    let mut artist_refs: Vec<(String, &Artist)> =
        artists.iter().map(|a| (a.name.to_lowercase(), a)).collect();
    artist_refs.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.id.cmp(&b.1.id)));
    let home_art: Vec<ArtistItem> = artist_refs
        .into_iter()
        .take(6)
        .map(|(_, a)| lookup.artist_to_item(locale, a, art_imgs))
        .collect();

    (recent_t, added_t, recent_alb, home_art)
}

fn build_library_models(
    locale: Locale,
    sort_mode: i32,
    lookup: &CatalogLookup<'_>,
    albums: &[Album],
    artists: &[Artist],
    tracks: &[Track],
    art_imgs: &HashMap<String, Image>,
) -> (Vec<AlbumItem>, Vec<ArtistItem>, Vec<TrackItem>) {
    let lib_alb: Vec<AlbumItem> = sort_albums_refs(albums, sort_mode)
        .into_iter()
        .map(|a| lookup.album_to_item(locale, a, art_imgs))
        .collect();

    let mut artist_refs: Vec<(String, &Artist)> =
        artists.iter().map(|a| (a.name.to_lowercase(), a)).collect();
    artist_refs.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.id.cmp(&b.1.id)));
    let lib_art: Vec<ArtistItem> = artist_refs
        .into_iter()
        .map(|(_, a)| lookup.artist_to_item(locale, a, art_imgs))
        .collect();

    let lib_tr: Vec<TrackItem> = sort_tracks_refs(tracks, sort_mode)
        .into_iter()
        .map(|t| lookup.track_to_item(locale, t, art_imgs))
        .collect();

    (lib_alb, lib_art, lib_tr)
}

fn build_album_detail_models(
    locale: Locale,
    lookup: &CatalogLookup<'_>,
    sel_album_id: &str,
    tracks: &[Track],
    art_imgs: &HashMap<String, Image>,
) -> (AlbumItem, Vec<TrackItem>) {
    let sel_alb_uuid = uuid::Uuid::parse_str(sel_album_id).ok();
    let sel_alb_item = sel_alb_uuid
        .and_then(|id| lookup.album_by_uuid(&id))
        .map(|a| lookup.album_to_item(locale, a, art_imgs))
        .unwrap_or_default();
    let mut alb_tr_list: Vec<&Track> = sel_alb_uuid
        .map(|aid| tracks.iter().filter(|t| t.album_id == aid).collect())
        .unwrap_or_default();
    alb_tr_list.sort_by_key(|t| (t.disc_number, t.track_number));
    let alb_tr: Vec<TrackItem> = alb_tr_list
        .into_iter()
        .map(|t| lookup.track_to_item(locale, t, art_imgs))
        .collect();
    (sel_alb_item, alb_tr)
}

fn track_credits_include_artist(track: &Track, artist_id: uuid::Uuid) -> bool {
    track.artist_credits.iter().any(|c| c.id == artist_id) || track.artist_ids.contains(&artist_id)
}

fn collect_artist_additional_tracks<'a>(
    artist_id: uuid::Uuid,
    owned_album_ids: &HashSet<uuid::Uuid>,
    tracks: &'a [Track],
) -> Vec<&'a Track> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for tr in tracks {
        if !owned_album_ids.contains(&tr.album_id)
            && track_credits_include_artist(tr, artist_id)
            && seen.insert(tr.id)
        {
            out.push(tr);
        }
    }
    out.sort_by(|a, b| {
        a.album_id
            .cmp(&b.album_id)
            .then_with(|| a.disc_number.cmp(&b.disc_number))
            .then_with(|| a.track_number.cmp(&b.track_number))
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
    out
}

fn build_artist_detail_models(
    locale: Locale,
    lookup: &CatalogLookup<'_>,
    sel_artist_id: &str,
    artists: &[Artist],
    tracks: &[Track],
    art_imgs: &HashMap<String, Image>,
) -> (ArtistItem, Vec<AlbumItem>, Vec<TrackItem>) {
    let sel_art_uuid = uuid::Uuid::parse_str(sel_artist_id).ok();
    let sel_art_item = sel_art_uuid
        .and_then(|id| artists.iter().find(|a| a.id == id))
        .map(|a| lookup.artist_to_item(locale, a, art_imgs))
        .unwrap_or_default();
    let art_alb_refs: &[&Album] = sel_art_uuid
        .map(|id| lookup.albums_for_artist(&id))
        .unwrap_or(&[]);
    let art_alb: Vec<AlbumItem> = art_alb_refs
        .iter()
        .map(|a| lookup.album_to_item(locale, a, art_imgs))
        .collect();
    let art_alb_ids: HashSet<uuid::Uuid> = art_alb_refs.iter().map(|a| a.id).collect();
    let art_tr: Vec<TrackItem> = sel_art_uuid
        .map(|aid| {
            collect_artist_additional_tracks(aid, &art_alb_ids, tracks)
                .into_iter()
                .map(|t| lookup.track_to_item(locale, t, art_imgs))
                .collect()
        })
        .unwrap_or_default();
    (sel_art_item, art_alb, art_tr)
}

type PlaybackUiSnapshot = (
    Option<PlayableTrack>,
    Option<Image>,
    bool,
    f32,
    i32,
    String,
    String,
    bool,
    String,
);

fn extract_current_track_credits(
    st: &RuntimeState,
    cur: Option<&PlayableTrack>,
) -> Vec<(String, String)> {
    let Some(cur_tr) = cur else {
        return Vec::new();
    };
    if let Some(full_tr) = st.tracks.iter().find(|t| t.id.to_string() == cur_tr.id) {
        let credits = st.track_credits_for_track(full_tr);
        if !credits.is_empty() {
            return credits;
        }
    }
    if !cur_tr.artist_id.trim().is_empty() && !cur_tr.artist.trim().is_empty() {
        return vec![(cur_tr.artist_id.clone(), cur_tr.artist.clone())];
    }
    Vec::new()
}

fn extract_playback_snapshot_no_art(
    st: &RuntimeState,
) -> (PlaybackUiSnapshot, Vec<(String, String)>, Vec<QueueItem>) {
    let cur_track = st.playback.current_track().cloned();
    let cur_credits = extract_current_track_credits(st, cur_track.as_ref());
    let playing = st.playback.status == PlaybackStatus::Playing;
    let dur_ms_raw = st.playback.duration_ms.max(0);
    let dur_ms = dur_ms_raw.max(1);
    let prog = (st.playback.position_ms.max(0) as f32 / dur_ms as f32).clamp(0.0, 1.0);
    let q_items: Vec<QueueItem> = st
        .playback
        .queue
        .iter()
        .enumerate()
        .map(|(idx, tr)| QueueItem {
            index: idx as i32,
            track_id: SharedString::from(tr.id.as_str()),
            title: SharedString::from(tr.title.as_str()),
            artist: SharedString::from(tr.artist.as_str()),
            duration_label: SharedString::from(format_duration(tr.duration_ms)),
            is_current: st.playback.current_index == Some(idx),
        })
        .collect();
    (
        (
            cur_track,
            None,
            playing,
            prog,
            dur_ms_raw.clamp(0, i32::MAX as i64) as i32,
            format_duration(st.playback.position_ms),
            format_duration(st.playback.duration_ms),
            st.playback.shuffle,
            st.playback.repeat.code().to_string(),
        ),
        cur_credits,
        q_items,
    )
}

fn apply_playback_to_ui(
    ui: &HarmoniaMobileApp,
    playback_snap: PlaybackUiSnapshot,
    cur_credits: Vec<(String, String)>,
    queue_items: Vec<QueueItem>,
    stream_err: &str,
) {
    let (cur_opt, cur_img, is_playing, prog, dur_ms_i32, elapsed, total_dur, shuf, rep_code) =
        playback_snap;
    if let Some(tr) = cur_opt {
        let credit_items: Vec<ArtistCreditItem> = cur_credits
            .into_iter()
            .map(|(id, name)| ArtistCreditItem {
                id: SharedString::from(id),
                name: SharedString::from(name),
            })
            .collect();
        ui.set_has_current_track(true);
        ui.set_current_track_id(SharedString::from(tr.id.as_str()));
        ui.set_current_track_album_id(SharedString::from(tr.album_id.as_str()));
        ui.set_current_track_title(SharedString::from(tr.title.as_str()));
        ui.set_current_track_artist(SharedString::from(tr.artist.as_str()));
        ui.set_current_track_artists(ModelRc::new(VecModel::from(credit_items)));
        ui.set_current_track_album(SharedString::from(tr.album.as_str()));
        ui.set_current_track_format(SharedString::from(tr.file_format.to_uppercase()));
        if let Some(img) = cur_img {
            ui.set_current_artwork(img);
            ui.set_has_current_artwork(true);
        } else {
            ui.set_has_current_artwork(false);
        }
    } else {
        ui.set_has_current_track(false);
        ui.set_current_track_id(SharedString::new());
        ui.set_current_track_album_id(SharedString::new());
        ui.set_current_track_title(SharedString::new());
        ui.set_current_track_artist(SharedString::new());
        ui.set_current_track_artists(ModelRc::new(VecModel::from(Vec::<ArtistCreditItem>::new())));
        ui.set_current_track_album(SharedString::new());
        ui.set_current_track_format(SharedString::new());
        ui.set_has_current_artwork(false);
    }
    ui.set_is_playing(is_playing);
    ui.set_playback_progress(prog);
    ui.set_playback_duration_ms(dur_ms_i32);
    ui.set_elapsed_text(SharedString::from(elapsed.as_str()));
    ui.set_duration_text(SharedString::from(total_dur.as_str()));
    ui.set_shuffle_enabled(shuf);
    ui.set_repeat_mode(SharedString::from(rep_code.as_str()));
    update_or_set_vec_model(ui.get_queue_items(), queue_items, |m| ui.set_queue_items(m));
    ui.set_stream_error(SharedString::from(stream_err));
}

struct CatalogLookup<'a> {
    artists_by_id: HashMap<uuid::Uuid, &'a Artist>,
    albums_by_id: HashMap<uuid::Uuid, &'a Album>,
    tracks_by_id: HashMap<uuid::Uuid, &'a Track>,
    album_track_counts: HashMap<uuid::Uuid, usize>,
    albums_by_artist: HashMap<uuid::Uuid, Vec<&'a Album>>,
    artist_unique_track_counts: HashMap<uuid::Uuid, usize>,
    artist_appearance_albums: HashMap<uuid::Uuid, Vec<uuid::Uuid>>,
}

impl<'a> CatalogLookup<'a> {
    fn from_slices(artists: &'a [Artist], albums: &'a [Album], tracks: &'a [Track]) -> Self {
        let mut artists_by_id = HashMap::with_capacity(artists.len());
        for ar in artists {
            artists_by_id.insert(ar.id, ar);
        }
        let mut albums_by_id = HashMap::with_capacity(albums.len());
        let mut albums_by_artist: HashMap<uuid::Uuid, Vec<&'a Album>> =
            HashMap::with_capacity(artists.len());
        for alb in albums {
            albums_by_id.insert(alb.id, alb);
            if let Some(aid) = alb.album_artist_id {
                albums_by_artist.entry(aid).or_default().push(alb);
            }
        }
        let mut tracks_by_id = HashMap::with_capacity(tracks.len());
        let mut album_track_counts = HashMap::with_capacity(albums.len());
        let mut artist_track_ids: HashMap<uuid::Uuid, HashSet<uuid::Uuid>> =
            HashMap::with_capacity(artists.len());
        let mut artist_appearance_albums: HashMap<uuid::Uuid, Vec<uuid::Uuid>> =
            HashMap::with_capacity(artists.len());
        for tr in tracks {
            tracks_by_id.insert(tr.id, tr);
            *album_track_counts.entry(tr.album_id).or_insert(0) += 1;
            if let Some(owner_aid) = albums_by_id
                .get(&tr.album_id)
                .and_then(|a| a.album_artist_id)
            {
                artist_track_ids.entry(owner_aid).or_default().insert(tr.id);
            }
            for c in &tr.artist_credits {
                artist_track_ids.entry(c.id).or_default().insert(tr.id);
                artist_appearance_albums
                    .entry(c.id)
                    .or_default()
                    .push(tr.album_id);
            }
            for &aid in &tr.artist_ids {
                artist_track_ids.entry(aid).or_default().insert(tr.id);
                artist_appearance_albums
                    .entry(aid)
                    .or_default()
                    .push(tr.album_id);
            }
        }
        let artist_unique_track_counts = artist_track_ids
            .into_iter()
            .map(|(aid, ids)| (aid, ids.len()))
            .collect();
        Self {
            artists_by_id,
            albums_by_id,
            tracks_by_id,
            album_track_counts,
            albums_by_artist,
            artist_unique_track_counts,
            artist_appearance_albums,
        }
    }

    fn track_by_id(&self, id_str: &str) -> Option<&'a Track> {
        let id = uuid::Uuid::parse_str(id_str).ok()?;
        self.tracks_by_id.get(&id).copied()
    }

    fn album_by_uuid(&self, id: &uuid::Uuid) -> Option<&'a Album> {
        self.albums_by_id.get(id).copied()
    }

    fn albums_for_artist(&self, artist_id: &uuid::Uuid) -> &[&'a Album] {
        self.albums_by_artist
            .get(artist_id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    fn album_to_item(
        &self,
        locale: Locale,
        album: &Album,
        arts: &HashMap<String, Image>,
    ) -> AlbumItem {
        let id_str = album.id.to_string();
        let count = self.album_track_counts.get(&album.id).copied().unwrap_or(0);
        let img_opt = arts.get(&id_str).cloned();
        let has_artwork = img_opt.is_some();
        let artist_name = album
            .album_artist_id
            .and_then(|aid| self.artists_by_id.get(&aid))
            .map(|ar| ar.name.as_str())
            .unwrap_or("");
        AlbumItem {
            id: SharedString::from(id_str.as_str()),
            title: SharedString::from(album.title.as_str()),
            artist: SharedString::from(artist_name),
            artist_id: SharedString::from(
                album
                    .album_artist_id
                    .map(|id| id.to_string())
                    .unwrap_or_default(),
            ),
            year_label: SharedString::from(album.year.map(|y| y.to_string()).unwrap_or_default()),
            track_count_label: SharedString::from(format_tracks(locale, count)),
            description: SharedString::from(album.description.as_deref().unwrap_or("")),
            artwork: img_opt.unwrap_or_default(),
            has_artwork,
        }
    }

    fn artist_to_item(
        &self,
        locale: Locale,
        artist: &Artist,
        arts: &HashMap<String, Image>,
    ) -> ArtistItem {
        let id_str = artist.id.to_string();
        let alb_list = self.albums_for_artist(&artist.id);
        let art_img = alb_list
            .iter()
            .find_map(|a| arts.get(&a.id.to_string()))
            .or_else(|| {
                self.artist_appearance_albums
                    .get(&artist.id)
                    .and_then(|ids| ids.iter().find_map(|alb_id| arts.get(&alb_id.to_string())))
            })
            .cloned();
        let has_artwork = art_img.is_some();
        let unique_track_count = self
            .artist_unique_track_counts
            .get(&artist.id)
            .copied()
            .unwrap_or(0);
        ArtistItem {
            id: SharedString::from(id_str.as_str()),
            name: SharedString::from(artist.name.as_str()),
            stats_label: SharedString::from(format_artist_stats(
                locale,
                alb_list.len(),
                unique_track_count,
            )),
            artwork: art_img.unwrap_or_default(),
            has_artwork,
        }
    }

    fn track_to_item(
        &self,
        _locale: Locale,
        track: &Track,
        arts: &HashMap<String, Image>,
    ) -> TrackItem {
        let alb_opt = self.albums_by_id.get(&track.album_id).copied();
        let credits = resolve_track_credit_pairs(
            track,
            |aid| self.artists_by_id.get(aid).map(|ar| ar.name.as_str()),
            alb_opt.and_then(|a| a.album_artist_id),
        );
        let artist_name = credits
            .iter()
            .map(|(_, name)| name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let artist_id = credits.first().map(|(id, _)| id.as_str()).unwrap_or("");
        let credit_items: Vec<ArtistCreditItem> = credits
            .iter()
            .map(|(id, name)| ArtistCreditItem {
                id: SharedString::from(id.as_str()),
                name: SharedString::from(name.as_str()),
            })
            .collect();
        let album_title = alb_opt.map(|a| a.title.as_str()).unwrap_or("");
        build_track_item(
            track,
            &artist_name,
            album_title,
            artist_id,
            credit_items,
            arts,
        )
    }
}

fn build_track_item(
    track: &Track,
    artist_name: &str,
    album_title: &str,
    artist_id: &str,
    credit_items: Vec<ArtistCreditItem>,
    arts: &HashMap<String, Image>,
) -> TrackItem {
    let alb_id = track.album_id.to_string();
    let img_opt = arts.get(&alb_id).cloned();
    let has_artwork = img_opt.is_some();
    TrackItem {
        id: SharedString::from(track.id.to_string()),
        title: SharedString::from(track.title.as_str()),
        artist: SharedString::from(artist_name),
        album: SharedString::from(album_title),
        album_id: SharedString::from(alb_id),
        artist_id: SharedString::from(artist_id),
        artist_credits: ModelRc::new(VecModel::from(credit_items)),
        duration_label: SharedString::from(format_duration(track.duration_ms)),
        format_label: SharedString::from(track.file_format.to_uppercase()),
        track_number: track.track_number,
        artwork: img_opt.unwrap_or_default(),
        has_artwork,
        download_state: SharedString::default(),
        download_progress: 0.0,
        download_quality: SharedString::default(),
    }
}

pub fn decode_artwork_bounded(bytes: &[u8], max_dim: u32) -> Option<DecodedArtwork> {
    let decoded = image::load_from_memory(bytes).ok()?;
    let resized = if decoded.width() > max_dim || decoded.height() > max_dim {
        decoded.thumbnail(max_dim, max_dim)
    } else {
        decoded
    };
    let rgba = resized.into_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    Some(DecodedArtwork {
        width: w,
        height: h,
        rgba: Arc::new(rgba.into_raw()),
    })
}

pub fn decode_artwork(bytes: &[u8]) -> Option<DecodedArtwork> {
    decode_artwork_bounded(bytes, MAX_LIST_ARTWORK_DIM)
}

pub fn artwork_to_slint_image(art: &DecodedArtwork) -> Image {
    let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&art.rgba, art.width, art.height);
    Image::from_rgba8(buf)
}

pub fn decode_slint_image(bytes: &[u8]) -> Option<Image> {
    decode_artwork(bytes).map(|a| artwork_to_slint_image(&a))
}

pub fn apply_locale_to_window(ui: &HarmoniaMobileApp, locale: Locale) {
    let s = strings_for(locale);
    let g = ui.global::<HarmoniaStrings>();
    g.set_app_title(SharedString::from(s.app_title));
    g.set_nav_home(SharedString::from(s.nav_home));
    g.set_nav_search(SharedString::from(s.nav_search));
    g.set_nav_library(SharedString::from(s.nav_library));
    g.set_nav_devices(SharedString::from(s.nav_devices));
    g.set_nav_settings(SharedString::from(s.nav_settings));
    g.set_home_title(SharedString::from(s.home_title));
    g.set_home_recently_played(SharedString::from(s.home_recently_played));
    g.set_home_recent_albums(SharedString::from(s.home_recent_albums));
    g.set_home_recent_tracks(SharedString::from(s.home_recent_tracks));
    g.set_home_artists(SharedString::from(s.home_artists));
    g.set_home_connect_cta(SharedString::from(s.home_connect_cta));
    g.set_home_empty_title(SharedString::from(s.home_empty_title));
    g.set_home_empty_body(SharedString::from(s.home_empty_body));
    g.set_search_title(SharedString::from(s.search_title));
    g.set_search_placeholder(SharedString::from(s.search_placeholder));
    g.set_search_loading(SharedString::from(s.search_loading));
    g.set_search_empty_title(SharedString::from(s.search_empty_title));
    g.set_search_empty_body(SharedString::from(s.search_empty_body));
    g.set_search_songs(SharedString::from(s.search_songs));
    g.set_search_albums(SharedString::from(s.search_albums));
    g.set_search_artists(SharedString::from(s.search_artists));
    g.set_search_best_result(SharedString::from(s.search_best_result));
    g.set_search_type_artist(SharedString::from(s.search_type_artist));
    g.set_search_type_album(SharedString::from(s.search_type_album));
    g.set_search_type_track(SharedString::from(s.search_type_track));
    g.set_library_title(SharedString::from(s.library_title));
    g.set_library_tab_albums(SharedString::from(s.library_tab_albums));
    g.set_library_tab_artists(SharedString::from(s.library_tab_artists));
    g.set_library_tab_tracks(SharedString::from(s.library_tab_tracks));
    g.set_library_tab_playlists(SharedString::from(s.library_tab_playlists));
    g.set_playlists_new_btn(SharedString::from(s.playlists_new_btn));
    g.set_playlists_empty_title(SharedString::from(s.playlists_empty_title));
    g.set_playlists_empty_body(SharedString::from(s.playlists_empty_body));
    g.set_playlist_play(SharedString::from(s.playlist_play));
    g.set_playlist_add_queue(SharedString::from(s.playlist_add_queue));
    g.set_playlist_rename_btn(SharedString::from(s.playlist_rename_btn));
    g.set_playlist_cover_btn(SharedString::from(s.playlist_cover_btn));
    g.set_playlist_delete_btn(SharedString::from(s.playlist_delete_btn));
    g.set_playlist_delete_title(SharedString::from(s.playlist_delete_title));
    g.set_playlist_delete_confirm(SharedString::from(s.playlist_delete_confirm));
    g.set_playlist_unavailable_badge(SharedString::from(s.playlist_unavailable_badge));
    g.set_playlist_empty_tracks_title(SharedString::from(s.playlist_empty_tracks_title));
    g.set_playlist_empty_tracks_hint(SharedString::from(s.playlist_empty_tracks_hint));
    g.set_playlist_move_up(SharedString::from(s.playlist_move_up));
    g.set_playlist_move_down(SharedString::from(s.playlist_move_down));
    g.set_playlist_remove_track(SharedString::from(s.playlist_remove_track));
    g.set_playlist_create_title(SharedString::from(s.playlist_create_title));
    g.set_playlist_rename_title(SharedString::from(s.playlist_rename_title));
    g.set_playlist_name_placeholder(SharedString::from(s.playlist_name_placeholder));
    g.set_playlist_desc_placeholder(SharedString::from(s.playlist_desc_placeholder));
    g.set_playlist_save_btn(SharedString::from(s.playlist_save_btn));
    g.set_playlist_add_popup_title(SharedString::from(s.playlist_add_popup_title));
    g.set_playlist_add_action_label(SharedString::from(s.playlist_add_action_label));
    g.set_playlist_quick_create_placeholder(SharedString::from(
        s.playlist_quick_create_placeholder,
    ));
    g.set_playlist_quick_create_btn(SharedString::from(s.playlist_quick_create_btn));
    g.set_playlist_cover_crop_title(SharedString::from(s.playlist_cover_crop_title));
    g.set_playlist_choose_image_btn(SharedString::from(s.playlist_choose_image_btn));
    g.set_playlist_crop_pos_x(SharedString::from(s.playlist_crop_pos_x));
    g.set_playlist_crop_pos_y(SharedString::from(s.playlist_crop_pos_y));
    g.set_playlist_crop_zoom(SharedString::from(s.playlist_crop_zoom));
    g.set_playlist_crop_upload_btn(SharedString::from(s.playlist_crop_upload_btn));
    g.set_sort_default(SharedString::from(s.sort_default));
    g.set_sort_title(SharedString::from(s.sort_title));
    g.set_sort_year(SharedString::from(s.sort_year));
    g.set_sort_recent(SharedString::from(s.sort_recent));
    g.set_album_play(SharedString::from(s.album_play));
    g.set_album_shuffle(SharedString::from(s.album_shuffle));
    g.set_album_add_queue(SharedString::from(s.album_add_queue));
    g.set_artist_play(SharedString::from(s.artist_play));
    g.set_artist_albums(SharedString::from(s.artist_albums));
    g.set_artist_tracks(SharedString::from(s.artist_tracks));
    g.set_artist_additional_tracks(SharedString::from(s.artist_additional_tracks));
    g.set_tracks_empty_title(SharedString::from(s.tracks_empty_title));
    g.set_tracks_empty_body(SharedString::from(s.tracks_empty_body));
    g.set_player_nothing_playing(SharedString::from(s.player_nothing_playing));
    g.set_player_select_track(SharedString::from(s.player_select_track));
    g.set_player_now_playing(SharedString::from(s.player_now_playing));
    g.set_player_up_next(SharedString::from(s.player_up_next));
    g.set_player_shuffle(SharedString::from(s.player_shuffle));
    g.set_player_repeat(SharedString::from(s.player_repeat));
    g.set_player_prev(SharedString::from(s.player_prev));
    g.set_player_next(SharedString::from(s.player_next));
    g.set_queue_title(SharedString::from(s.queue_title));
    g.set_queue_empty(SharedString::from(s.queue_empty));
    g.set_queue_clear(SharedString::from(s.queue_clear));
    g.set_queue_move_up(SharedString::from(s.queue_move_up));
    g.set_queue_move_down(SharedString::from(s.queue_move_down));
    g.set_queue_remove(SharedString::from(s.queue_remove));
    g.set_queue_clear_confirm_title(SharedString::from(s.queue_clear_confirm_title));
    g.set_queue_clear_confirm_body(SharedString::from(s.queue_clear_confirm_body));
    g.set_confirm(SharedString::from(s.confirm));
    g.set_cancel(SharedString::from(s.cancel));
    g.set_devices_title(SharedString::from(s.devices_title));
    g.set_devices_connect_desktop(SharedString::from(s.devices_connect_desktop));
    g.set_devices_empty(SharedString::from(s.devices_empty));
    g.set_devices_refresh(SharedString::from(s.devices_refresh));
    g.set_devices_revoked(SharedString::from(s.devices_revoked));
    g.set_devices_active(SharedString::from(s.devices_active));
    g.set_devices_this_device(SharedString::from(s.devices_this_device));
    g.set_devices_delete_revoked(SharedString::from(s.devices_delete_revoked));
    g.set_devices_delete_all_revoked(SharedString::from(s.devices_delete_all_revoked));
    g.set_devices_delete_confirm_title(SharedString::from(s.devices_delete_confirm_title));
    g.set_devices_delete_confirm_body(SharedString::from(s.devices_delete_confirm_body));
    g.set_devices_delete_all_confirm_title(SharedString::from(s.devices_delete_all_confirm_title));
    g.set_devices_delete_all_confirm_body(SharedString::from(s.devices_delete_all_confirm_body));
    g.set_devices_delete_btn(SharedString::from(s.devices_delete_btn));
    g.set_pairing_title(SharedString::from(s.pairing_title));
    g.set_pairing_discover_btn(SharedString::from(s.pairing_discover_btn));
    g.set_pairing_server_url_label(SharedString::from(s.pairing_server_url_label));
    g.set_pairing_server_url_hint(SharedString::from(s.pairing_server_url_hint));
    g.set_pairing_connect_direct_btn(SharedString::from(s.pairing_connect_direct_btn));
    g.set_pairing_or_qr_label(SharedString::from(s.pairing_or_qr_label));
    g.set_pairing_waiting_hint(SharedString::from(s.pairing_waiting_hint));
    g.set_pairing_scan_btn(SharedString::from(s.pairing_scan_btn));
    g.set_pairing_paste_qr_label(SharedString::from(s.pairing_paste_qr_label));
    g.set_pairing_paste_qr_hint(SharedString::from(s.pairing_paste_qr_hint));
    g.set_pairing_submit_qr_btn(SharedString::from(s.pairing_submit_qr_btn));
    g.set_pairing_capability_label(SharedString::from(s.pairing_capability_label));
    g.set_pairing_capability_hint(SharedString::from(s.pairing_capability_hint));
    g.set_pairing_poll_btn(SharedString::from(s.pairing_poll_btn));
    g.set_pairing_retry_btn(SharedString::from(s.pairing_retry_btn));
    g.set_pairing_device_name_label(SharedString::from(s.pairing_device_name_label));
    g.set_settings_title(SharedString::from(s.settings_title));
    g.set_settings_server_label(SharedString::from(s.settings_server_label));
    g.set_settings_server_identity_prefix(SharedString::from(s.settings_server_identity_prefix));
    g.set_settings_token_saved(SharedString::from(s.settings_token_saved));
    g.set_settings_token_missing(SharedString::from(s.settings_token_missing));
    g.set_settings_language(SharedString::from(s.settings_language));
    g.set_settings_lang_ru(SharedString::from(s.settings_lang_ru));
    g.set_settings_lang_en(SharedString::from(s.settings_lang_en));
    g.set_settings_theme(SharedString::from(s.settings_theme));
    g.set_settings_theme_val(SharedString::from(s.settings_theme_val));
    g.set_appearance_section_title(SharedString::from(s.appearance_section_title));
    g.set_appearance_mode_label(SharedString::from(s.appearance_mode_label));
    g.set_appearance_dark(SharedString::from(s.appearance_dark));
    g.set_appearance_light(SharedString::from(s.appearance_light));
    g.set_appearance_system(SharedString::from(s.appearance_system));
    g.set_appearance_presets_label(SharedString::from(s.appearance_presets_label));
    g.set_motion_reduced_label(SharedString::from(s.motion_reduced_label));
    g.set_motion_system(SharedString::from(s.motion_system));
    g.set_motion_on(SharedString::from(s.motion_on));
    g.set_motion_off(SharedString::from(s.motion_off));
    g.set_theme_section_title(SharedString::from(s.theme_section_title));
    g.set_theme_target_accent(SharedString::from(s.theme_target_accent));
    g.set_theme_target_bg(SharedString::from(s.theme_target_bg));
    g.set_theme_hex_label(SharedString::from(s.theme_hex_label));
    g.set_theme_save_btn(SharedString::from(s.theme_save_btn));
    g.set_theme_cancel_preview_btn(SharedString::from(s.theme_cancel_preview_btn));
    g.set_theme_reset_btn(SharedString::from(s.theme_reset_btn));
    g.set_theme_reset_slot_btn(SharedString::from(s.theme_reset_slot_btn));
    g.set_theme_rename_palette_btn(SharedString::from(s.theme_rename_palette_btn));
    g.set_theme_duplicate_palette_btn(SharedString::from(s.theme_duplicate_palette_btn));
    g.set_theme_preview_suggestion_btn(SharedString::from(s.theme_preview_suggestion_btn));
    g.set_theme_apply_suggestion_btn(SharedString::from(s.theme_apply_suggestion_btn));
    g.set_theme_keep_colors_btn(SharedString::from(s.theme_keep_colors_btn));
    g.set_theme_slots_label(SharedString::from(s.theme_slots_label));
    g.set_theme_preview_notice(SharedString::from(s.theme_preview_notice));
    g.set_theme_palettes_label(SharedString::from(s.theme_palettes_label));
    g.set_theme_palette_name_placeholder(SharedString::from(s.theme_palette_name_placeholder));
    g.set_theme_save_palette_btn(SharedString::from(s.theme_save_palette_btn));
    g.set_settings_audio_cache(SharedString::from(s.settings_audio_cache));
    g.set_settings_clear_cache(SharedString::from(s.settings_clear_cache));
    g.set_settings_version(SharedString::from(s.settings_version));
    g.set_settings_disconnect(SharedString::from(s.settings_disconnect));
    g.set_settings_connect_btn(SharedString::from(s.settings_connect_btn));
    g.set_unknown_artist(SharedString::from(s.unknown_artist));
    g.set_back(SharedString::from(s.back));
    g.set_add_to_queue(SharedString::from(s.add_to_queue));
    g.set_play_now(SharedString::from(s.play_now));
    g.set_offline_banner(SharedString::from(s.offline_banner));
    g.set_lite_music_folder_title(SharedString::from(s.lite_music_folder_title));
    g.set_lite_choose_folder(SharedString::from(s.lite_choose_folder));
    g.set_lite_rescan_folder(SharedString::from(s.lite_rescan_folder));
    g.set_lite_no_folder_selected(SharedString::from(s.lite_no_folder_selected));
    g.set_lite_empty_library_title(SharedString::from(s.lite_empty_library_title));
    g.set_lite_empty_library_body(SharedString::from(s.lite_empty_library_body));
    g.set_download_action(SharedString::from(s.download_action));
    g.set_download_cancel(SharedString::from(s.download_cancel));
    g.set_download_retry(SharedString::from(s.download_retry));
    g.set_download_remove(SharedString::from(s.download_remove));
    g.set_download_state_queued(SharedString::from(s.download_state_queued));
    g.set_download_state_downloading(SharedString::from(s.download_state_downloading));
    g.set_download_state_downloaded(SharedString::from(s.download_state_downloaded));
    g.set_download_state_failed(SharedString::from(s.download_state_failed));
    g.set_download_quality_override_label(SharedString::from(s.download_quality_override_label));
    g.set_download_quality_default(SharedString::from(s.download_quality_default));
    g.set_settings_downloads_title(SharedString::from(s.settings_downloads_title));
    g.set_settings_download_quality(SharedString::from(s.settings_download_quality));
    g.set_settings_downloads_clear(SharedString::from(s.settings_downloads_clear));
    g.set_storage_section_title(SharedString::from(s.storage_section_title));
    g.set_storage_total_label(SharedString::from(s.storage_total_label));
    g.set_storage_downloads_label(SharedString::from(s.storage_downloads_label));
    g.set_storage_stream_cache_label(SharedString::from(s.storage_stream_cache_label));
    g.set_storage_stream_cache_limit_label(SharedString::from(s.storage_stream_cache_limit_label));
    g.set_storage_artwork_cache_label(SharedString::from(s.storage_artwork_cache_label));
    g.set_storage_clear_stream_cache_btn(SharedString::from(s.storage_clear_stream_cache_btn));
    g.set_storage_clear_artwork_cache_btn(SharedString::from(s.storage_clear_artwork_cache_btn));
    g.set_storage_reconcile_btn(SharedString::from(s.storage_reconcile_btn));
    g.set_storage_downloaded_tracks_title(SharedString::from(s.storage_downloaded_tracks_title));
    g.set_storage_downloaded_tracks_empty(SharedString::from(s.storage_downloaded_tracks_empty));
    g.set_storage_delete_selected_btn(SharedString::from(s.storage_delete_selected_btn));
    g.set_storage_delete_all_downloads_btn(SharedString::from(s.storage_delete_all_downloads_btn));
    g.set_storage_track_delete_btn(SharedString::from(s.storage_track_delete_btn));
    g.set_storage_active_playing_badge(SharedString::from(s.storage_active_playing_badge));
    g.set_storage_active_protected_note(SharedString::from(s.storage_active_protected_note));
    g.set_library_tab_downloads(SharedString::from(s.library_tab_downloads));
    g.set_downloads_title(SharedString::from(s.downloads_title));
    g.set_downloads_empty_title(SharedString::from(s.downloads_empty_title));
    g.set_downloads_empty_body(SharedString::from(s.downloads_empty_body));
    g.set_downloads_section_active(SharedString::from(s.downloads_section_active));
    g.set_downloads_section_queued(SharedString::from(s.downloads_section_queued));
    g.set_downloads_section_failed(SharedString::from(s.downloads_section_failed));
    g.set_downloads_section_completed(SharedString::from(s.downloads_section_completed));
    g.set_downloads_waiting_wifi_banner(SharedString::from(s.downloads_waiting_wifi_banner));
    g.set_downloads_waiting_wifi_badge(SharedString::from(s.downloads_waiting_wifi_badge));
    g.set_downloads_retry_all(SharedString::from(s.downloads_retry_all));
    g.set_downloads_cancel_all(SharedString::from(s.downloads_cancel_all));
    g.set_downloads_open_btn(SharedString::from(s.downloads_open_btn));
    g.set_album_download(SharedString::from(s.album_download));
    g.set_playlist_download(SharedString::from(s.playlist_download));
    g.set_batch_download_title(SharedString::from(s.batch_download_title));
    g.set_batch_download_start_btn(SharedString::from(s.batch_download_start_btn));
    g.set_batch_download_cancel_btn(SharedString::from(s.batch_download_cancel_btn));
    g.set_download_redownload_action(SharedString::from(s.download_redownload_action));
    g.set_settings_download_over_mobile(SharedString::from(s.settings_download_over_mobile));
    g.set_settings_download_wifi_only_note(SharedString::from(s.settings_download_wifi_only_note));
    g.set_tailscale_refresh_btn(SharedString::from(match locale {
        Locale::Ru => "Обновить",
        Locale::En => "Refresh",
    }));

    ui.set_current_locale(SharedString::from(locale.code()));
}

fn format_tailscale_ui_status(
    locale: Locale,
    status: &bridge::AndroidTailscaleStatus,
) -> (String, String) {
    if status.vpn_active {
        let text = match (&status.tailscale_ip, locale) {
            (Some(ip), Locale::Ru) => format!("Tailscale активен · {ip}"),
            (Some(ip), Locale::En) => format!("Tailscale active · {ip}"),
            (None, Locale::Ru) => "Tailscale VPN активен".to_string(),
            (None, Locale::En) => "Tailscale VPN active".to_string(),
        };
        (text, String::new())
    } else if status.installed {
        let (text, action) = match locale {
            Locale::Ru => (
                "Tailscale установлен, но выключен".to_string(),
                "Включить Tailscale".to_string(),
            ),
            Locale::En => (
                "Tailscale installed, VPN is off".to_string(),
                "Connect Tailscale".to_string(),
            ),
        };
        (text, action)
    } else {
        let (text, action) = match locale {
            Locale::Ru => (
                "Tailscale не установлен (для доступа вне Wi-Fi)".to_string(),
                "Установить Tailscale".to_string(),
            ),
            Locale::En => (
                "Tailscale not installed (for remote access)".to_string(),
                "Install Tailscale".to_string(),
            ),
        };
        (text, action)
    }
}

fn tailscale_off_error_message(locale: Locale) -> &'static str {
    match locale {
        Locale::Ru => "Не удалось подключиться к адресу Tailscale: включите VPN в приложении Tailscale и повторите попытку.",
        Locale::En => "Cannot reach Tailscale address: turn on VPN in the Tailscale app and retry.",
    }
}

fn playlist_art_cache_key(id_str: &str) -> String {
    format!("pl_{}", id_str)
}

fn resolve_playlist_playable_tracks(
    detail: Option<&PlaylistDetail>,
    st: &RuntimeState,
) -> Vec<PlayableTrack> {
    let Some(detail) = detail else {
        return Vec::new();
    };
    detail
        .tracks
        .iter()
        .filter(|entry| entry.is_available)
        .filter_map(|entry| {
            entry
                .track_id
                .and_then(|tid| st.tracks.iter().find(|t| t.id == tid))
                .map(|t| st.to_playable(t))
        })
        .collect()
}

fn upsert_playlist_summary(st: &mut RuntimeState, pl: Playlist) {
    if let Some(existing) = st.playlist_ui.playlists.iter_mut().find(|p| p.id == pl.id) {
        *existing = pl.clone();
    } else {
        st.playlist_ui.playlists.insert(0, pl.clone());
    }
    if let Some(ref mut detail) = st.playlist_ui.selected_detail {
        if detail.playlist.id == pl.id {
            detail.playlist = pl;
        }
    }
}

fn apply_playlist_detail_update(st: &mut RuntimeState, detail: PlaylistDetail) {
    upsert_playlist_summary(st, detail.playlist.clone());
    if st.playlist_ui.selected_playlist_id == detail.playlist.id.to_string() {
        st.playlist_ui.selected_detail = Some(detail);
    }
}

fn playlist_expected_revision(st: &RuntimeState, id_str: &str) -> Option<i64> {
    if let Some(ref detail) = st.playlist_ui.selected_detail {
        if detail.playlist.id.to_string() == id_str {
            return Some(detail.playlist.revision);
        }
    }
    st.playlist_ui
        .playlists
        .iter()
        .find(|p| p.id.to_string() == id_str)
        .map(|p| p.revision)
}

fn invalidate_stale_playlist_artwork_cache(
    st: &mut RuntimeState,
    cache: &LocalCache,
    playlists: &[Playlist],
) -> Vec<String> {
    let active: HashMap<String, (bool, String)> = playlists
        .iter()
        .map(|pl| {
            let stamp = pl
                .artwork_updated_at
                .clone()
                .unwrap_or_else(|| pl.revision.to_string());
            (pl.id.to_string(), (pl.has_artwork, stamp))
        })
        .collect();
    let known: Vec<String> = st.playlist_ui.artwork_stamps.keys().cloned().collect();
    let mut removed_keys = Vec::new();
    for pid in known {
        let remove = match active.get(&pid) {
            Some((true, stamp)) => {
                st.playlist_ui.artwork_stamps.get(&pid).map(String::as_str) != Some(stamp.as_str())
            }
            _ => true,
        };
        if remove {
            let key = playlist_art_cache_key(&pid);
            st.playlist_ui.artwork_stamps.remove(&pid);
            st.artwork_pixels.remove(&key);
            st.artwork_versions.remove(&key);
            cache.remove_artwork(&key);
            removed_keys.push(key);
        }
    }
    removed_keys
}

fn build_playlist_item(
    p: &Playlist,
    locale: Locale,
    arts: &HashMap<String, Image>,
) -> PlaylistItem {
    let id_str = p.id.to_string();
    let key = playlist_art_cache_key(&id_str);
    let art = arts.get(&key).cloned();
    let has_artwork = art.is_some();
    let count = p.track_count.max(0) as usize;
    PlaylistItem {
        id: SharedString::from(id_str.as_str()),
        name: SharedString::from(p.name.as_str()),
        description: SharedString::from(p.description.as_deref().unwrap_or("")),
        revision: p.revision.clamp(0, i32::MAX as i64) as i32,
        track_count: p.track_count.clamp(0, i32::MAX as i64) as i32,
        track_count_label: SharedString::from(format_playlist_tracks_count(locale, count)),
        has_artwork,
        artwork: art.unwrap_or_default(),
    }
}

fn build_playlist_track_item(
    entry: &PlaylistTrackEntry,
    locale: Locale,
    lookup: &CatalogLookup<'_>,
    tracks: &[Track],
    current_id: &str,
    arts: &HashMap<String, Image>,
) -> PlaylistTrackItem {
    let live_track = if entry.is_available {
        entry
            .track_id
            .and_then(|tid| tracks.iter().find(|t| t.id == tid))
    } else {
        None
    };

    if let Some(t) = live_track {
        let tid_str = t.id.to_string();
        let alb_str = t.album_id.to_string();
        let tr_item = lookup.track_to_item(locale, t, arts);
        let has_artwork = tr_item.has_artwork;
        let artwork = tr_item.artwork;
        let _ = alb_str;
        PlaylistTrackItem {
            entry_id: SharedString::from(entry.id.to_string()),
            track_id: SharedString::from(tid_str.as_str()),
            title: tr_item.title,
            artist: tr_item.artist,
            album: tr_item.album,
            duration_label: tr_item.duration_label,
            position: entry.position,
            is_available: true,
            is_current: !current_id.is_empty() && tid_str == current_id,
            has_artwork,
            artwork,
            download_state: SharedString::default(),
            download_progress: 0.0,
        }
    } else {
        let fallback_title = entry
            .fallback_title
            .as_deref()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| strings_for(locale).playlist_unavailable_badge);
        PlaylistTrackItem {
            entry_id: SharedString::from(entry.id.to_string()),
            track_id: SharedString::from(entry.track_id.map(|u| u.to_string()).unwrap_or_default()),
            title: SharedString::from(fallback_title),
            artist: SharedString::from(entry.fallback_artist.as_deref().unwrap_or("")),
            album: SharedString::from(entry.fallback_album.as_deref().unwrap_or("")),
            duration_label: SharedString::from("--:--"),
            position: entry.position,
            is_available: false,
            is_current: false,
            has_artwork: false,
            artwork: Image::default(),
            download_state: SharedString::default(),
            download_progress: 0.0,
        }
    }
}

pub fn prepare_android_cropper_from_bytes(
    st: &mut RuntimeState,
    bytes: &[u8],
) -> Result<(u32, u32, SharedPixelBuffer<Rgba8Pixel>), String> {
    let locale = st.locale;
    if bytes.is_empty() {
        return Err(format_artwork_error(
            locale,
            &harmonia_shared::artwork::ArtworkValidationError::Empty,
        ));
    }
    if bytes.len() > MAX_PLAYLIST_ARTWORK_UPLOAD_BYTES {
        return Err(format_artwork_error(
            locale,
            &harmonia_shared::artwork::ArtworkValidationError::FileTooLarge {
                size_bytes: bytes.len(),
                max_bytes: MAX_PLAYLIST_ARTWORK_UPLOAD_BYTES,
            },
        ));
    }
    inspect_image_bytes(bytes).map_err(|err| format_artwork_error(locale, &err))?;
    let decoded = image::load_from_memory(bytes).map_err(|_| {
        format_artwork_error(
            locale,
            &harmonia_shared::artwork::ArtworkValidationError::CorruptImage("decode failed"),
        )
    })?;
    let rgba = decoded.to_rgba8();
    let w = rgba.width();
    let h = rgba.height();
    let raw_vec = rgba.into_raw();
    st.playlist_ui.crop_source_rgba = raw_vec;
    st.playlist_ui.crop_source_w = w;
    st.playlist_ui.crop_source_h = h;
    st.playlist_ui.crop_x = 0.5;
    st.playlist_ui.crop_y = 0.5;
    st.playlist_ui.crop_scale = 1.0;
    let buf =
        SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&st.playlist_ui.crop_source_rgba, w, h);
    Ok((w, h, buf))
}

fn sync_cropper_preview_to_window(ui: &HarmoniaMobileApp, pl_ui: &PlaylistUiState) {
    ui.set_playlist_crop_x(pl_ui.crop_x);
    ui.set_playlist_crop_y(pl_ui.crop_y);
    ui.set_playlist_crop_scale(pl_ui.crop_scale);
    if pl_ui.crop_source_rgba.is_empty() || pl_ui.crop_source_w == 0 || pl_ui.crop_source_h == 0 {
        return;
    }
    let Ok(crop) = normalized_square_crop(
        pl_ui.crop_source_w,
        pl_ui.crop_source_h,
        pl_ui.crop_x,
        pl_ui.crop_y,
        pl_ui.crop_scale,
    ) else {
        return;
    };
    const PREVIEW_SIZE: u32 = 160;
    let Ok(resized) = crop_and_resize_rgba(
        &pl_ui.crop_source_rgba,
        pl_ui.crop_source_w,
        pl_ui.crop_source_h,
        crop,
        PREVIEW_SIZE,
    ) else {
        return;
    };
    let buf =
        SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&resized, PREVIEW_SIZE, PREVIEW_SIZE);
    ui.set_playlist_crop_preview_image(Image::from_rgba8(buf));
}

fn resolve_image_pick_error_localized(locale: Locale, raw: &str) -> String {
    if raw.starts_with("FILE_TOO_LARGE:") {
        format_artwork_error(
            locale,
            &harmonia_shared::artwork::ArtworkValidationError::FileTooLarge {
                size_bytes: MAX_PLAYLIST_ARTWORK_UPLOAD_BYTES + 1,
                max_bytes: MAX_PLAYLIST_ARTWORK_UPLOAD_BYTES,
            },
        )
    } else if raw == "EMPTY_IMAGE" {
        format_artwork_error(
            locale,
            &harmonia_shared::artwork::ArtworkValidationError::Empty,
        )
    } else {
        raw.to_string()
    }
}

async fn download_artwork_thumbnail_for_id(
    http: reqwest::Client,
    base_url: String,
    token: String,
    cache: Arc<LocalCache>,
    id: String,
) -> Option<(String, DecodedArtwork)> {
    let url = if let Some(pid) = id.strip_prefix("pl_") {
        format!("{}/api/v1/playlists/{}/artwork", base_url, pid)
    } else {
        format!("{}/api/v1/artwork/{}", base_url, id)
    };
    let resp = http.get(&url).bearer_auth(&token).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = resp.bytes().await.ok()?;
    tokio::task::spawn_blocking(move || {
        decode_and_cache_thumbnail(&cache, &id, &bytes).map(|img| (id, img))
    })
    .await
    .ok()
    .flatten()
}

impl AppController {
    pub fn sync_playlists_ui(&self) {
        let Some(ui) = self.weak_app.upgrade() else {
            return;
        };
        let (locale, artists, albums, tracks, pl_ui, current_track_id, art_pixels, art_versions) = {
            let st = self.state.lock().unwrap();
            (
                st.locale,
                st.artists.clone(),
                st.albums.clone(),
                st.tracks.clone(),
                st.playlist_ui.clone(),
                st.playback
                    .current_track()
                    .map(|t| t.id.clone())
                    .unwrap_or_default(),
                st.artwork_pixels.clone(),
                st.artwork_versions.clone(),
            )
        };
        let art_imgs = sync_slint_artwork_cache_map(&art_pixels, &art_versions);
        let lookup = CatalogLookup::from_slices(&artists, &albums, &tracks);
        let items: Vec<PlaylistItem> = pl_ui
            .playlists
            .iter()
            .map(|p| build_playlist_item(p, locale, &art_imgs))
            .collect();
        update_or_set_vec_model(ui.get_playlists(), items, |m| ui.set_playlists(m));
        ui.set_playlist_notice(SharedString::from(pl_ui.notice_text.as_str()));
        ui.set_selected_playlist_id(SharedString::from(pl_ui.selected_playlist_id.as_str()));

        if pl_ui.selected_playlist_id.is_empty() {
            update_or_set_vec_model(ui.get_playlist_tracks(), Vec::new(), |m| {
                ui.set_playlist_tracks(m)
            });
            return;
        }

        let detail_opt = pl_ui
            .selected_detail
            .as_ref()
            .filter(|d| d.playlist.id.to_string() == pl_ui.selected_playlist_id);
        if let Some(detail) = detail_opt {
            ui.set_selected_playlist(build_playlist_item(&detail.playlist, locale, &art_imgs));
            let rows: Vec<PlaylistTrackItem> = detail
                .tracks
                .iter()
                .map(|e| {
                    build_playlist_track_item(
                        e,
                        locale,
                        &lookup,
                        &tracks,
                        &current_track_id,
                        &art_imgs,
                    )
                })
                .collect();
            update_or_set_vec_model(ui.get_playlist_tracks(), rows, |m| {
                ui.set_playlist_tracks(m)
            });
        } else if let Some(summary) = pl_ui
            .playlists
            .iter()
            .find(|p| p.id.to_string() == pl_ui.selected_playlist_id)
        {
            ui.set_selected_playlist(build_playlist_item(summary, locale, &art_imgs));
            update_or_set_vec_model(ui.get_playlist_tracks(), Vec::new(), |m| {
                ui.set_playlist_tracks(m)
            });
        } else {
            update_or_set_vec_model(ui.get_playlist_tracks(), Vec::new(), |m| {
                ui.set_playlist_tracks(m)
            });
        }
        self.sync_downloads_ui();
    }

    pub fn refresh_playlists_async(&self) {
        #[cfg(feature = "lite")]
        {
            let store = self.lite_playlists.lock().unwrap();
            let playlists = store.list_playlists();
            let selected_pid = {
                let st = self.state.lock().unwrap();
                Uuid::parse_str(st.playlist_ui.selected_playlist_id.trim()).ok()
            };
            {
                let mut st = self.state.lock().unwrap();
                st.playlist_ui.playlists = playlists;
                if let Some(pid) = selected_pid {
                    if let Some(d) =
                        store.resolve_playlist_detail_slices(pid, &st.tracks, &st.albums)
                    {
                        apply_playlist_detail_update(&mut st, d);
                    }
                }
            }
            self.sync_playlists_ui();
            return;
        }
        let (client_opt, selected_pid) = {
            let st = self.state.lock().unwrap();
            let pid = Uuid::parse_str(st.playlist_ui.selected_playlist_id.trim()).ok();
            (st.api_client(), pid)
        };
        let Some(client) = client_opt else {
            return;
        };
        let ctrl = self.clone_handle();
        let rt = self.runtime.clone();
        rt.spawn(async move {
            let Ok(playlists) = client.playlists().await else {
                return;
            };
            let detail = if let Some(pid) = selected_pid {
                client.playlist_detail(pid).await.ok()
            } else {
                None
            };
            let cache_snap = ctrl.cache.clone();
            let playlists_snap = playlists.clone();
            tokio::task::spawn_blocking(move || {
                let _ = cache_snap.save_playlists_snapshot(&playlists_snap);
            });

            let needed_pl_art_ids: Vec<(String, String)> = playlists
                .iter()
                .filter(|p| p.has_artwork)
                .map(|p| {
                    let id_str = p.id.to_string();
                    let stamp = p
                        .artwork_updated_at
                        .clone()
                        .unwrap_or_else(|| p.revision.to_string());
                    (id_str, stamp)
                })
                .collect();

            {
                let mut st = ctrl.state.lock().unwrap();
                invalidate_stale_playlist_artwork_cache(&mut st, &ctrl.cache, &playlists);
                st.playlist_ui.playlists = playlists.clone();
                for (pid, stamp) in &needed_pl_art_ids {
                    st.playlist_ui
                        .artwork_stamps
                        .insert(pid.clone(), stamp.clone());
                }
                if let Some(d) = detail {
                    apply_playlist_detail_update(&mut st, d);
                } else if !st.playlist_ui.selected_playlist_id.is_empty()
                    && !playlists
                        .iter()
                        .any(|p| p.id.to_string() == st.playlist_ui.selected_playlist_id)
                {
                    st.playlist_ui.selected_playlist_id.clear();
                    st.playlist_ui.selected_detail = None;
                }
            }

            let ctrl_ui = ctrl.clone_handle();
            let _ = slint::invoke_from_event_loop(move || {
                ctrl_ui.sync_playlists_ui();
            });

            let missing_art_keys: Vec<String> = {
                let st = ctrl.state.lock().unwrap();
                needed_pl_art_ids
                    .into_iter()
                    .map(|(pid, _)| playlist_art_cache_key(&pid))
                    .filter(|k| !st.artwork_pixels.contains_key(k))
                    .collect()
            };
            if missing_art_keys.is_empty() {
                return;
            }
            use futures_util::stream::{self, StreamExt};
            let downloaded: Vec<(String, DecodedArtwork)> = stream::iter(missing_art_keys)
                .map(|key| {
                    download_artwork_thumbnail_for_id(
                        client.client.clone(),
                        client.base_url.clone(),
                        client.token.clone(),
                        ctrl.cache.clone(),
                        key,
                    )
                })
                .buffer_unordered(4)
                .filter_map(|x| async move { x })
                .collect()
                .await;
            if !downloaded.is_empty() {
                let changed_ids: Vec<String> =
                    downloaded.iter().map(|(id, _)| id.clone()).collect();
                ctrl.commit_decoded_artwork(downloaded);
                let ctrl_ui = ctrl.clone_handle();
                let _ = slint::invoke_from_event_loop(move || {
                    ctrl_ui.sync_artwork_updates_ui(&changed_ids);
                });
            }
        });
    }

    async fn apply_playlist_conflict_refresh(
        &self,
        client: &ApiClient,
        target_pid: Option<Uuid>,
    ) -> String {
        let playlists = client.playlists().await.ok();
        let detail = if let Some(pid) = target_pid {
            client.playlist_detail(pid).await.ok()
        } else {
            None
        };
        let mut st = self.state.lock().unwrap();
        if let Some(ref list) = playlists {
            invalidate_stale_playlist_artwork_cache(&mut st, &self.cache, list);
            st.playlist_ui.playlists = list.clone();
            let cache_snap = self.cache.clone();
            let list_copy = list.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let _ = cache_snap.save_playlists_snapshot(&list_copy);
            });
        }
        if let Some(d) = detail {
            apply_playlist_detail_update(&mut st, d);
        } else if let Some(ref list) = playlists {
            if !st.playlist_ui.selected_playlist_id.is_empty()
                && !list
                    .iter()
                    .any(|p| p.id.to_string() == st.playlist_ui.selected_playlist_id)
            {
                st.playlist_ui.selected_playlist_id.clear();
                st.playlist_ui.selected_detail = None;
            }
        }
        let msg = format_playlist_conflict_refreshed(st.locale).to_string();
        st.playlist_ui.notice_text = msg.clone();
        msg
    }

    fn play_or_queue_playlist(&self, playlist_id: String, play_immediately: bool) {
        let (client_opt, cached_detail) = {
            let st = self.state.lock().unwrap();
            let detail = st
                .playlist_ui
                .selected_detail
                .as_ref()
                .filter(|d| d.playlist.id.to_string() == playlist_id)
                .cloned();
            (st.api_client(), detail)
        };
        let Ok(pid) = Uuid::parse_str(playlist_id.trim()) else {
            return;
        };
        #[cfg(feature = "lite")]
        {
            let detail = {
                let store = self.lite_playlists.lock().unwrap();
                let st = self.state.lock().unwrap();
                store.resolve_playlist_detail_slices(pid, &st.tracks, &st.albums)
            };
            let (started, url, tok, prefs_opt) = {
                let mut st = self.state.lock().unwrap();
                if let Some(ref d) = detail {
                    apply_playlist_detail_update(&mut st, d.clone());
                }
                let playables = resolve_playlist_playable_tracks(detail.as_ref(), &st);
                if playables.is_empty() {
                    (None, String::new(), String::new(), None)
                } else if play_immediately {
                    let s = st.playback.play_collection(playables, false);
                    let prefs_opt = s
                        .as_ref()
                        .map(|tr| st.record_recent_track_in_memory(&tr.id));
                    (s, st.server_url.clone(), st.bearer_token.clone(), prefs_opt)
                } else {
                    st.playback.enqueue(playables);
                    (None, String::new(), String::new(), None)
                }
            };
            let has_recent = prefs_opt.is_some();
            if let Some(prefs) = prefs_opt {
                self.persist_prefs_async(prefs);
            }
            if let Some(tr) = started {
                self.dispatch_play(&tr, &url, &tok);
            }
            self.sync_playback_ui(has_recent);
            self.sync_playlists_ui();
            return;
        }
        let ctrl = self.clone_handle();
        self.runtime.spawn(async move {
            let detail = match client_opt {
                Some(client) => client.playlist_detail(pid).await.ok().or(cached_detail),
                None => cached_detail,
            };
            let (started, url, tok, prefs_opt) = {
                let mut st = ctrl.state.lock().unwrap();
                if let Some(ref d) = detail {
                    apply_playlist_detail_update(&mut st, d.clone());
                }
                let playables = resolve_playlist_playable_tracks(detail.as_ref(), &st);
                if playables.is_empty() {
                    (None, String::new(), String::new(), None)
                } else if play_immediately {
                    let s = st.playback.play_collection(playables, false);
                    let prefs_opt = s
                        .as_ref()
                        .map(|tr| st.record_recent_track_in_memory(&tr.id));
                    (s, st.server_url.clone(), st.bearer_token.clone(), prefs_opt)
                } else {
                    st.playback.enqueue(playables);
                    (None, String::new(), String::new(), None)
                }
            };
            let has_recent = prefs_opt.is_some();
            if let Some(prefs) = prefs_opt {
                ctrl.persist_prefs_async(prefs);
            }
            if let Some(tr) = started {
                ctrl.dispatch_play(&tr, &url, &tok);
            }
            let c_ui = ctrl.clone_handle();
            let _ = slint::invoke_from_event_loop(move || {
                c_ui.sync_playback_ui(has_recent);
                c_ui.sync_playlists_ui();
            });
        });
    }

    fn add_track_to_playlist_async(&self, playlist_id: String, clear_quick_input: bool) {
        let (client_opt, tid_str, pl_name, exp_rev, locale) = {
            let st = self.state.lock().unwrap();
            let Some(tid) = st.playlist_ui.add_target_track_id.clone() else {
                return;
            };
            let pl_name = st
                .playlist_ui
                .playlists
                .iter()
                .find(|p| p.id.to_string() == playlist_id)
                .map(|p| p.name.clone())
                .unwrap_or_default();
            (
                st.api_client(),
                tid,
                pl_name,
                playlist_expected_revision(&st, &playlist_id),
                st.locale,
            )
        };
        #[cfg(feature = "lite")]
        {
            let (Ok(pid), Ok(tid)) = (
                Uuid::parse_str(playlist_id.trim()),
                Uuid::parse_str(tid_str.trim()),
            ) else {
                return;
            };
            let (fb_title, fb_artist, fb_album) = {
                let st = self.state.lock().unwrap();
                if let Some(t) = st.tracks.iter().find(|t| t.id == tid) {
                    let art = st.artist_name_for_track(t);
                    let alb = st.album_title_for_track(t);
                    (
                        Some(t.title.clone()),
                        (!art.is_empty()).then_some(art),
                        (!alb.is_empty()).then_some(alb),
                    )
                } else {
                    (None, None, None)
                }
            };
            let res = {
                let mut store = self.lite_playlists.lock().unwrap();
                let r = store.add_track(pid, tid, fb_title, fb_artist, fb_album);
                if r.is_ok() {
                    let _ = store.save_playlists(&self.app_data_dir);
                }
                (r, store.list_playlists(), store.clone())
            };
            match res.0 {
                Ok(_) => {
                    let msg = format_playlist_added(locale, &pl_name);
                    {
                        let mut st = self.state.lock().unwrap();
                        st.playlist_ui.playlists = res.1;
                        if let Some(d) = res
                            .2
                            .resolve_playlist_detail_slices(pid, &st.tracks, &st.albums)
                        {
                            apply_playlist_detail_update(&mut st, d);
                        }
                        st.playlist_ui.notice_text = msg.clone();
                    }
                    if let Some(ui) = self.weak_app.upgrade() {
                        ui.set_add_playlist_busy(false);
                        ui.set_add_playlist_feedback(SharedString::from(msg.as_str()));
                        ui.set_add_playlist_feedback_error(false);
                        if clear_quick_input {
                            ui.set_add_playlist_quick_name(SharedString::new());
                        }
                    }
                    self.sync_playlists_ui();
                }
                Err(err) => {
                    if let Some(ui) = self.weak_app.upgrade() {
                        ui.set_add_playlist_busy(false);
                        ui.set_add_playlist_feedback(SharedString::from(err.as_str()));
                        ui.set_add_playlist_feedback_error(true);
                    }
                }
            }
            return;
        }
        let (Some(client), Ok(pid), Ok(tid)) = (
            client_opt,
            Uuid::parse_str(playlist_id.trim()),
            Uuid::parse_str(tid_str.trim()),
        ) else {
            return;
        };

        if let Some(ui) = self.weak_app.upgrade() {
            ui.set_add_playlist_busy(true);
            ui.set_add_playlist_feedback(SharedString::new());
            ui.set_add_playlist_feedback_error(false);
        }

        let ctrl = self.clone_handle();
        self.runtime.spawn(async move {
            let req = AddPlaylistTrackRequest {
                track_id: tid,
                expected_revision: exp_rev,
            };
            match client.add_playlist_track_with_revision(pid, &req).await {
                Ok(_) => {
                    let playlists = client.playlists().await.ok();
                    let detail = client.playlist_detail(pid).await.ok();
                    let msg = format_playlist_added(locale, &pl_name);
                    {
                        let mut st = ctrl.state.lock().unwrap();
                        if let Some(ref list) = playlists {
                            st.playlist_ui.playlists = list.clone();
                        }
                        if let Some(d) = detail {
                            apply_playlist_detail_update(&mut st, d);
                        }
                        st.playlist_ui.notice_text = msg.clone();
                    }
                    let c_ui = ctrl.clone_handle();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = c_ui.weak_app.upgrade() {
                            ui.set_add_playlist_busy(false);
                            ui.set_add_playlist_feedback(SharedString::from(msg.as_str()));
                            ui.set_add_playlist_feedback_error(false);
                            if clear_quick_input {
                                ui.set_add_playlist_quick_name(SharedString::new());
                            }
                        }
                        c_ui.sync_playlists_ui();
                    });
                }
                Err(SharedError::Conflict { message, .. })
                    if message.contains("already exists in playlist") =>
                {
                    let msg = format_playlist_duplicate(locale, &pl_name);
                    let c_ui = ctrl.clone_handle();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = c_ui.weak_app.upgrade() {
                            ui.set_add_playlist_busy(false);
                            ui.set_add_playlist_feedback(SharedString::from(msg.as_str()));
                            ui.set_add_playlist_feedback_error(true);
                        }
                    });
                }
                Err(SharedError::Conflict { .. }) => {
                    let msg = ctrl
                        .apply_playlist_conflict_refresh(&client, Some(pid))
                        .await;
                    let c_ui = ctrl.clone_handle();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = c_ui.weak_app.upgrade() {
                            ui.set_add_playlist_busy(false);
                            ui.set_add_playlist_feedback(SharedString::from(msg.as_str()));
                            ui.set_add_playlist_feedback_error(true);
                        }
                        c_ui.sync_playlists_ui();
                    });
                }
                Err(err) => {
                    let msg = err.to_string();
                    let c_ui = ctrl.clone_handle();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = c_ui.weak_app.upgrade() {
                            ui.set_add_playlist_busy(false);
                            ui.set_add_playlist_feedback(SharedString::from(msg.as_str()));
                            ui.set_add_playlist_feedback_error(true);
                        }
                    });
                }
            }
        });
    }

    fn handle_image_pick_event_on_ui(&self, event: ImagePickEvent) {
        match event {
            ImagePickEvent::Cancelled => {
                if let Some(ui) = self.weak_app.upgrade() {
                    ui.set_playlist_crop_busy(false);
                }
            }
            ImagePickEvent::Error(raw) => {
                let locale = self.state.lock().unwrap().locale;
                let msg = resolve_image_pick_error_localized(locale, &raw);
                if let Some(ui) = self.weak_app.upgrade() {
                    ui.set_playlist_crop_busy(false);
                    ui.set_playlist_crop_error(SharedString::from(msg.as_str()));
                }
            }
            ImagePickEvent::Picked(path) => {
                let ctrl = self.clone_handle();
                self.runtime.spawn(async move {
                    let read_res = tokio::task::spawn_blocking(move || std::fs::read(&path))
                        .await
                        .unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())));
                    match read_res {
                        Ok(bytes) => {
                            let c_ui = ctrl.clone_handle();
                            let _ = slint::invoke_from_event_loop(move || {
                                let prep = {
                                    let mut st = c_ui.state.lock().unwrap();
                                    prepare_android_cropper_from_bytes(&mut st, &bytes)
                                };
                                if let Some(ui) = c_ui.weak_app.upgrade() {
                                    ui.set_playlist_crop_busy(false);
                                    match prep {
                                        Ok((_w, _h, buf)) => {
                                            ui.set_playlist_crop_source_image(Image::from_rgba8(
                                                buf,
                                            ));
                                            ui.set_playlist_crop_has_image(true);
                                            ui.set_playlist_crop_error(SharedString::new());
                                            let st = c_ui.state.lock().unwrap();
                                            sync_cropper_preview_to_window(&ui, &st.playlist_ui);
                                        }
                                        Err(err_msg) => {
                                            ui.set_playlist_crop_error(SharedString::from(
                                                err_msg.as_str(),
                                            ));
                                        }
                                    }
                                }
                            });
                        }
                        Err(e) => {
                            let msg = e.to_string();
                            let c_ui = ctrl.clone_handle();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(ui) = c_ui.weak_app.upgrade() {
                                    ui.set_playlist_crop_busy(false);
                                    ui.set_playlist_crop_error(SharedString::from(msg.as_str()));
                                }
                            });
                        }
                    }
                });
            }
        }
    }
}

fn to_slint_rgb(c: RgbColor) -> slint::Color {
    slint::Color::from_rgb_u8(c.r, c.g, c.b)
}

fn to_slint_argb(alpha: u8, c: RgbColor) -> slint::Color {
    slint::Color::from_argb_u8(alpha, c.r, c.g, c.b)
}

pub fn sync_languages_ui(ui: &HarmoniaMobileApp) {
    let items: Vec<LanguageOption> = SUPPORTED_LANGUAGES
        .iter()
        .map(|spec| LanguageOption {
            code: SharedString::from(spec.code),
            label: SharedString::from(spec.native_name),
        })
        .collect();
    ui.set_available_languages(ModelRc::new(VecModel::from(items)));
}

fn reduced_motion_mode_str(opt: Option<bool>) -> &'static str {
    match opt {
        None => "system",
        Some(true) => "on",
        Some(false) => "off",
    }
}

fn parse_reduced_motion_mode(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "on" | "true" | "1" => Some(true),
        "off" | "false" | "0" => Some(false),
        _ => None,
    }
}

pub fn apply_motion_to_mobile_window(ui: &HarmoniaMobileApp, reduced_motion: bool) {
    let spec = MotionSpec::resolve(reduced_motion);
    let theme = ui.global::<HarmoniaTheme>();

    theme.set_reduced_motion(spec.reduced_motion);
    theme.set_dur_press(spec.press_ms as i64);
    theme.set_dur_hover(spec.hover_ms as i64);
    theme.set_dur_toggle(spec.toggle_ms as i64);
    theme.set_dur_state(spec.state_ms as i64);
    theme.set_dur_popover(spec.popover_ms as i64);
    theme.set_dur_dialog(spec.dialog_ms as i64);
    theme.set_dur_card_expand(spec.card_expand_ms as i64);
    theme.set_dur_screen(spec.screen_ms as i64);
    theme.set_dur_large_panel(spec.large_panel_ms as i64);
    theme.set_dur_player_expand(spec.player_expand_ms as i64);
    theme.set_dur_artwork(spec.artwork_ms as i64);
    theme.set_motion_slide_sm(spec.slide_sm_px);
    theme.set_motion_slide_md(spec.slide_md_px);
    theme.set_motion_sheet_offset(spec.sheet_offset_px);
    theme.set_motion_enable_scale(spec.enable_scale);
    theme.set_dur_fast(if spec.reduced_motion {
        spec.state_ms as i64
    } else {
        140
    });
    theme.set_dur_sheet(if spec.reduced_motion {
        spec.dialog_ms as i64
    } else {
        220
    });
}

pub fn apply_theme_to_mobile_window(ui: &HarmoniaMobileApp, cfg: &CustomThemeConfig) {
    let tokens = derive_theme_tokens(cfg);
    let white = RgbColor::new(0xFF, 0xFF, 0xFF);
    let accent_hi = if tokens.is_light {
        tokens.accent_bright
    } else {
        mix_rgb(tokens.accent_bright, white, 0.25)
    };
    let ambient_secondary = mix_rgb(tokens.surface_hover, tokens.accent_deep, 0.35);
    let chip_bg = mix_rgb(tokens.surface_card, tokens.surface_elevated, 0.45);
    let theme = ui.global::<HarmoniaTheme>();

    theme.set_is_light(tokens.is_light);
    theme.set_material_mode(SharedString::from(tokens.material.as_str()));

    theme.set_bg_main(to_slint_rgb(tokens.bg_main));
    theme.set_bg_secondary(to_slint_rgb(tokens.bg_secondary));
    theme.set_ambient_glow_primary(to_slint_argb(
        if tokens.is_light { 0x0E } else { 0x18 },
        tokens.accent_primary,
    ));
    theme.set_ambient_glow_secondary(to_slint_argb(
        if tokens.is_light { 0x0A } else { 0x14 },
        ambient_secondary,
    ));
    theme.set_bg_nav(to_slint_rgb(tokens.nav_background));
    theme.set_nav_background(to_slint_rgb(tokens.nav_background));
    theme.set_bg_surface(to_slint_rgb(tokens.bg_stage));
    theme.set_bg_stage(to_slint_argb(tokens.glass_surface_alpha, tokens.bg_stage));
    theme.set_titlebar_bg(to_slint_rgb(tokens.nav_background));
    theme.set_titlebar_fg(to_slint_rgb(tokens.text_primary));
    theme.set_surface_card(to_slint_rgb(tokens.card_background));
    theme.set_card_background(to_slint_rgb(tokens.card_background));
    theme.set_surface_secondary(to_slint_rgb(tokens.surface_secondary));
    theme.set_surface_elevated(to_slint_rgb(tokens.surface_elevated));
    theme.set_surface_hover(to_slint_rgb(tokens.surface_hover));
    theme.set_player_background(to_slint_rgb(tokens.player_background));
    theme.set_player_controls(to_slint_rgb(tokens.player_controls));
    theme.set_selection_background(to_slint_rgb(tokens.selection_background));

    theme.set_glass_nav_bg(to_slint_argb(
        tokens.glass_floating_alpha,
        tokens.bg_sidebar,
    ));
    theme.set_glass_miniplayer_bg(to_slint_argb(
        tokens.glass_floating_alpha,
        tokens.surface_card,
    ));
    theme.set_glass_header_bg(to_slint_argb(
        tokens.glass_floating_alpha,
        tokens.bg_sidebar,
    ));
    theme.set_glass_sheet_bg(to_slint_argb(tokens.glass_modal_alpha, tokens.bg_stage));
    theme.set_glass_dialog_bg(to_slint_argb(tokens.glass_modal_alpha, tokens.surface_card));
    theme.set_glass_scrim(to_slint_argb(tokens.scrim_alpha, tokens.scrim_color));
    theme.set_glass_input_bg(to_slint_argb(
        if tokens.is_light {
            tokens.glass_surface_alpha
        } else {
            0xC8
        },
        tokens.bg_secondary,
    ));
    theme.set_glass_input_focus_bg(to_slint_argb(
        if tokens.is_light {
            tokens.glass_modal_alpha
        } else {
            0xE0
        },
        tokens.surface_card,
    ));
    theme.set_glass_card_bg(to_slint_argb(
        tokens.glass_surface_alpha,
        tokens.surface_card,
    ));
    theme.set_glass_card_hover_bg(to_slint_argb(
        tokens.glass_floating_alpha,
        tokens.surface_hover,
    ));
    theme.set_glass_elevated(to_slint_argb(
        tokens.glass_floating_alpha,
        tokens.surface_elevated,
    ));
    theme.set_glass_chip_bg(to_slint_argb(tokens.glass_surface_alpha, chip_bg));
    theme.set_glass_chip_active_bg(to_slint_argb(
        tokens.accent_hover_alpha,
        tokens.accent_primary,
    ));

    theme.set_border_subtle(to_slint_argb(
        tokens.border_alpha_subtle,
        tokens.border_base,
    ));
    theme.set_border_standard(to_slint_argb(
        tokens.border_alpha_standard,
        tokens.border_base,
    ));
    theme.set_border_elevated(to_slint_argb(
        tokens.border_alpha_elevated,
        tokens.border_base,
    ));
    theme.set_border_highlight(to_slint_argb(
        tokens.border_alpha_highlight,
        tokens.border_base,
    ));
    theme.set_divider(to_slint_rgb(tokens.divider));

    theme.set_glass_rim_top(to_slint_argb(tokens.rim_alpha_top, tokens.rim_color));
    theme.set_glass_rim_modal(to_slint_argb(tokens.rim_alpha_modal, tokens.rim_color));
    theme.set_glass_rim_accent(to_slint_argb(
        tokens.accent_border_alpha,
        tokens.accent_primary,
    ));
    theme.set_glass_rim_tail(to_slint_argb(tokens.rim_alpha_tail, tokens.rim_color));
    theme.set_glass_sheen_card(to_slint_argb(tokens.sheen_alpha_card, tokens.sheen_color));
    theme.set_glass_sheen_floating(to_slint_argb(
        tokens.sheen_alpha_floating,
        tokens.sheen_color,
    ));

    theme.set_inner_shadow_card(to_slint_argb(
        if tokens.is_light {
            tokens.sheen_alpha_card
        } else {
            0x16
        },
        tokens.rim_color,
    ));
    theme.set_inner_shadow_floating(to_slint_argb(
        if tokens.is_light {
            tokens.sheen_alpha_floating
        } else {
            0x24
        },
        tokens.rim_color,
    ));
    theme.set_inner_shadow_modal(to_slint_argb(
        if tokens.is_light {
            tokens.rim_alpha_modal.min(0x40)
        } else {
            0x2E
        },
        tokens.rim_color,
    ));
    theme.set_inner_shadow_recessed(to_slint_argb(
        if tokens.is_light {
            tokens.border_alpha_subtle
        } else {
            0x48
        },
        tokens.shadow_color,
    ));
    theme.set_shadow_card(to_slint_argb(tokens.shadow_alpha_card, tokens.shadow_color));
    theme.set_shadow_floating(to_slint_argb(
        tokens.shadow_alpha_floating,
        tokens.shadow_color,
    ));
    theme.set_shadow_modal(to_slint_argb(
        tokens.shadow_alpha_modal,
        tokens.shadow_color,
    ));

    theme.set_accent_primary(to_slint_rgb(tokens.accent_primary));
    theme.set_accent_secondary(to_slint_rgb(tokens.accent_secondary));
    theme.set_button_bg(to_slint_rgb(tokens.button_bg));
    theme.set_button_fg(to_slint_rgb(tokens.button_fg));
    theme.set_accent_active(to_slint_rgb(tokens.accent_bright));
    theme.set_accent_bright(to_slint_rgb(accent_hi));
    theme.set_accent_pressed(to_slint_rgb(tokens.accent_deep));
    theme.set_accent_deep(to_slint_rgb(tokens.accent_deep));
    theme.set_accent_subtle_bg(to_slint_argb(
        tokens.accent_subtle_alpha,
        tokens.accent_primary,
    ));
    theme.set_accent_hover_bg(to_slint_argb(
        tokens.accent_hover_alpha,
        tokens.accent_primary,
    ));
    theme.set_accent_border(to_slint_argb(
        tokens.accent_border_alpha,
        tokens.accent_primary,
    ));
    theme.set_accent_border_strong(to_slint_rgb(tokens.accent_bright));
    theme.set_text_on_accent(to_slint_rgb(tokens.text_on_accent));

    theme.set_text_primary(to_slint_rgb(tokens.text_primary));
    theme.set_text_secondary(to_slint_rgb(tokens.text_secondary));
    theme.set_text_muted(to_slint_rgb(tokens.text_muted));
    theme.set_text_disabled(to_slint_rgb(tokens.text_disabled));
    theme.set_icon_primary(to_slint_rgb(tokens.icon_primary));
    theme.set_icon_secondary(to_slint_rgb(tokens.icon_secondary));

    theme.set_status_success(to_slint_rgb(tokens.status_success));
    theme.set_status_success_bg(to_slint_argb(0x18, tokens.status_success));
    theme.set_status_warning(to_slint_rgb(tokens.status_warning));
    theme.set_status_warning_bg(to_slint_argb(
        if tokens.is_light { 0x1A } else { 0x18 },
        tokens.status_warning,
    ));
    theme.set_status_error(to_slint_rgb(tokens.status_error));
    theme.set_status_error_bg(to_slint_argb(0x18, tokens.status_error));
    theme.set_status_error_border(to_slint_argb(
        if tokens.is_light { 0x48 } else { 0x42 },
        tokens.status_error,
    ));
    theme.set_blur_enabled(tokens.enable_blur);

    bridge::notify_system_bar_appearance(tokens.is_light);
}

fn sync_theme_props_to_window(
    ui: &HarmoniaMobileApp,
    theme_state: &ThemeUiState,
    locale: Locale,
    os_reduced_motion: bool,
    sync_hex: bool,
    sync_rgb: bool,
) {
    let ed = &theme_state.editor;
    apply_theme_to_mobile_window(ui, &ed.preview);
    let effective_rm = ed.effective_reduced_motion(os_reduced_motion);
    apply_motion_to_mobile_window(ui, effective_rm);

    ui.set_appearance_mode(SharedString::from(ed.prefs.appearance_mode.as_str()));
    ui.set_reduced_motion_mode(SharedString::from(reduced_motion_mode_str(
        ed.prefs.reduced_motion_override,
    )));

    let active_rgb = ed.active_slot_color();
    let (h, sat, val) = rgb_to_hsv(active_rgb);
    let (hsl_h, hsl_s, hsl_l) = rgb_to_hsl(active_rgb);
    let pure_hue = hsv_to_rgb(h, 1.0, 1.0);

    ui.set_theme_target(SharedString::from(ed.target.as_str()));
    ui.set_theme_active_slot_id(SharedString::from(ed.active_slot.as_str()));
    ui.set_theme_picker_h(h);
    ui.set_theme_picker_s(sat);
    ui.set_theme_picker_v(val);
    ui.set_theme_picker_hue_color(to_slint_rgb(pure_hue));
    ui.set_theme_preview_swatch(to_slint_rgb(active_rgb));
    ui.set_theme_dirty(ed.dirty);
    ui.set_theme_error(SharedString::from(theme_state.error.as_str()));

    if sync_hex {
        ui.set_theme_hex_input(SharedString::from(active_rgb.to_hex().as_str()));
    }
    if sync_rgb {
        ui.set_theme_rgb_r(SharedString::from(active_rgb.r.to_string().as_str()));
        ui.set_theme_rgb_g(SharedString::from(active_rgb.g.to_string().as_str()));
        ui.set_theme_rgb_b(SharedString::from(active_rgb.b.to_string().as_str()));
        ui.set_theme_hsl_h(SharedString::from(hsl_h.round().to_string().as_str()));
        ui.set_theme_hsl_s(SharedString::from(
            (hsl_s * 100.0).round().to_string().as_str(),
        ));
        ui.set_theme_hsl_l(SharedString::from(
            (hsl_l * 100.0).round().to_string().as_str(),
        ));
    }

    let tokens = derive_theme_tokens(&ed.preview);
    let slots: Vec<ThemeColorSlotItem> = ThemeColorSlot::ALL
        .iter()
        .map(|&slot| {
            let swatch = ed
                .preview
                .overrides
                .get(slot)
                .unwrap_or_else(|| match slot {
                    ThemeColorSlot::BgMain => tokens.bg_main,
                    ThemeColorSlot::BgSecondary => tokens.bg_secondary,
                    ThemeColorSlot::SurfacePrimary => tokens.surface_card,
                    ThemeColorSlot::SurfaceSecondary => tokens.surface_secondary,
                    ThemeColorSlot::SurfaceElevated => tokens.surface_elevated,
                    ThemeColorSlot::TextPrimary => tokens.text_primary,
                    ThemeColorSlot::TextSecondary => tokens.text_secondary,
                    ThemeColorSlot::TextMuted => tokens.text_muted,
                    ThemeColorSlot::AccentPrimary => tokens.accent_primary,
                    ThemeColorSlot::AccentSecondary => tokens.accent_secondary,
                    ThemeColorSlot::ButtonBg => tokens.button_bg,
                    ThemeColorSlot::ButtonFg => tokens.button_fg,
                    ThemeColorSlot::IconPrimary => tokens.icon_primary,
                    ThemeColorSlot::IconSecondary => tokens.icon_secondary,
                    ThemeColorSlot::Border => tokens.border_base,
                    ThemeColorSlot::Divider => tokens.divider,
                    ThemeColorSlot::PlayerBackground => tokens.player_background,
                    ThemeColorSlot::PlayerControls => tokens.player_controls,
                    ThemeColorSlot::SelectionHover => tokens.selection_background,
                    ThemeColorSlot::NavBackground => tokens.nav_background,
                    ThemeColorSlot::CardBackground => tokens.card_background,
                });
            ThemeColorSlotItem {
                id: SharedString::from(slot.as_str()),
                label: SharedString::from(format_theme_slot_label(locale, slot)),
                swatch: to_slint_rgb(swatch),
                has_override: ed.preview.overrides.get(slot).is_some(),
                is_active: slot == ed.active_slot,
            }
        })
        .collect();
    ui.set_theme_color_slots(ModelRc::new(VecModel::from(slots)));

    let report = ed.contrast_report();
    ui.set_theme_contrast_summary(SharedString::from(format_contrast_summary(locale, &report)));
    if ed.preview.allow_low_contrast || !report.has_issues() {
        ui.set_theme_contrast_warning(SharedString::default());
        ui.set_theme_contrast_has_suggestion(false);
    } else if let Some(issue) = report
        .issues
        .iter()
        .find(|i| i.slot == ed.active_slot)
        .or_else(|| report.issues.first())
    {
        ui.set_theme_contrast_warning(SharedString::from(format_contrast_warning(locale, issue)));
        ui.set_theme_contrast_has_suggestion(true);
    } else {
        ui.set_theme_contrast_warning(SharedString::default());
        ui.set_theme_contrast_has_suggestion(false);
    }

    let palettes: Vec<ThemePaletteItem> = ed
        .all_palettes()
        .into_iter()
        .map(|(p, is_builtin)| {
            let t = derive_theme_tokens(&p);
            ThemePaletteItem {
                id: SharedString::from(p.id.as_str()),
                name: SharedString::from(p.name.as_str()),
                accent_hex: SharedString::from(p.accent.to_hex().as_str()),
                bg_hex: SharedString::from(p.background.to_hex().as_str()),
                accent_color: to_slint_rgb(t.accent_primary),
                bg_color: to_slint_rgb(t.bg_main),
                surface_color: to_slint_rgb(t.surface_card),
                text_color: to_slint_rgb(t.text_primary),
                is_light: t.is_light,
                is_builtin,
                is_active: p.id == ed.prefs.active.id && !ed.dirty,
            }
        })
        .collect();
    ui.set_theme_palettes(ModelRc::new(VecModel::from(palettes)));
}

#[cfg(all(target_os = "android", feature = "android-app"))]
#[no_mangle]
pub fn android_main(app: slint::android::AndroidApp) {
    slint::android::init(app.clone()).expect("Slint Android initialization failed");
    let data_dir = app
        .internal_data_path()
        .unwrap_or_else(|| PathBuf::from("/data/local/tmp/harmonia"));
    let cfg = AppConfig {
        app_data_dir: data_dir.clone(),
        app_cache_dir: data_dir.join("cache"),
        initial_locale: None,
        server_url: None,
        token: None,
        enable_sync: true,
    };
    let (ui, _ctrl) = build_android_app(cfg).expect("Failed to create Harmonia Android app");
    ui.run().expect("Harmonia Android event loop failed");
}

#[cfg(test)]
mod qr_event_tests {
    use super::*;
    use crate::bridge::QrEvent;
    use harmonia_shared::{encode_pairing_qr_uri, PairingPayload, PAIRING_VERSION};

    fn test_runtime_state() -> RuntimeState {
        RuntimeState {
            prefs: AppPreferences::default(),
            locale: Locale::En,
            server_url: String::new(),
            bearer_token: String::new(),
            device_id: None,
            server_id: None,
            server_name: String::new(),
            endpoint_urls: Vec::new(),
            discovered_servers: Vec::new(),
            connection_state: ConnectionState::Offline,
            offline_cached: false,
            artists: Vec::new(),
            albums: Vec::new(),
            tracks: Vec::new(),
            devices: Vec::new(),
            search_tracks: Vec::new(),
            search_albums: Vec::new(),
            search_artists: Vec::new(),
            search_best: None,
            last_search_query: String::new(),
            search_generation: 0,
            sort_mode: 0,
            selected_album_id: String::new(),
            selected_artist_id: String::new(),
            artwork_pixels: HashMap::new(),
            artwork_versions: HashMap::new(),
            refresh_generation: 0,
            playback: PlaybackState::default(),
            pairing_status: PairingUiStatus::Idle,
            pairing_error: String::new(),
            pairing_request_id: String::new(),
            pairing_needs_manual_capability: false,
            last_handled_qr: None,
            revision_tracker: RevisionTracker::new(),
            ws_sync: WsSyncHandle::default(),
            sync_active: Arc::new(AtomicBool::new(false)),
            sync_foreground: Arc::new(AtomicBool::new(false)),
            stream_error: String::new(),
            pending_seek_guard: None,
            theme_ui: ThemeUiState::default(),
            os_prefers_dark: Some(true),
            os_reduced_motion: false,
            playlist_ui: PlaylistUiState::default(),
            deleting_device_id: None,
            devices_error: String::new(),
            #[cfg(not(feature = "lite"))]
            download_capabilities: default_capabilities(),
            #[cfg(not(feature = "lite"))]
            active_network_kind: "other".to_string(),
            #[cfg(not(feature = "lite"))]
            active_stream_quality: "original".to_string(),
            #[cfg(not(feature = "lite"))]
            active_stream_format: String::new(),
            #[cfg(not(feature = "lite"))]
            active_stream_server_url: String::new(),
            #[cfg(not(feature = "lite"))]
            stream_quality_error: String::new(),
            #[cfg(not(feature = "lite"))]
            stream_quality_note: String::new(),
            #[cfg(not(feature = "lite"))]
            session_stream_override: None,
            #[cfg(not(feature = "lite"))]
            pending_session_stream_override: None,
            #[cfg(not(feature = "lite"))]
            selected_download_ids: HashSet::new(),
            storage_status_note: String::new(),
            tailscale_status: bridge::AndroidTailscaleStatus::default(),
        }
    }

    fn sample_qr_uri() -> String {
        let payload = PairingPayload {
            version: PAIRING_VERSION,
            server_url: "http://100.78.60.25:8083".into(),
            pairing_id: "019d8f34-1234-7abc-8000-abcdef012345".into(),
            pairing_code: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".into(),
            expires_at: "2099-01-01T00:00:00Z".into(),
            endpoints: Vec::new(),
        };
        encode_pairing_qr_uri(&payload).unwrap()
    }

    #[test]
    fn scanner_success_submits_without_reopening_sheet_and_updates_status() {
        let mut st = test_runtime_state();
        st.pairing_status = PairingUiStatus::Scanning;
        let uri = sample_qr_uri();

        let action = apply_qr_event(
            &mut st,
            QrEvent::Scanned {
                raw: uri.clone(),
                from_deep_link: false,
            },
        );
        assert_eq!(
            action,
            QrEventAction::SubmitPayload {
                raw: uri,
                open_pairing_sheet: false,
            }
        );
        assert_eq!(st.pairing_status, PairingUiStatus::Submitting);
        assert!(st.pairing_error.is_empty());
    }

    #[test]
    fn scanner_cancellation_resets_scanning_status_to_idle() {
        let mut st = test_runtime_state();
        st.pairing_status = PairingUiStatus::Scanning;
        st.pairing_error = "stale".into();

        let action = apply_qr_event(&mut st, QrEvent::Cancelled);
        assert_eq!(action, QrEventAction::ScannerCancelled);
        assert_eq!(st.pairing_status, PairingUiStatus::Idle);
        assert!(st.pairing_error.is_empty());

        // Late cancel event must never clobber an active submission or connected session
        st.pairing_status = PairingUiStatus::WaitingForApproval;
        let late = apply_qr_event(&mut st, QrEvent::Cancelled);
        assert_eq!(late, QrEventAction::ScannerCancelled);
        assert_eq!(st.pairing_status, PairingUiStatus::WaitingForApproval);
    }

    #[test]
    fn scanner_error_transitions_out_of_scanning_to_failed() {
        let mut st = test_runtime_state();
        st.pairing_status = PairingUiStatus::Scanning;

        let action = apply_qr_event(&mut st, QrEvent::Error("Camera permission denied".into()));
        assert_eq!(
            action,
            QrEventAction::ScannerFailed("Camera permission denied".into())
        );
        assert_eq!(
            st.pairing_status,
            PairingUiStatus::Failed("Camera permission denied".into())
        );
        assert_eq!(st.pairing_error, "Camera permission denied");
    }

    #[test]
    fn deep_link_opens_pairing_sheet_and_deduplicates_repeated_intent_delivery() {
        let mut st = test_runtime_state();
        let uri = sample_qr_uri();

        let first = apply_qr_event(
            &mut st,
            QrEvent::Scanned {
                raw: format!("  {uri}  "),
                from_deep_link: true,
            },
        );
        assert_eq!(
            first,
            QrEventAction::SubmitPayload {
                raw: uri.clone(),
                open_pairing_sheet: true,
            }
        );
        assert_eq!(st.pairing_status, PairingUiStatus::Submitting);

        // Duplicate OS intent delivery (e.g. onNewIntent or recreate) is suppressed
        let duplicate = apply_qr_event(
            &mut st,
            QrEvent::Scanned {
                raw: uri.clone(),
                from_deep_link: true,
            },
        );
        assert_eq!(duplicate, QrEventAction::DuplicateIgnored);

        // Scanner result for the exact same active payload is also suppressed while in flight
        let duplicate_scan = apply_qr_event(
            &mut st,
            QrEvent::Scanned {
                raw: uri,
                from_deep_link: false,
            },
        );
        assert_eq!(duplicate_scan, QrEventAction::DuplicateIgnored);
    }

    #[test]
    fn seek_settle_guard_filters_stale_async_position_updates() {
        let mut st = test_runtime_state();
        st.playback.play_collection(
            vec![PlayableTrack {
                id: "tr-1".into(),
                title: "01 Tipping Point".into(),
                artist: "MEGADETH".into(),
                album: "Megadeth - FULL STREAMING".into(),
                album_id: "alb-1".into(),
                artist_id: "art-1".into(),
                duration_ms: 268_878,
                file_format: "mp3".into(),
            }],
            false,
        );
        st.playback.position_ms = 20_000;

        // Simulate user scrubbing to 50%
        let target_ms = st.playback.seek_ratio(0.5);
        assert_eq!(target_ms, 134_439);
        st.pending_seek_guard = Some((target_ms, Instant::now()));

        // Stale async MediaPlayer pre-seek position must be rejected during settle window
        assert!(!apply_async_position(&mut st, 20_500));
        assert_eq!(st.playback.position_ms, 134_439);
        assert!(st.pending_seek_guard.is_some());

        // Settled position near target clears guard and tracks smoothly
        assert!(apply_async_position(&mut st, 134_900));
        assert_eq!(st.playback.position_ms, 134_900);
        assert!(st.pending_seek_guard.is_none());
        assert!(apply_async_position(&mut st, 135_400));
        assert_eq!(st.playback.position_ms, 135_400);

        // Paused backward seek to 25% must retain paused target when stale ticks arrive
        st.playback.status = PlaybackStatus::Paused;
        let paused_target = st.playback.seek_ratio(0.25);
        assert_eq!(paused_target, 67_220);
        st.pending_seek_guard = Some((paused_target, Instant::now()));
        assert!(!apply_async_position(&mut st, 135_400));
        assert_eq!(st.playback.position_ms, 67_220);
        assert_eq!(st.playback.status, PlaybackStatus::Paused);

        // Once settled window expires, async position updates resume
        st.pending_seek_guard = Some((
            paused_target,
            Instant::now() - SEEK_SETTLE_WINDOW - Duration::from_millis(50),
        ));
        assert!(apply_async_position(&mut st, 67_500));
        assert_eq!(st.playback.position_ms, 67_500);
        assert!(st.pending_seek_guard.is_none());
    }

    #[test]
    fn artwork_decode_downscales_oversized_covers_and_recent_history_stays_bounded() {
        // Generate an oversized 1200x1200 PNG and confirm decode_artwork downscales <= 320px
        // (<= 409 KiB per album vs 5.76 MiB full-res), bounding Android UI memory.
        let img = image::RgbaImage::from_pixel(1200, 1200, image::Rgba([24, 144, 255, 255]));
        let mut encoded = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut encoded, image::ImageFormat::Png)
            .unwrap();
        let bytes = encoded.into_inner();

        let decoded = decode_artwork(&bytes).expect("decode oversized cover");
        assert!(decoded.width <= MAX_LIST_ARTWORK_DIM);
        assert!(decoded.height <= MAX_LIST_ARTWORK_DIM);
        assert_eq!(
            decoded.rgba.len(),
            (decoded.width * decoded.height * 4) as usize
        );
        assert!(decoded.rgba.len() <= (MAX_LIST_ARTWORK_DIM * MAX_LIST_ARTWORK_DIM * 4) as usize);

        // Verify recent history deduplication and truncation in memory without disk I/O
        let mut st = test_runtime_state();
        for idx in 0..25 {
            st.record_recent_track_in_memory(&format!("track-{idx}"));
        }
        assert_eq!(st.prefs.recent_track_ids.len(), 20);
        assert_eq!(st.prefs.recent_track_ids[0], "track-24");
        st.record_recent_track_in_memory("track-10");
        assert_eq!(st.prefs.recent_track_ids[0], "track-10");
        assert_eq!(st.prefs.recent_track_ids.len(), 20);
    }

    #[test]
    fn track_sorting_handles_empty_single_and_large_catalog_deterministically() {
        assert!(sort_tracks_refs(&[], 0).is_empty());
        assert!(sort_tracks_refs(&[], 1).is_empty());

        let alb = uuid::Uuid::new_v4();
        let now = "2026-12-01T00:00:00Z".to_string();
        let mk = |title: &str, disc: i32, num: i32, raw_id: u128| Track {
            id: uuid::Uuid::from_u128(raw_id),
            title: title.into(),
            duration_ms: 180_000,
            track_number: num,
            disc_number: disc,
            album_id: alb,
            file_path: format!("/music/{title}.flac"),
            file_format: "flac".into(),
            file_size: 4096,
            bitrate: None,
            sample_rate: Some(44_100),
            channels: Some(2),
            created_at: now.clone(),
            updated_at: now.clone(),
            artist_ids: Vec::new(),
            artist_credits: Vec::new(),
            is_available: true,
        };

        let single = vec![mk("Only Song", 1, 1, 1)];
        assert_eq!(sort_tracks_refs(&single, 1).len(), 1);
        assert_eq!(sort_tracks_refs(&single, 1)[0].title, "Only Song");

        let tracks = vec![
            mk("zeta", 1, 1, 10),
            mk("Alpha", 1, 2, 20),
            mk("alpha", 1, 1, 30),
            mk("Beta", 1, 1, 40),
        ];

        // Default order (0) preserves insertion order deterministically.
        let def_titles: Vec<&str> = sort_tracks_refs(&tracks, 0)
            .into_iter()
            .map(|t| t.title.as_str())
            .collect();
        assert_eq!(def_titles, vec!["zeta", "Alpha", "alpha", "Beta"]);

        // Title order (1) sorts case-insensitively with (disc, track_number, id) tie-breakers.
        let sorted_titles: Vec<&str> = sort_tracks_refs(&tracks, 1)
            .into_iter()
            .map(|t| t.title.as_str())
            .collect();
        assert_eq!(sorted_titles, vec!["alpha", "Alpha", "Beta", "zeta"]);
    }

    #[test]
    fn task11_and_task12_track_artist_credits_unique_counts_and_artist_detail_split() {
        let now = "2026-12-01T00:00:00Z".to_string();
        let art_a_id = uuid::Uuid::from_u128(0x101);
        let art_b_id = uuid::Uuid::from_u128(0x102);
        let art_va_id = uuid::Uuid::from_u128(0x103);
        let art_empty_id = uuid::Uuid::from_u128(0x104);

        let alb_owned_id = uuid::Uuid::from_u128(0x201);
        let alb_comp_id = uuid::Uuid::from_u128(0x202);
        let alb_empty1_id = uuid::Uuid::from_u128(0x203);
        let alb_empty2_id = uuid::Uuid::from_u128(0x204);

        let mk_artist = |id: uuid::Uuid, name: &str| Artist {
            id,
            name: name.into(),
            sort_name: None,
            biography: None,
            image_path: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        let mk_album = |id: uuid::Uuid, title: &str, owner: Option<uuid::Uuid>| Album {
            id,
            title: title.into(),
            release_date: None,
            year: Some(2024),
            album_artist_id: owner,
            cover_path: None,
            description: None,
            album_type: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        let mk_track =
            |id: uuid::Uuid,
             title: &str,
             album_id: uuid::Uuid,
             num: i32,
             artist_ids: Vec<uuid::Uuid>,
             artist_credits: Vec<harmonia_shared::ArtistCredit>| Track {
                id,
                title: title.into(),
                duration_ms: 180_000,
                track_number: num,
                disc_number: 1,
                album_id,
                file_path: format!("/music/{title}.flac"),
                file_format: "flac".into(),
                file_size: 4096,
                bitrate: None,
                sample_rate: Some(44_100),
                channels: Some(2),
                created_at: now.clone(),
                updated_at: now.clone(),
                artist_ids,
                artist_credits,
                is_available: true,
            };

        let artists = vec![
            mk_artist(art_a_id, "Artist A"),
            mk_artist(art_b_id, "Artist B"),
            mk_artist(art_va_id, "Various Artists"),
            mk_artist(art_empty_id, "Empty Artist"),
        ];
        let albums = vec![
            mk_album(alb_owned_id, "Album One", Some(art_a_id)),
            mk_album(alb_comp_id, "Compilation Hit", Some(art_va_id)),
            mk_album(alb_empty1_id, "Zero Track 1", Some(art_empty_id)),
            mk_album(alb_empty2_id, "Zero Track 2", Some(art_empty_id)),
        ];
        // tr1: owned by Artist A with duplicate credit entries (deduplicated -> 1 unique track)
        // tr2: owned by Artist A, features Artist B via artist_credits + artist_ids
        // tr3: on Compilation album owned by Various Artists, credited solely to Artist B
        // tr4: on Album One with empty track credits (fallback to Album Artist A cleanly)
        let tr1 = mk_track(
            uuid::Uuid::from_u128(0x301),
            "Solo Track",
            alb_owned_id,
            1,
            vec![art_a_id, art_a_id],
            vec![harmonia_shared::ArtistCredit {
                id: art_a_id,
                name: "Artist A".into(),
                role: "primary".into(),
            }],
        );
        let tr2 = mk_track(
            uuid::Uuid::from_u128(0x302),
            "Collab Track",
            alb_owned_id,
            2,
            vec![art_a_id, art_b_id],
            vec![
                harmonia_shared::ArtistCredit {
                    id: art_a_id,
                    name: "Artist A".into(),
                    role: "primary".into(),
                },
                harmonia_shared::ArtistCredit {
                    id: art_b_id,
                    name: "Artist B".into(),
                    role: "featured".into(),
                },
            ],
        );
        let tr3 = mk_track(
            uuid::Uuid::from_u128(0x303),
            "Guest Spot",
            alb_comp_id,
            1,
            vec![art_b_id],
            Vec::new(),
        );
        let tr4 = mk_track(
            uuid::Uuid::from_u128(0x304),
            "Untagged Track",
            alb_owned_id,
            3,
            Vec::new(),
            Vec::new(),
        );
        let tracks = vec![tr1.clone(), tr2.clone(), tr3.clone(), tr4.clone()];
        let arts = HashMap::new();

        // RuntimeState consistency check for playback/queue/miniplayer/action sheet
        let mut st = test_runtime_state();
        st.artists = artists.clone();
        st.albums = albums.clone();
        st.tracks = tracks.clone();

        let p2 = st.to_playable(&tr2);
        assert_eq!(p2.artist, "Artist A, Artist B");
        assert_eq!(p2.artist_id, art_a_id.to_string());
        let p3 = st.to_playable(&tr3);
        assert_eq!(p3.artist, "Artist B"); // Never "Various Artists"!
        assert_eq!(p3.artist_id, art_b_id.to_string());
        let p4 = st.to_playable(&tr4);
        assert_eq!(p4.artist, "Artist A"); // Fallback ONLY when track credits are empty
        st.playback.play_single(p2.clone());
        let (_, credits, _) = extract_playback_snapshot_no_art(&st);
        assert_eq!(
            credits,
            vec![
                (art_a_id.to_string(), "Artist A".to_string()),
                (art_b_id.to_string(), "Artist B".to_string()),
            ]
        );

        // CatalogLookup check: TrackItem attribution & unique track counts per artist
        let lookup = CatalogLookup::from_slices(&artists, &albums, &tracks);
        let item_tr2 = lookup.track_to_item(Locale::En, &tr2, &arts);
        assert_eq!(item_tr2.artist.as_str(), "Artist A, Artist B");
        let item_tr3 = lookup.track_to_item(Locale::En, &tr3, &arts);
        assert_eq!(item_tr3.artist.as_str(), "Artist B");

        let item_a = lookup.artist_to_item(Locale::En, &artists[0], &arts);
        assert_eq!(item_a.stats_label.as_str(), "1 album · 3 tracks");
        let item_a_ru = lookup.artist_to_item(Locale::Ru, &artists[0], &arts);
        assert_eq!(item_a_ru.stats_label.as_str(), "1 альбом · 3 трека");

        let item_b = lookup.artist_to_item(Locale::En, &artists[1], &arts);
        assert_eq!(item_b.stats_label.as_str(), "0 albums · 2 tracks");

        // 2 empty albums must never inflate track count to 2 tracks!
        let item_empty = lookup.artist_to_item(Locale::En, &artists[3], &arts);
        assert_eq!(item_empty.stats_label.as_str(), "2 albums · 0 tracks");

        // Artist Detail split: Artist A owns Album One -> 0 Additional Tracks (no own-album duplication)
        let (sel_a, a_albs, a_add_tracks) = build_artist_detail_models(
            Locale::En,
            &lookup,
            &art_a_id.to_string(),
            &artists,
            &tracks,
            &arts,
        );
        assert_eq!(sel_a.stats_label.as_str(), "1 album · 3 tracks");
        assert_eq!(a_albs.len(), 1);
        assert!(a_add_tracks.is_empty());

        // Artist Detail split: Artist B owns 0 albums -> 2 Additional Tracks (Collab Track + Guest Spot)
        let (sel_b, b_albs, b_add_tracks) = build_artist_detail_models(
            Locale::En,
            &lookup,
            &art_b_id.to_string(),
            &artists,
            &tracks,
            &arts,
        );
        assert_eq!(sel_b.stats_label.as_str(), "0 albums · 2 tracks");
        assert!(b_albs.is_empty());
        assert_eq!(b_add_tracks.len(), 2);
        assert!(b_add_tracks.iter().any(
            |t| t.title.as_str() == "Collab Track" && t.artist.as_str() == "Artist A, Artist B"
        ));
        assert!(b_add_tracks
            .iter()
            .any(|t| t.title.as_str() == "Guest Spot" && t.artist.as_str() == "Artist B"));
    }

    #[test]
    fn android_light_themes_appearance_modes_and_motion_wiring() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "harmonia_android_theme_motion_test_{}_{}",
            std::process::id(),
            nanos
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut cfg = AppConfig::for_host_preview(dir.clone());
        cfg.enable_sync = false;
        let (ui, ctrl) = build_android_app(cfg).expect("build android app for theme & motion test");
        let theme = ui.global::<HarmoniaTheme>();

        // 1. Default Dark Glass + Normal Motion
        assert!(!theme.get_is_light());
        assert_eq!(theme.get_material_mode().as_str(), "glass");
        assert!(theme.get_blur_enabled());
        assert!(!theme.get_reduced_motion());
        assert_eq!(theme.get_dur_press(), 110);
        assert_eq!(theme.get_dur_hover(), 125);
        assert_eq!(theme.get_dur_toggle(), 150);
        assert_eq!(theme.get_dur_state(), 160);
        assert_eq!(theme.get_dur_popover(), 190);
        assert_eq!(theme.get_dur_dialog(), 210);
        assert_eq!(theme.get_dur_card_expand(), 220);
        assert_eq!(theme.get_dur_screen(), 240);
        assert_eq!(theme.get_dur_large_panel(), 260);
        assert_eq!(theme.get_dur_player_expand(), 280);
        assert_eq!(theme.get_dur_artwork(), 290);
        assert_eq!(theme.get_motion_slide_sm(), 8.0);
        assert_eq!(theme.get_motion_slide_md(), 16.0);
        assert_eq!(theme.get_motion_sheet_offset(), 28.0);
        assert!(theme.get_motion_enable_scale());

        // 2. ThemePaletteItem carries surface/text/is_light swatches for all 4 core presets
        let palettes = ui.get_theme_palettes();
        let ids: Vec<String> = (0..palettes.row_count())
            .filter_map(|i| palettes.row_data(i).map(|p| p.id.to_string()))
            .collect();
        assert!(ids.contains(&"default".to_string()));
        assert!(ids.contains(&"soft_white".to_string()));
        assert!(ids.contains(&"pearl".to_string()));
        assert!(ids.contains(&"pure_white".to_string()));
        assert!(ids.contains(&"light_glass".to_string()));
        let pure_item = (0..palettes.row_count())
            .filter_map(|i| palettes.row_data(i))
            .find(|p| p.id.as_str() == "pure_white")
            .expect("pure_white palette item");
        assert!(pure_item.is_light);
        assert_eq!(pure_item.bg_color.to_argb_u8().red, 0xFF);
        assert_eq!(pure_item.surface_color.to_argb_u8().red, 0xFF);
        assert!(pure_item.text_color.to_argb_u8().red < 0x30);

        // 3. Switch to Light mode -> Soft White (Recommended default light preset)
        ui.invoke_appearance_mode_selected(SharedString::from("light"));
        assert_eq!(ui.get_appearance_mode().as_str(), "light");
        assert!(theme.get_is_light());
        assert_eq!(theme.get_material_mode().as_str(), "soft");
        assert!(theme.get_blur_enabled());
        assert_ne!(theme.get_status_success().to_argb_u8().green, 0xFF);

        // 4. Select Pure White Crisp, legacy soft_light (migrated), and Light Glass presets
        ui.invoke_theme_select_palette(SharedString::from("pure_white"));
        assert!(theme.get_is_light());
        assert_eq!(theme.get_material_mode().as_str(), "crisp");
        assert!(!theme.get_blur_enabled());
        assert_eq!(theme.get_border_standard().to_argb_u8().red, 0x11);
        assert!(theme.get_border_standard().to_argb_u8().alpha > 0);

        ui.invoke_theme_select_palette(SharedString::from("soft_light"));
        assert!(theme.get_is_light());
        assert_eq!(theme.get_material_mode().as_str(), "soft");
        assert!(theme.get_blur_enabled());

        ui.invoke_theme_select_palette(SharedString::from("light_glass"));
        assert!(theme.get_is_light());
        assert_eq!(theme.get_material_mode().as_str(), "glass");
        assert!(theme.get_blur_enabled());

        // 5. System appearance mode follows OS dark/light & reduced-motion live
        ui.invoke_appearance_mode_selected(SharedString::from("system"));
        assert_eq!(ui.get_appearance_mode().as_str(), "system");
        ctrl.set_system_appearance(false, true);
        assert!(theme.get_is_light());
        assert!(theme.get_reduced_motion());
        assert_eq!(theme.get_dur_press(), 0);
        assert_eq!(theme.get_dur_screen(), 100);
        assert_eq!(theme.get_motion_slide_sm(), 0.0);
        assert_eq!(theme.get_motion_slide_md(), 0.0);
        assert_eq!(theme.get_motion_sheet_offset(), 0.0);
        assert!(!theme.get_motion_enable_scale());

        ctrl.set_system_appearance(true, false);
        assert!(!theme.get_is_light());
        assert!(!theme.get_reduced_motion());
        assert_eq!(theme.get_dur_press(), 110);
        assert_eq!(theme.get_motion_slide_md(), 16.0);

        // 6. Explicit reduced-motion overrides ("on" / "off" / "system")
        ui.invoke_reduced_motion_mode_selected(SharedString::from("on"));
        assert_eq!(ui.get_reduced_motion_mode().as_str(), "on");
        assert!(theme.get_reduced_motion());
        ui.invoke_reduced_motion_mode_selected(SharedString::from("off"));
        ctrl.set_system_appearance(true, true);
        assert!(!theme.get_reduced_motion());
        ui.invoke_reduced_motion_mode_selected(SharedString::from("system"));
        assert!(theme.get_reduced_motion());

        // 7. Localized RU/EN appearance & motion strings
        ui.invoke_locale_selected(SharedString::from("ru"));
        let strings = ui.global::<HarmoniaStrings>();
        assert_eq!(
            strings.get_appearance_section_title().as_str(),
            "Оформление"
        );
        assert_eq!(
            strings.get_motion_reduced_label().as_str(),
            "Уменьшение движения"
        );
        ui.invoke_locale_selected(SharedString::from("en"));
        assert_eq!(
            strings.get_appearance_section_title().as_str(),
            "Appearance"
        );
        assert_eq!(strings.get_motion_reduced_label().as_str(), "Reduce Motion");

        drop(ui);
        drop(ctrl);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
